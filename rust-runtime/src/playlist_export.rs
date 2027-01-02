// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Complete stateless export service. Rendering never acquires AppState's lock.
use bilikara_rust::playlist_export::{
    ExportEntry, PROJECT_URL, ordered_entries, spreadsheet_text_cell, valid_time,
};
use chrono::{DateTime, Local, TimeZone};
use std::io::{Cursor, Write};
use std::path::PathBuf;
use zip::{ZipWriter, write::SimpleFileOptions};

mod render;
mod wire;
pub use render::prewarm_fonts;
pub(crate) use wire::execute_export_wire;

#[derive(Debug, serde::Serialize)]
pub struct ExportError {
    pub kind: &'static str,
    pub message: String,
}
impl ExportError {
    pub(crate) fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

pub struct ImageExportRequest {
    pub entries: Vec<ExportEntry>,
    pub font_path: PathBuf,
    pub title: String,
    pub page_size: usize,
    pub app_version: String,
}

pub struct ExportArtifact {
    pub bytes: Vec<u8>,
    pub mime_type: &'static str,
    pub filename: &'static str,
    pub missing_glyphs: Vec<String>,
}

fn local_time(timestamp: f64) -> Result<DateTime<Local>, ExportError> {
    if !timestamp.is_finite()
        || timestamp.floor() < i64::MIN as f64
        || timestamp.floor() >= i64::MAX as f64
    {
        return Err(ExportError::new(
            "invalid_time",
            "Export timestamp is outside the supported range",
        ));
    }
    Local
        .timestamp_opt(timestamp.floor() as i64, 0)
        .single()
        .ok_or_else(|| {
            ExportError::new(
                "invalid_time",
                "Cannot convert export timestamp to local time",
            )
        })
}

fn format_time(timestamp: Option<f64>, short: bool) -> Result<String, ExportError> {
    valid_time(timestamp)
        .map(|time| {
            local_time(time).map(|time| {
                time.format(if short {
                    "%m-%d %H:%M"
                } else {
                    "%Y-%m-%d %H:%M:%S"
                })
                .to_string()
            })
        })
        .unwrap_or_else(|| Ok(String::new()))
}

fn time_range(entries: &[&ExportEntry]) -> Result<String, ExportError> {
    let mut times = entries.iter().filter_map(|e| e.timestamp);
    let Some(first) = times.next() else {
        return Ok(Local::now().format("%Y-%m-%d %H:%M").to_string());
    };
    let (mut min, mut max) = (first, first);
    for time in times {
        min = min.min(time);
        max = max.max(time);
    }
    let (start, end) = (local_time(min)?, local_time(max)?);
    Ok(format!(
        "{} ~ {}",
        start.format("%Y-%m-%d %H:%M"),
        end.format(if start.date_naive() == end.date_naive() {
            "%H:%M"
        } else {
            "%Y-%m-%d %H:%M"
        })
    ))
}

pub fn export_csv(
    entries: &[ExportEntry],
    time_header: &str,
) -> Result<ExportArtifact, ExportError> {
    let mut writer = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(vec![0xef, 0xbb, 0xbf]);
    let with_source = entries.iter().any(ExportEntry::is_local);
    let headers = [
        "序号",
        "标题",
        "BV 号",
        "点歌人",
        "UP 主",
        "UP 主 UID",
        "点歌次数",
        time_header,
        "视频链接",
        "原始链接",
        "分P/版本",
    ];
    let error = |_| ExportError::new("encoding_failed", "CSV encoding failed");
    writer
        .write_record(headers.into_iter().chain(with_source.then_some("来源")))
        .map_err(error)?;
    for (index, entry) in ordered_entries(entries).into_iter().enumerate() {
        let mut fields = entry.csv_fields(index + 1, format_time(entry.timestamp, false)?);
        // DictWriter historically uses the time label as a dictionary key. Keep
        // even a caller-supplied label that collides with another column.
        for (i, header) in headers.iter().enumerate() {
            if i != 7 && *header == time_header {
                fields[i] = fields[7].clone();
            }
        }
        writer
            .write_record(
                fields
                    .iter()
                    .map(|field| spreadsheet_text_cell(field).into_owned())
                    .chain(with_source.then(|| entry.source.map_or("", |s| s.label()).to_owned())),
            )
            .map_err(error)?;
    }
    let bytes = writer
        .into_inner()
        .map_err(|_| ExportError::new("encoding_failed", "CSV encoding failed"))?;
    Ok(ExportArtifact {
        bytes,
        mime_type: "text/csv; charset=utf-8",
        filename: "bilikara-playlist.csv",
        missing_glyphs: vec![],
    })
}

pub fn export_image(request: &ImageExportRequest) -> Result<ExportArtifact, ExportError> {
    let entries = ordered_entries(&request.entries);
    let size = request.page_size.max(1);
    let count = entries.len().max(1).div_ceil(size);
    let range = time_range(&entries)?;
    let fonts = render::font_resources(&request.font_path)?;
    let mut missing = std::collections::BTreeSet::new();
    // Only one uncompressed page is alive; each is encoded and dropped before
    // the next page. The ZIP retains compressed bytes only.
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for page in 0..count {
        let start = page * size;
        let end = start.saturating_add(size).min(entries.len());
        let image = render::render_page(
            &entries[start..end],
            request,
            page + 1,
            count,
            start,
            &range,
            &fonts,
            &mut missing,
        )?;
        let bytes = image.encode()?;
        if count == 1 {
            return Ok(ExportArtifact {
                bytes,
                mime_type: "image/png",
                filename: "bilikara-playlist.png",
                missing_glyphs: missing.into_iter().collect(),
            });
        }
        archive
            .start_file(
                format!("bilikara-playlist-page-{:02}.png", page + 1),
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )
            .map_err(|_| ExportError::new("encoding_failed", "Export ZIP entry creation failed"))?;
        archive
            .write_all(&bytes)
            .map_err(|_| ExportError::new("encoding_failed", "Export ZIP write failed"))?;
    }
    let bytes = archive
        .finish()
        .map_err(|_| ExportError::new("encoding_failed", "Export ZIP finalization failed"))?
        .into_inner();
    Ok(ExportArtifact {
        bytes,
        mime_type: "application/zip",
        filename: "bilikara-playlist-images.zip",
        missing_glyphs: missing.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_is_utf8_crlf_quoted_and_spreadsheet_safe() {
        let entry = ExportEntry {
            title: "=SUM(1,2)\n\"日本語\"".into(),
            display_title: "=SUM(1,2)\n\"日本語\"".into(),
            requester_name: "@user".into(),
            owner_name: "UP".into(),
            owner_mid: "42".into(),
            resolved_url: "https://www.bilibili.com/video/BV1z84y1p7oS".into(),
            request_count: Some(3),
            part_title: "P1".into(),
            ..Default::default()
        };
        let artifact = export_csv(&[entry], "播放时间").unwrap();
        let csv = String::from_utf8(artifact.bytes).unwrap();
        assert!(
            csv.starts_with("\u{feff}序号,标题,BV 号,点歌人,UP 主,UP 主 UID,点歌次数,播放时间,")
        );
        assert!(csv.contains("\"'=SUM(1,2)\n\"\"日本語\"\"\""), "{csv}");
        assert!(csv.contains(",'@user,"), "{csv}");
        assert!(csv.contains(",BV1z84y1p7oS,"), "{csv}");
        assert!(csv.ends_with("\r\n"));
        assert_eq!(artifact.mime_type, "text/csv; charset=utf-8");
    }

    fn png_size(bytes: &[u8]) -> (u32, u32) {
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
        (word(16), word(20))
    }

    // Every platform (desktop, Android, iOS) renders images here: Unicode rows,
    // one page per page size, an empty export still has one page, and the
    // largest page size stays a single PNG.
    #[test]
    fn images_render_unicode_and_stream_every_page_including_empty_history() {
        let font_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../static/fonts/SourceHanSans-VF.ttf");
        let row = ExportEntry {
            title: "【カラオケ】僕らのLIVE 君とのLIFE · 测试长标题".into(),
            display_title: "【カラオケ】僕らのLIVE 君とのLIFE · 测试长标题".into(),
            requester_name: "Kevin".into(),
            owner_name: "测试 UP".into(),
            owner_mid: "42".into(),
            resolved_url: "https://www.bilibili.com/video/BV1z84y1p7oS".into(),
            part_title: "P1".into(),
            timestamp: Some(1_789_210_000.0),
            ..Default::default()
        };
        let export = |rows: usize, page_size: usize| {
            export_image(&ImageExportRequest {
                entries: vec![row.clone(); rows],
                font_path: font_path.clone(),
                title: "bilikara 歌单导出".into(),
                page_size,
                app_version: "0.9.0".into(),
            })
            .unwrap()
        };
        let five = export(5, 50);
        assert_eq!(five.mime_type, "image/png");
        assert!(five.missing_glyphs.is_empty(), "{:?}", five.missing_glyphs);
        let (width, five_height) = png_size(&five.bytes);
        let pages = export(61, 50);
        assert_eq!(pages.mime_type, "application/zip");
        let mut zip = zip::ZipArchive::new(Cursor::new(pages.bytes)).unwrap();
        assert_eq!(zip.len(), 2);
        let mut heights = Vec::new();
        for index in 0..2 {
            let mut entry = zip
                .by_name(&format!("bilikara-playlist-page-{:02}.png", index + 1))
                .unwrap();
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
            let (page_width, height) = png_size(&bytes);
            assert_eq!(page_width, width);
            heights.push(height);
        }
        // Pages hold 50 and 11 rows; every row adds the same height.
        assert_eq!((heights[0] - heights[1]) % 39, 0);
        let row_height = (heights[0] - heights[1]) / 39;
        assert!(row_height > 0);
        let base = heights[1] - 11 * row_height;
        assert_eq!(five_height, base + 5 * row_height);
        let largest = export(200, 200);
        assert_eq!(largest.mime_type, "image/png");
        assert_eq!(png_size(&largest.bytes), (width, base + 200 * row_height));
        let full = export(300, 300);
        assert_eq!(full.mime_type, "image/png");
        assert_eq!(png_size(&full.bytes), (width, base + 300 * row_height));
        let spill = export(301, 300);
        assert_eq!(spill.mime_type, "application/zip");
        let zip = zip::ZipArchive::new(Cursor::new(spill.bytes)).unwrap();
        assert_eq!(zip.len(), 2);
        // An empty history still produces one complete page.
        let empty = export(0, 200);
        assert_eq!(empty.mime_type, "image/png");
        let (empty_width, empty_height) = png_size(&empty.bytes);
        assert_eq!(empty_width, width);
        assert!(empty_height >= base && empty_height <= five_height);
    }
}

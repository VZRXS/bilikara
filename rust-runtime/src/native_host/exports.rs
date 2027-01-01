// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Read-only export projection from authoritative AppState. Platform shells
//! supply rendering/save adapters; record selection and ordering stay here.
use super::*;
use crate::app_state::{HistoryEntry, SessionPlayedEntry, native_session::RecordScope};
use bilikara_rust::{media_source::MediaSource, playlist_export::ExportSource};
use serde::Serialize;
use std::{
    pin::Pin,
    task::{Context, Poll},
};

pub(super) fn clean_stale(directory: &Path) -> Result<(), ApiError> {
    let root = directory.join("remote-exports");
    if !root.exists() {
        return Ok(());
    }
    if root.canonicalize().map_err(|_| export_failed())?.parent() != Some(directory) {
        return Err(export_failed());
    }
    for entry in std::fs::read_dir(root).map_err(|_| export_failed())? {
        let entry = entry.map_err(|_| export_failed())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let owned = name
            .strip_prefix("remote-export-")
            .and_then(|s| s.strip_suffix(".tmp"))
            .is_some_and(|s| {
                s.len() == 43
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
            });
        if owned && entry.file_type().map_err(|_| export_failed())?.is_file() {
            std::fs::remove_file(entry.path()).map_err(|_| export_failed())?;
        }
    }
    Ok(())
}

#[derive(Default, Serialize)]
struct ExportRow {
    #[serde(skip)]
    local: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'static str>,
    title: String,
    csv_title: String,
    bvid: String,
    requester: String,
    owner: String,
    owner_mid: i64,
    count: u64,
    at: f64,
    url: String,
    original_url: String,
    part: String,
}

fn export_label(source: &MediaSource) -> &'static str {
    match source {
        MediaSource::Bilibili => ExportSource::Bilibili,
        MediaSource::YouTube { .. } => ExportSource::YouTube,
        MediaSource::Local { .. } => ExportSource::Local,
    }
    .label()
}

// The title is the whole file name and already names the artist.
fn local_row(title: &str, requester: &str, count: u64, at: f64) -> ExportRow {
    ExportRow {
        local: true,
        source: Some(ExportSource::Local.label()),
        csv_title: title.into(),
        title: title.into(),
        requester: requester.into(),
        count,
        at,
        ..Default::default()
    }
}

// Stable chronological order. Missing times sort after all dated rows.
fn export_order(a: f64, b: f64) -> std::cmp::Ordering {
    match (a > 0.0, b > 0.0) {
        (true, true) => a.total_cmp(&b),
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (false, false) => std::cmp::Ordering::Equal,
    }
}

fn network_title(item: &SessionPlayedEntry) -> String {
    bilikara_rust::clean_display_title(&item.title, &item.display_title, &item.part_title)
}

// A restricted LAN view keeps only the rating window in session_played.
// Count all exportable plays before that cut, retaining just the first two
// references in export order instead of sorting a second copy on every SSE.
pub(crate) fn played_export_preview(played: &[SessionPlayedEntry]) -> Value {
    let mut count = 0_usize;
    let mut first: Vec<&SessionPlayedEntry> = Vec::with_capacity(3);
    for row in played.iter().filter(|row| !row.source().is_local()) {
        count += 1;
        let pos =
            first.partition_point(|other| !export_order(other.played_at, row.played_at).is_gt());
        if pos < 2 {
            first.insert(pos, row);
            first.truncate(2);
        }
    }
    let titles: Vec<_> = first
        .into_iter()
        .map(network_title)
        .filter(|title| !title.is_empty())
        .collect();
    json!({"count":count, "titles":titles})
}

fn project_for(
    scope: RecordScope,
    history: &[HistoryEntry],
    played: &[SessionPlayedEntry],
    source: &str,
) -> Result<Vec<ExportRow>, ApiError> {
    let with_source = scope.includes_local()
        && match source {
            "history" => history.iter().any(|item| item.source().is_local()),
            "played" => played.iter().any(|item| item.source().is_local()),
            _ => false,
        };
    let mut rows: Vec<ExportRow> = match source {
        "history" => {
            let bvid = regex::Regex::new(r"BV[0-9A-Za-z]{10}").expect("constant BV pattern");
            history
                .iter()
                .filter(|item| scope.includes_local() || !item.source().is_local())
                .map(|item| {
                    let provider = item.source();
                    if provider.is_local() {
                        return local_row(
                            &item.title,
                            &item.requester_name,
                            item.request_count.max(1),
                            item.requested_at,
                        );
                    }
                    ExportRow {
                        local: false,
                        source: with_source.then(|| export_label(&provider)),
                        csv_title: if item.display_title.is_empty() {
                            item.title.clone()
                        } else {
                            item.display_title.clone()
                        },
                        title: bilikara_rust::clean_display_title(
                            &item.title,
                            &item.display_title,
                            &item.part_title,
                        ),
                        bvid: [&item.resolved_url, &item.original_url, &item.key]
                            .into_iter()
                            .find_map(|s| bvid.find(s).map(|m| m.as_str().to_owned()))
                            .unwrap_or_default(),
                        requester: item.requester_name.clone(),
                        owner: item.owner_name.clone(),
                        owner_mid: item.owner_mid,
                        count: item.request_count.max(1),
                        at: item.requested_at,
                        url: item.resolved_url.clone(),
                        original_url: item.original_url.clone(),
                        part: item.part_title.clone(),
                    }
                })
                .collect()
        }
        "played" => played
            .iter()
            .filter(|item| scope.includes_local() || !item.source().is_local())
            .map(|item| {
                let provider = item.source();
                if provider.is_local() {
                    return local_row(&item.title, &item.requester_name, 1, item.played_at);
                }
                ExportRow {
                    local: false,
                    source: with_source.then(|| export_label(&provider)),
                    csv_title: if item.display_title.is_empty() {
                        item.title.clone()
                    } else {
                        item.display_title.clone()
                    },
                    title: network_title(item),
                    bvid: item.bvid.clone(),
                    requester: item.requester_name.clone(),
                    owner: item.owner_name.clone(),
                    owner_mid: item.owner_mid,
                    count: 1,
                    at: item.played_at,
                    url: item.resolved_url.clone(),
                    original_url: item.original_url.clone(),
                    part: item.part_title.clone(),
                }
            })
            .collect(),
        _ => return Err(ApiError::invalid("请选择本场记录、全部历史或有效的旧场次")),
    };
    rows.sort_by(|a, b| export_order(a.at, b.at));
    Ok(rows)
}

pub(super) fn snapshot(identity: &Identity, query: &str) -> Result<Value, ApiError> {
    let source = library::query_value(query, "source");
    with_app(|app| {
        app.native_authorize(identity, true)?;
        let (revision, rows) = selected_rows(app, &source, RecordScope::Host)?;
        encode(revision, &source, rows)
    })
}

fn archive_id(archive: &crate::SessionArchiveSeed) -> String {
    if archive.file_name.starts_with("played-") {
        archive.file_name.clone()
    } else {
        format!("played-{}", archive.file_name)
    }
}

pub(super) fn valid_source(source: &str) -> bool {
    ["played", "history"].contains(&source)
        || regex::Regex::new(r"^played-[A-Za-z0-9._-]{1,128}\.json$")
            .unwrap()
            .is_match(source)
}

fn selected_rows(
    app: &mut crate::app_state::AppState,
    source: &str,
    scope: RecordScope,
) -> Result<(u64, Vec<ExportRow>), ApiError> {
    if !valid_source(source) {
        return Err(ApiError::invalid("无效的导出场次"));
    }
    app.verify_export_checkpoint()
        .map_err(|e| ApiError::new(503, e.kind, e.message))?;
    let snapshot = app.native_core_snapshot()?;
    let rows = if ["played", "history"].contains(&source) {
        project_for(scope, &snapshot.history, &snapshot.session_played, source)?
    } else {
        let archive = app
            .native_session_archives()
            .into_iter()
            .find(|archive| archive_id(archive) == source)
            .ok_or_else(|| ApiError::new(404, "session_not_found", "旧场次不存在"))?;
        let rows = project_for(scope, &[], &archive.items, "played")?;
        if !archive_visible(&archive, rows.len()) {
            return Err(ApiError::new(404, "session_not_found", "旧场次不存在"));
        }
        rows
    };
    Ok((snapshot.revision, rows))
}

pub(super) fn sessions(identity: &Identity) -> Result<Value, ApiError> {
    with_app(|app| {
        app.native_requester(identity, "")?;
        let records = app.record_scope(app.native_authorize(identity, false)?);
        Ok(session_list(app.native_session_archives(), records))
    })
}

// Existing empty archives are valid exports. Only hide a nonempty archive
// when the viewer cannot see any of its plays.
fn archive_visible(archive: &crate::SessionArchiveSeed, visible_count: usize) -> bool {
    archive.items.is_empty() || visible_count != 0
}

fn session_list(mut archives: Vec<crate::SessionArchiveSeed>, scope: RecordScope) -> Value {
    archives.sort_by(|a, b| b.session_started_at.total_cmp(&a.session_started_at));
    json!(
        archives
            .iter()
            .filter_map(|archive| {
                let count = archive
                    .items
                    .iter()
                    .filter(|row| scope.includes_local() || !row.source().is_local())
                    .count();
                archive_visible(archive, count).then(|| {
                    json!({
                        "id": archive_id(archive),
                        "started_at": archive.session_started_at,
                        "count": count
                    })
                })
            })
            .collect::<Vec<_>>()
    )
}

fn encode(revision: u64, source: &str, rows: Vec<ExportRow>) -> Result<Value, ApiError> {
    Ok(json!({"schema_version":1,"revision":revision,"source":source,"rows":rows}))
}

struct Options {
    format: String,
    source: String,
    page_size: usize,
}
impl Options {
    fn parse(query: &str) -> Result<Self, ApiError> {
        let format = library::query_value(query, "format");
        let source = library::query_value(query, "source");
        let page_size = library::query_number(query, "page_size", 200, 300)?;
        if !["csv", "image"].contains(&format.as_str())
            || !valid_source(&source)
            || ![50, 60, 80, 100, 150, 200, 300].contains(&page_size)
        {
            return Err(ApiError::invalid(
                "无效的导出选项；请选择本场记录、全部历史或有效的旧场次",
            ));
        }
        Ok(Self {
            format,
            source,
            page_size,
        })
    }
    fn file_type(&self, rows: usize) -> (&'static str, &'static str) {
        if self.format == "csv" {
            ("text/csv; charset=utf-8", "csv")
        } else if rows <= self.page_size {
            ("image/png", "png")
        } else {
            ("application/zip", "zip")
        }
    }
}

// Dedicated private scratch directory, never part of /media or static assets.
// Its RAII guard removes partial files on renderer failure/disconnect, too.
struct Scratch(PathBuf);
impl Scratch {
    fn create(directory: &Path) -> Result<Self, ApiError> {
        let root = directory.join("remote-exports");
        std::fs::create_dir_all(&root).map_err(|_| export_failed())?;
        let canonical = root.canonicalize().map_err(|_| export_failed())?;
        if canonical.parent() != Some(directory) {
            return Err(export_failed());
        }
        let path = canonical.join(format!("remote-export-{}.tmp", token()?));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| export_failed())?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
struct DownloadReader {
    // Field order closes the file before removing it (also needed on Windows).
    reader: tokio::fs::File,
    _scratch: Scratch,
    _permit: tokio::sync::OwnedSemaphorePermit,
}
impl tokio::io::AsyncRead for DownloadReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.reader).poll_read(cx, buffer)
    }
}
fn export_failed() -> ApiError {
    ApiError::new(
        503,
        "export_failed",
        "导出失败，请减少每页歌曲数或改用 CSV 后重试",
    )
}

// A renderer can return arbitrary OS or font errors. The startup log and the
// diagnostics bundle must not receive local row contents through that channel.
fn render_error_for_log<'a>(data: &Value, error: &'a str) -> &'a str {
    if data["rows"].as_array().is_some_and(|rows| {
        rows.iter()
            .any(|row| row["source"] == ExportSource::Local.label())
    }) {
        "export_failed"
    } else {
        error
    }
}

pub(super) async fn download(
    context: Arc<HostContext>,
    identity: Identity,
    query: String,
) -> Result<Response, ApiError> {
    let request_identity = identity.clone();
    state_task(move |app| {
        app.native_requester(&request_identity, "")?;
        Ok(())
    })
    .await?;
    let options = Options::parse(&query)?;
    let PreparedPlaylistExport {
        scratch,
        _permit: permit,
        mime_type: mime,
        filename,
        length,
    } = tokio::task::spawn_blocking(move || prepare(context, identity, options))
        .await
        .map_err(|_| export_failed())??;
    let reader = tokio::fs::File::open(&scratch.0)
        .await
        .map_err(|_| export_failed())?;
    let mut response = Body::from_stream(tokio_util::io::ReaderStream::with_capacity(
        DownloadReader {
            reader,
            _scratch: scratch,
            _permit: permit,
        },
        64 * 1024,
    ))
    .into_response();
    let headers = response.headers_mut();
    headers.insert("content-type", mime.parse().unwrap());
    headers.insert("content-length", length.to_string().parse().unwrap());
    headers.insert(
        "content-disposition",
        format!("attachment; filename=\"{filename}\"")
            .parse()
            .unwrap(),
    );
    Ok(response)
}

#[cfg(test)]
fn project(
    history: &[HistoryEntry],
    played: &[SessionPlayedEntry],
    source: &str,
) -> Result<Vec<ExportRow>, ApiError> {
    project_for(RecordScope::Host, history, played, source)
}

#[cfg(test)]
mod tests {
    use super::*;

    mod local_source;

    #[test]
    fn publication_rechecks_the_audience_and_the_rendered_local_rows() {
        use crate::app_state::local_source::fixture as local;
        let open = RecordScope::Lan { allow_local: true };
        let closed = RecordScope::Lan { allow_local: false };
        let network: SessionPlayedEntry = serde_json::from_value(json!({
            "item_id":"one","key":"BV1z84y1p7oS","bvid":"BV1z84y1p7oS","page":1,
            "title":"Song","display_title":"Song","part_title":"P1","original_url":"",
            "resolved_url":"","aid":1,"cid":2,"played_at":1.
        }))
        .unwrap();
        let plays = [network, local::play(local::FILE, "two", 2.)];
        for (scope, end, current, allowed) in [
            (open, 1, closed, true),
            (closed, 1, open, true),
            (open, 2, closed, false),
            (open, 2, open, true),
            (RecordScope::Host, 1, open, false),
            (open, 1, RecordScope::Public, false),
        ] {
            let rows = project_for(scope, &[], &plays[..end], "played").unwrap();
            assert_eq!(
                can_publish(scope, current, rows.iter().any(|row| row.local)),
                allowed
            );
        }
    }

    #[test]
    fn browser_exports_bound_options_and_clean_only_owned_scratch_files() {
        for query in [
            "format=exe&source=played",
            "format=image&source=../host-state.json",
            "format=image&source=history&page_size=1",
            "format=image&source=history&page_size=0",
            "format=image&source=history&page_size=301",
            "format=image&source=history&page_size=300x",
        ] {
            assert!(Options::parse(query).is_err());
        }
        let options = Options::parse("format=image&source=history&page_size=50").unwrap();
        assert_eq!(options.file_type(50).1, "png");
        assert_eq!(options.file_type(51).1, "zip");
        let large = Options::parse("format=image&source=history&page_size=300").unwrap();
        assert_eq!(large.file_type(300).1, "png");
        assert_eq!(large.file_type(301).1, "zip");
        let csv = Options::parse("format=csv&source=history&page_size=300").unwrap();
        assert_eq!(csv.file_type(301).1, "csv");
        let directory = std::env::temp_dir().join(format!("export-scratch-{}", token().unwrap()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let scratch = Scratch::create(&directory).unwrap();
        let path = scratch.0.clone();
        assert!(path.exists());
        drop(scratch);
        assert!(!path.exists());
        let scratch = Scratch::create(&directory).unwrap();
        let unknown = directory.join("remote-exports/keep.txt");
        std::fs::write(&unknown, b"not ours").unwrap();
        clean_stale(&directory).unwrap();
        assert!(!scratch.0.exists());
        assert!(unknown.exists());
        drop(scratch);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn restricted_preview_counts_every_visible_play_in_the_export_order() {
        use crate::app_state::local_source::fixture as local;
        let play = |title: &str, at| -> SessionPlayedEntry {
            serde_json::from_value(json!({
                "item_id":title,"key":"BV1z84y1p7oS","bvid":"BV1z84y1p7oS","page":1,
                "title":"","display_title":format!("【卡拉OK】{title} - P2"),"part_title":"P2",
                "original_url":"","resolved_url":"","aid":1,"cid":2,"played_at":at
            }))
            .unwrap()
        };
        let rows = [
            play("undated", 0.),
            local::play(local::FILE, "local", 1.),
            play("later", 3.),
            play("first", 2.),
            play("second", 2.),
            play("last", 0.),
        ];
        for end in 0..=rows.len() {
            let projected = project_for(
                RecordScope::Lan { allow_local: false },
                &[],
                &rows[..end],
                "played",
            )
            .unwrap();
            let expected = projected
                .iter()
                .take(2)
                .map(|row| &row.title)
                .collect::<Vec<_>>();
            assert_eq!(
                played_export_preview(&rows[..end]),
                json!({"count":projected.len(),"titles":expected})
            );
        }
        assert_eq!(
            played_export_preview(&rows),
            json!({"count":5,"titles":["first","second"]})
        );
    }

    #[test]
    fn export_titles_match_desktop_display_cleanup_without_mutating_records() {
        let history: HistoryEntry = serde_json::from_value(json!({
            "key":"fixture", "title":"【カラオケ】agony - KOTOKO",
            "display_title":"【カラオケ】agony - KOTOKO - P2", "part_title":"P2",
            "original_url":"", "resolved_url":"", "requested_at":1.0
        }))
        .unwrap();
        let played: SessionPlayedEntry = serde_json::from_value(json!({
            "key":"fixture", "item_id":"fixture", "title":"",
            "display_title":"【卡拉OK】七里香 - P2", "part_title":"P2",
            "original_url":"", "resolved_url":"", "bvid":"", "aid":1, "cid":2,
            "page":2, "played_at":1.0
        }))
        .unwrap();
        let history_before = serde_json::to_value(&history).unwrap();
        let played_before = serde_json::to_value(&played).unwrap();
        assert_eq!(
            project(std::slice::from_ref(&history), &[], "history").unwrap()[0].title,
            "agony - KOTOKO"
        );
        // Current and archived sessions share this projection.
        let rows = project(&[], std::slice::from_ref(&played), "played").unwrap();
        assert_eq!(rows[0].title, "七里香");
        assert_eq!(rows[0].csv_title, "【卡拉OK】七里香 - P2");
        assert_eq!(rows[0].part, "P2");
        assert_eq!(serde_json::to_value(&history).unwrap(), history_before);
        assert_eq!(serde_json::to_value(&played).unwrap(), played_before);
    }

    #[test]
    fn large_export_is_admitted_and_pagination_selects_zip() {
        let entry: HistoryEntry = serde_json::from_value(json!({"key":"large", "display_title":"x".repeat(2048), "original_url":"", "resolved_url":"", "requested_at":1})).unwrap();
        let rows = project(&vec![entry; 10_001], &[], "history").unwrap();
        let options = Options::parse("format=image&source=history&page_size=200").unwrap();
        assert_eq!(options.file_type(rows.len()), ("application/zip", "zip"));
        let value = encode(1, "history", rows).unwrap();
        assert_eq!(value["rows"].as_array().unwrap().len(), 10_001);
        assert!(value.to_string().len() > 16 * 1024 * 1024);
    }

    #[test]
    fn youtube_history_exports_canonical_link_without_bilibili_identity() {
        let url = "https://www.youtube.com/watch?v=YE7VzlLtp-4";
        let history:HistoryEntry=serde_json::from_value(json!({"key":"youtube:YE7VzlLtp-4","display_title":"Song","original_url":url,"resolved_url":url,"requested_at":1,"owner_name":"Channel"})).unwrap();
        let rows = project(&[history], &[], "history").unwrap();
        assert_eq!(rows[0].url, url);
        assert_eq!(rows[0].original_url, url);
        assert_eq!(rows[0].owner, "Channel");
        assert!(rows[0].bvid.is_empty());
        assert_eq!(rows[0].owner_mid, 0);
        assert!(rows[0].part.is_empty());
    }

    #[test]
    fn exports_keep_sources_counts_stable_order_and_only_public_record_fields() {
        let entry = |key: &str, at| {
            serde_json::from_value::<HistoryEntry>(json!({
            "key":key,"display_title":key,"original_url":"https://b23.tv/test",
            "resolved_url":"https://www.bilibili.com/video/BV1z84y1p7oS","requested_at":at,"request_count":3
        })).unwrap()
        };
        let history = vec![
            entry("later", 20.0),
            entry("first", 10.0),
            entry("same", 10.0),
            entry("unknown", 0.0),
        ];
        let rows = project(&history, &[], "history").unwrap();
        assert_eq!(
            rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            ["first", "same", "later", "unknown"]
        );
        assert_eq!(rows[0].count, 3);
        assert_eq!(rows[0].bvid, "BV1z84y1p7oS");
        assert!(project(&history, &[], "played").unwrap().is_empty());
        assert!(project(&history, &[], "../host-state.json").is_err());
        assert_eq!(history[0].key, "later");
        let encoded = serde_json::to_value(rows).unwrap();
        assert!(encoded[0].get("key").is_none());
        assert!(encoded[0].get("cookie").is_none());
    }
}

#[cfg(test)]
pub(crate) fn stats_test_csv(played: &[SessionPlayedEntry]) -> String {
    let dir = crate::native_host_storage::upgrade::Fixture::new();
    let output = dir.dir().join("played.csv");
    let rows = project(&[], played, "played").unwrap();
    let spec = json!({"format":"csv", "data":{"rows":rows}});
    render_rust_export(&spec.to_string(), &output, Path::new(""), "test").unwrap();
    std::fs::read_to_string(output).unwrap()
}

/// Trusted shell rendering adapter shared by desktop and iOS. All rows already
/// come from the immutable, authorized Rust export projection. Paths are supplied
/// by the shell, never accepted from an HTTP or JavaScript request.
pub fn render_rust_export(
    spec: &str,
    path: &Path,
    font_path: &Path,
    app_version: &str,
) -> Result<(), String> {
    let spec: Value = serde_json::from_str(spec).map_err(|e| e.to_string())?;
    let rows = spec["data"]["rows"]
        .as_array()
        .ok_or("Missing export rows")?;
    let entries = rows
        .iter()
        .map(|row| bilikara_rust::playlist_export::ExportEntry {
            source: [
                ExportSource::Local,
                ExportSource::Bilibili,
                ExportSource::YouTube,
            ]
            .into_iter()
            .find(|s| Some(s.label()) == row["source"].as_str()),
            title: row["title"].as_str().unwrap_or_default().into(),
            display_title: row["csv_title"]
                .as_str()
                .or_else(|| row["title"].as_str())
                .unwrap_or_default()
                .into(),
            requester_name: row["requester"].as_str().unwrap_or_default().into(),
            owner_name: row["owner"].as_str().unwrap_or_default().into(),
            owner_mid: row["owner_mid"]
                .as_i64()
                .filter(|v| *v != 0)
                .map(|v| v.to_string())
                .unwrap_or_default(),
            resolved_url: row["url"].as_str().unwrap_or_default().into(),
            original_url: row["original_url"].as_str().unwrap_or_default().into(),
            key: row["bvid"].as_str().unwrap_or_default().into(),
            part_title: row["part"].as_str().unwrap_or_default().into(),
            request_count: row["count"].as_i64(),
            timestamp: row["at"].as_f64(),
        })
        .collect::<Vec<_>>();
    let artifact = if spec["format"] == "csv" {
        crate::playlist_export::export_csv(&entries, "播放时间")
    } else {
        crate::playlist_export::export_image(&crate::playlist_export::ImageExportRequest {
            entries,
            font_path: font_path.to_owned(),
            title: "bilikara 歌单导出".into(),
            page_size: spec["pageSize"].as_u64().ok_or("Missing page size")? as usize,
            app_version: app_version.to_owned(),
        })
    }
    .map_err(|e| e.message)?;
    std::fs::write(path, artifact.bytes).map_err(|e| e.to_string())
}

/// A temporary, private export. Dropping it closes its render reservation and
/// removes the source file, including cancellation and save failure paths.
pub struct PreparedPlaylistExport {
    scratch: Scratch,
    _permit: tokio::sync::OwnedSemaphorePermit,
    pub mime_type: &'static str,
    pub filename: String,
    pub length: u64,
}
impl PreparedPlaylistExport {
    pub fn path(&self) -> &Path {
        &self.scratch.0
    }
}

// A switch during rendering cannot revoke an ordinary network-only file.
// Never let that exception transfer an export between audiences.
fn can_publish(scope: RecordScope, now: RecordScope, local: bool) -> bool {
    scope == now
        || (!local
            && matches!(
                (scope, now),
                (RecordScope::Lan { .. }, RecordScope::Lan { .. })
            ))
}

fn prepare(
    context: Arc<HostContext>,
    identity: Identity,
    options: Options,
) -> Result<PreparedPlaylistExport, ApiError> {
    if context.stop.load(Ordering::Acquire) {
        return Err(ApiError::new(503, "stopped", "Host 已停止"));
    }
    let renderer = context
        .export_renderer
        .get()
        .cloned()
        .ok_or_else(|| ApiError::new(501, "export_unavailable", "此 Host 尚未就绪原生导出"))?;
    let permit = context
        .export_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::new(429, "export_busy", "另一项导出正在进行，请稍后重试"))?;
    let (revision, rows, scope) = with_app(|app| {
        app.native_requester(&identity, "")?;
        let scope = app.record_scope(app.native_authorize(&identity, false)?);
        let (revision, rows) = selected_rows(app, &options.source, scope)?;
        Ok((revision, rows, scope))
    })?;
    let (mime, extension) = options.file_type(rows.len());
    let local = rows.iter().any(|row| row.local);
    let started = std::time::Instant::now();
    eprintln!(
        "[playlist-export] stage=render status=start rows={} format={}",
        rows.len(),
        extension
    );
    let data = encode(revision, &options.source, rows)?;
    let spec = json!({"format":options.format,"source":options.source,"pageSize":options.page_size,"data":data}).to_string();
    let scratch = Scratch::create(&context.directory)?;
    renderer(&spec, &scratch.0).map_err(|error| {
        let error = render_error_for_log(&data, &error);
        eprintln!(
            "[playlist-export] stage=render status=failed elapsed_ms={} error={error}",
            started.elapsed().as_millis()
        );
        export_failed()
    })?;
    let metadata = std::fs::symlink_metadata(&scratch.0).map_err(|_| export_failed())?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(export_failed());
    }
    with_app(|app| {
        let now = app.record_scope(app.native_authorize(&identity, false)?);
        if !can_publish(scope, now, local) {
            return Err(ApiError::new(403, "access_changed", "导出权限已变更"));
        }
        Ok(())
    })?;
    eprintln!(
        "[playlist-export] stage=render status=complete elapsed_ms={} bytes={}",
        started.elapsed().as_millis(),
        metadata.len()
    );
    let filename = format!(
        "bilikara-{}-{}.{}",
        options.source.trim_end_matches(".json"),
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        extension
    );
    Ok(PreparedPlaylistExport {
        scratch,
        _permit: permit,
        mime_type: mime,
        filename,
        length: metadata.len(),
    })
}

/// A process-local save capability. It contains no UIKit objects and may prepare
/// an immutable file on a worker thread. Shutdown still revokes the capability.
#[derive(Clone)]
pub struct NativePlaylistExporter {
    context: Arc<HostContext>,
    token: String,
}
impl NativeHost {
    pub fn playlist_exporter(&self) -> NativePlaylistExporter {
        NativePlaylistExporter {
            context: self.context.clone(),
            token: self
                .bootstrap_url
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned(),
        }
    }
}
impl NativePlaylistExporter {
    /// Save-only capability for the trusted native Host shell. It uses this
    /// instance's private bootstrap identity and the same authorization, source
    /// selection, limits, renderer and scratch lifetime as HTTP export.
    pub fn prepare(
        &self,
        format: &str,
        source: &str,
        page_size: usize,
    ) -> Result<PreparedPlaylistExport, String> {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("format", format)
            .append_pair("source", source)
            .append_pair("page_size", &page_size.to_string())
            .finish();
        let options = Options::parse(&query).map_err(|e| e.to_string())?;
        let identity = Identity {
            token: self.token.clone(),
            loopback: true,
            client: String::new(),
        };
        prepare(self.context.clone(), identity, options).map_err(|e| e.to_string())
    }
}

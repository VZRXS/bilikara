// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The queue receives an authorized index projection, never a path, URL,
//! directory label, bookmark, raw metadata or an open file.
use super::*;
use bilikara_rust::media_source::{LOCAL_HOST, valid_youtube_id};

#[cfg(test)]
pub(crate) mod fixture;

impl AppStateSeed {
    /// Include both closed sessions and the independently restorable queue.
    /// The private statistics store can outlive a cleared public history.
    pub(crate) fn contains_local_records(&self) -> bool {
        let mut items = self.current_item.iter().chain(&self.playlist).chain(
            self.backup
                .iter()
                .flat_map(|b| b.current_item.iter().chain(&b.playlist)),
        );
        let mut played = self.session_played.iter().chain(
            self.session_archives
                .iter()
                .chain(&self.previous_session)
                .chain(self.backup.iter().filter_map(|b| b.played_session.as_ref()))
                .flat_map(|a| &a.items),
        );
        items.any(|i| {
            i.media_source.is_local()
                || !i.artist.is_empty()
                || i.duration_ms.is_some()
                || i.local_size.is_some()
                || i.preferred_audio_page.is_some()
        }) || self.history.iter().chain(&self.session_history).any(|h| {
            h.media_source.is_some()
                || h.local_size.is_some()
                || !h.artist.is_empty()
                || h.key.starts_with("local:")
        }) || played.any(|p| {
            p.media_source.is_some() || !p.artist.is_empty() || p.key.starts_with("local:")
        }) || self
            .stats_v2
            .as_ref()
            .is_some_and(stats_v2::Store::contains_local_records)
    }
}

impl PlaylistItem {
    /// Construct only after the caller has rechecked registration, visibility
    /// and version under the same lock used for AddItem. No disk lookup here.
    pub fn registered_local(
        file_id: &str,
        title: &str,
        artist: &str,
        duration_ms: Option<u64>,
    ) -> Result<Self, &'static str> {
        let source = MediaSource::local_host(file_id).ok_or("invalid_request")?;
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| "backend_failure")?;
        let id: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let item: Self = serde_json::from_value(json!({
            "media_source":source, "id":id, "title":title, "display_title":title,
            "artist":artist, "duration_ms":duration_ms, "cache_message":"",
            "bvid":"", "aid":0, "cid":0, "original_url":"", "resolved_url":"",
            "part_title":"", "cover_url":"", "embed_url":""
        }))
        .map_err(|_| "backend_failure")?;
        validate_item_fields(&item).map_err(|_| "invalid_request")?;
        Ok(item)
    }

    pub(super) fn record_source(&self) -> Option<MediaSource> {
        self.media_source
            .is_local()
            .then(|| self.media_source.clone())
    }
}

// Existing network records carry their provider in the record key. Keep the
// on-disk shape byte-for-byte, including after the first local admission.
fn record_source(source: &Option<MediaSource>, key: &str) -> MediaSource {
    if let Some(source) = source {
        return source.clone();
    }
    match key
        .strip_prefix("youtube:")
        .filter(|id| valid_youtube_id(id))
    {
        Some(id) => MediaSource::YouTube {
            video_id: id.into(),
        },
        None => MediaSource::Bilibili,
    }
}

impl HistoryEntry {
    pub fn source(&self) -> MediaSource {
        record_source(&self.media_source, &self.key)
    }
}

impl SessionPlayedEntry {
    pub fn source(&self) -> MediaSource {
        record_source(&self.media_source, &self.key)
    }
}

pub(crate) fn track_id(page: u32) -> String {
    format!("p{page}_track_{page}")
}

pub(crate) fn track_page(id: &str) -> Option<u32> {
    let page = id
        .strip_prefix('p')?
        .split_once('_')?
        .0
        .parse::<u32>()
        .ok()?;
    (page > 0 && track_id(page) == id).then_some(page)
}

/// Deliberately closed. A worker or OS error string must never reach
/// snapshots, diagnostics, logs or the stored terminal-event replay.
pub(crate) fn failure_code(raw: &str) -> &'static str {
    const CODES: &[&str] = &[
        "invalid_request",
        "forbidden",
        "local_missing",
        "stale_item",
        "source_changed",
        "writing",
        "overlap",
        "unseekable",
        "too_many_files",
        "unsupported_format",
        "unsupported_codec",
        "unsupported_layout",
        "damaged",
        "no_audio",
        "decoder",
        "offline",
        "read_timeout",
        "permission_lost",
        "not_downloaded",
        "missing_component",
        "read_failed",
        "write_failed",
        "space_unknown",
        "backend_failure",
        "no_space",
    ];
    CODES
        .iter()
        .copied()
        .find(|&code| code == raw)
        .unwrap_or("backend_failure")
}

pub(super) fn cache_event(event: &CacheEvent) -> CacheEvent {
    let mut clean = event.clone();
    match &mut clean {
        CacheEvent::LocalActivity { .. } => {}
        CacheEvent::Progress {
            download, message, ..
        } => {
            *download = None;
            *message = None;
        }
        CacheEvent::Failed { message } => *message = failure_code(message).into(),
        CacheEvent::Ready {
            message,
            audio_variants,
            ..
        } => {
            message.clear();
            for variant in audio_variants {
                variant.retain(|k, _| matches!(k.as_str(), "id" | "page" | "label" | "audio_url"));
                if variant
                    .get("label")
                    .and_then(Value::as_str)
                    .is_none_or(|name| name.trim().is_empty() || name.len() > 256 || !label(name))
                {
                    // The page number is already on the variant. Each client
                    // supplies its own localized fallback for unlabelled audio.
                    variant.insert("label".into(), json!(""));
                }
            }
        }
        CacheEvent::Queued { message }
        | CacheEvent::Started { message }
        | CacheEvent::Cancelled { message }
        | CacheEvent::Evicted { message }
        | CacheEvent::Reset { message, .. } => message.clear(),
    }
    clean
}

fn valid_tracks(item: &PlaylistItem) -> bool {
    let mut last = 0;
    item.audio_variants.iter().all(|v| {
        let Some(page) = v.get("id").and_then(Value::as_str).and_then(track_page) else {
            return false;
        };
        let ordered = page > last;
        last = page;
        ordered
            && v.len() == 4
            && v.get("page").and_then(Value::as_u64) == Some(u64::from(page))
            && v.get("label")
                .and_then(Value::as_str)
                .is_some_and(|s| s.len() <= 256 && label(s))
            && v.get("audio_url")
                .and_then(Value::as_str)
                .is_some_and(|url| {
                    url == format!(
                        "/media/{}/audio-p{page}.m4a",
                        item.artifact_relative_directory
                    )
                })
    })
}

fn label(value: &str) -> bool {
    value.len() <= 8192 && !value.contains(['/', '\\']) && !value.chars().any(char::is_control)
}

pub(super) fn valid_title(title: &str) -> bool {
    !title.trim().is_empty() && label(title)
}

fn labels(title: &str, display: &str, artist: &str) -> bool {
    valid_title(title) && title == display && label(artist)
}

fn empty(values: &[&str]) -> bool {
    values.iter().all(|s| s.is_empty())
}

pub(super) fn validate_item_fields(item: &PlaylistItem) -> Result<(), ExecuteError> {
    let invalid = || rejected("invalid_item", "invalid_request");
    let MediaSource::Local { device_id, file_id } = &item.media_source else {
        return if item.artist.is_empty()
            && item.duration_ms.is_none()
            && item.local_size.is_none()
            && item.preferred_audio_page.is_none()
        {
            Ok(())
        } else {
            Err(invalid())
        };
    };
    if item.local_size.is_some_and(|size| size > (1 << 53) - 1)
        || item.id == *file_id
        || item.id.is_empty()
        || !item
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        || !labels(&item.title, &item.display_title, &item.artist)
        || !empty(&[
            &item.bvid,
            &item.original_url,
            &item.resolved_url,
            &item.owner_name,
            &item.owner_url,
            &item.cover_url,
            &item.embed_url,
            &item.part_title,
        ])
        || (
            item.aid,
            item.cid,
            item.owner_mid,
            item.page,
            item.video_page,
        ) != (0, 0, 0, 1, 1)
        || !item.selected_pages.is_empty()
        || !item.selected_parts.is_empty()
        || !item.selected_durations.is_empty()
        || !item.selected_cids.is_empty()
        || !item.available_pages.is_empty()
        || !item.available_parts.is_empty()
        || !item.available_durations.is_empty()
        || !item.available_cids.is_empty()
        || item.manual_selection
        || !matches!(
            item.cache_status.as_str(),
            "pending" | "queued" | "downloading" | "ready" | "failed"
        )
        || (!item.cache_message.is_empty()
            && item.cache_message != default_cache_message()
            && failure_code(&item.cache_message) != item.cache_message)
        || !item.cache_download_tracks.is_empty()
        || item.cache_download_current_bytes != 0
        || item.cache_download_total_bytes != 0
        || item
            .duration_ms
            .is_some_and(|ms| ms == 0 || ms > MAX_SAFE_JSON_INTEGER)
        || item.preferred_audio_page == Some(0)
        || (!item.selected_audio_variant_id.is_empty()
            && track_page(&item.selected_audio_variant_id).is_none())
    {
        return Err(invalid());
    }
    if item.artifact_set_id.is_empty() {
        if !item.audio_variants.is_empty()
            || !empty(&[&item.video_relative_path, &item.video_media_url])
            || item.cache_status == "ready"
        {
            return Err(invalid());
        }
    } else if device_id != LOCAL_HOST
        || !has_committed_artifact(item)
        || item.video_relative_path != format!("{}/video-p1.mp4", item.artifact_relative_directory)
        || item.video_media_url != format!("/media/{}", item.video_relative_path)
        || !valid_tracks(item)
    {
        return Err(invalid());
    }
    Ok(())
}

fn valid_record(source: &Option<MediaSource>, key: &str, artist: &str) -> bool {
    match source {
        Some(s) => s.is_valid() && s.local_key().as_deref() == Some(key),
        None => !key.starts_with("local:") && artist.is_empty(),
    }
}

pub(super) fn validate_history(entry: &HistoryEntry) -> Result<(), ExecuteError> {
    if entry
        .local_size
        .is_some_and(|size| entry.media_source.is_none() || size > (1 << 53) - 1)
        || !valid_record(&entry.media_source, &entry.key, &entry.artist)
        || (entry.media_source.is_some()
            && (!labels(&entry.title, &entry.display_title, &entry.artist)
                || entry.owner_mid != 0
                || !empty(&[
                    &entry.original_url,
                    &entry.resolved_url,
                    &entry.part_title,
                    &entry.owner_url,
                    &entry.owner_name,
                ])))
    {
        return Err(rejected("invalid_history", "invalid_request"));
    }
    Ok(())
}

pub(super) fn validate_played(entry: &SessionPlayedEntry) -> Result<(), ExecuteError> {
    if !valid_record(&entry.media_source, &entry.key, &entry.artist)
        || (entry.media_source.is_some()
            && (!labels(&entry.title, &entry.display_title, &entry.artist)
                || (entry.aid, entry.cid, entry.owner_mid, entry.page) != (0, 0, 0, 1)
                || !empty(&[
                    &entry.original_url,
                    &entry.resolved_url,
                    &entry.cover_url,
                    &entry.bvid,
                    &entry.part_title,
                    &entry.owner_url,
                    &entry.owner_name,
                ])))
    {
        return Err(rejected("invalid_session_played", "invalid_request"));
    }
    Ok(())
}

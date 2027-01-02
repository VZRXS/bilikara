// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Synthetic, already registered identities. No index, directory or media I/O.
use super::*;

pub(crate) const FILE: &str = "1234567890abcdef1234567890abcdef";
pub(crate) const OTHER: &str = "22222222222222222222222222222222";
pub(crate) const TITLE: &str = "【ニコカラ】PRIVATE-FILENAME-BV1234567890-ep123";
pub(crate) const ARTIST: &str = "PRIVATE-ARTIST";

pub(crate) fn item(file: &str) -> PlaylistItem {
    PlaylistItem::registered_local(file, TITLE, ARTIST, Some(30_000)).unwrap()
}

pub(crate) fn ready(group: &CacheAttemptReservation, pages: &[u32]) -> CacheEvent {
    let directory = &group.artifact_relative_directory;
    let variants = pages
        .iter()
        .map(|&page| {
            json!({
                "id":track_id(page), "page":page, "label":format!("PRIVATE-TRACK-{page}"),
                "audio_url":format!("/media/{directory}/audio-p{page}.m4a"),
                "embedded":"PRIVATE-EMBEDDED-TAG"
            })
        })
        .collect::<Vec<_>>();
    serde_json::from_value(json!({
        "kind":"ready", "message":"PRIVATE-BOOKMARK",
        "video_relative_path":format!("{directory}/video-p1.mp4"),
        "video_media_url":format!("/media/{directory}/video-p1.mp4"),
        "audio_variants":variants, "selected_audio_variant_id":track_id(pages[0]),
        "item_incarnation_id":group.item_incarnation_id, "artifact_set_id":group.artifact_set_id,
        "artifact_relative_directory":directory
    }))
    .unwrap()
}

pub(crate) fn play(file: &str, id: &str, at: f64) -> SessionPlayedEntry {
    let item = item(file);
    serde_json::from_value(json!({
        "item_id":id, "key":item.media_source.local_key(), "media_source":item.media_source,
        "display_title":TITLE, "title":TITLE, "artist":ARTIST, "played_at":at, "ended_at":at+1.0,
        "bvid":"", "page":1, "aid":0, "cid":0, "requester_name":"Alice",
        "original_url":"", "resolved_url":"", "part_title":"", "threshold_reached":true
    }))
    .unwrap()
}

pub(crate) fn history(file: &str) -> HistoryEntry {
    let item = item(file);
    serde_json::from_value(json!({
        "key":item.media_source.local_key(), "media_source":item.media_source,
        "display_title":TITLE, "title":TITLE, "artist":ARTIST, "requester_name":"Alice",
        "requested_at":3.0, "request_count":2, "original_url":"", "resolved_url":""
    }))
    .unwrap()
}

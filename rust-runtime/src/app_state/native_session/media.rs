// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Cache lifetime decisions share the queue's lock. An open HTTP body and the
//! mounted player each pin their immutable artifact; GC never races a new read.
use super::*;

impl AppState {
    #[cfg(any(
        target_os = "android",
        target_os = "ios",
        target_os = "macos",
        target_os = "windows",
        all(test, target_os = "linux")
    ))]
    pub(crate) fn android_local_input(
        &self,
        client: &str,
        generation: u64,
        identity: &crate::native_host::android_local::Program,
    ) -> Option<(&str, &str)> {
        let data = self.data.as_ref()?;
        let item = data.current_item.as_ref()?;
        let claim = self.native_session.claim.as_ref()?;
        if self.native_session.cast.owns_playback
            || self.native_session.local_output.controller.owns_playback
            || generation != data.playback_generation
            || claim.generation != generation
            || claim.client != client
            || claim.incarnation != identity.item_incarnation_id
            || claim.artifact != identity.artifact_set_id
            || item.id != identity.item_id
            || item.item_incarnation_id != identity.item_incarnation_id
            || item.artifact_set_id != identity.artifact_set_id
            || item.selected_audio_variant_id != identity.selected_audio_variant_id
            || item.cache_status != "ready"
        {
            return None;
        }
        let audio = item
            .audio_variants
            .iter()
            .find(|variant| variant["id"] == item.selected_audio_variant_id)?
            .get("audio_url")?
            .as_str()?;
        Some((&item.video_media_url, audio))
    }

    pub(crate) fn native_pin_media(&mut self, route: &str) -> Result<String, ApiError> {
        let snapshot = self.native_core_snapshot()?;
        if !snapshot
            .current_item
            .iter()
            .chain(&snapshot.playlist)
            .any(|item| {
                item.video_media_url == route
                    || item
                        .audio_variants
                        .iter()
                        .any(|variant| variant["audio_url"].as_str() == Some(route))
            })
        {
            return Err(ApiError::new(404, "stale_media", "媒体已过期"));
        }
        if self.artifact_reader_count() >= 64 {
            return Err(ApiError::new(429, "media_busy", "媒体读取过多，请稍后重试"));
        }
        self.acquire_artifact_reader(route.strip_prefix("/media/").unwrap_or(""))
            .map_err(|_| ApiError::new(404, "stale_media", "媒体已过期"))?
            .ok_or_else(|| ApiError::new(404, "stale_media", "媒体已过期"))
    }

    pub(crate) fn native_unpin_media(&mut self, handle: &str) {
        self.release_artifact_reader(handle);
    }

    pub(in crate::app_state) fn native_artifact_claimed(
        &self,
        incarnation: &str,
        artifact: &str,
    ) -> bool {
        self.native_session
            .claim
            .as_ref()
            .is_some_and(|claim| claim.incarnation == incarnation && claim.artifact == artifact)
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn android_local_input_is_bound_to_claim_track_and_generation() {
    use crate::native_host::android_local::Program;

    let (mut app, host) = super::ear_monitor_tests::setup();
    let data = app.data.as_mut().unwrap();
    let generation = data.playback_generation;
    let item = data.current_item.as_mut().unwrap();
    item.item_incarnation_id = "incarnation".into();
    item.artifact_set_id = "artifact".into();
    item.selected_audio_variant_id = "original".into();
    item.cache_status = "ready".into();
    item.video_media_url = "/media/artifacts/fixture/video.mp4".into();
    item.audio_variants = serde_json::from_value(json!([
        {"id":"original","audio_url":"/media/artifacts/fixture/original.m4a"},
        {"id":"other","audio_url":"/media/artifacts/fixture/other.m4a"}
    ]))
    .unwrap();
    let claim = app.native_session.claim.as_mut().unwrap();
    claim.incarnation = item.item_incarnation_id.clone();
    claim.artifact = item.artifact_set_id.clone();
    let mut identity = Program {
        playback_generation: generation,
        item_id: item.id.clone(),
        item_incarnation_id: item.item_incarnation_id.clone(),
        artifact_set_id: item.artifact_set_id.clone(),
        selected_audio_variant_id: item.selected_audio_variant_id.clone(),
    };
    assert_eq!(
        app.android_local_input(&host.client, identity.playback_generation, &identity),
        Some((
            "/media/artifacts/fixture/video.mp4",
            "/media/artifacts/fixture/original.m4a"
        ))
    );
    assert!(
        app.android_local_input("another-client", generation, &identity)
            .is_none()
    );
    assert!(
        app.android_local_input(&host.client, generation + 1, &identity)
            .is_none()
    );
    identity.selected_audio_variant_id = "other".into();
    assert!(
        app.android_local_input(&host.client, generation, &identity)
            .is_none()
    );
    identity.selected_audio_variant_id = "original".into();
    app.native_session.claim = None;
    assert!(
        app.android_local_input(&host.client, generation, &identity)
            .is_none()
    );
}

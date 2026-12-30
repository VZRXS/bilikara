// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Native HTTP and Internet adapters share the same catalog service as Python FFI.
use super::*;
use crate::cloudflare_service::{
    CloudflareServiceError, CloudflareServiceRequest, execute_guarded,
};
use crate::shared_catalog::{CatalogOperation, CatalogRequest, execute_catalog};
use std::time::Instant;

pub(super) fn delete_invalid(bvid: &str, permit: &AtomicBool) {
    delete_invalid_with(bvid, permit, |request| {
        execute_guarded(request, None, Some(permit))
    });
}

fn delete_invalid_with(
    bvid: &str,
    permit: &AtomicBool,
    send: impl Fn(&CloudflareServiceRequest) -> Result<Value, CloudflareServiceError>,
) {
    // Only an upstream -404 may remove a shared entry. Network/authentication
    // failures must never trigger deletion, and deletion cannot mask add errors.
    let Ok(Some(reserved_at)) = with_app(|app| {
        // The original request owns this permit. A later opt-in cannot
        // revive it or spend an entry in the deduplication window.
        if !permit.load(Ordering::Acquire) {
            return Ok(None);
        }
        let recent = &mut app.native().invalid_catalog_deletions;
        let now = Instant::now();
        Ok(admit_invalid_deletion(recent, bvid, now).then_some(now))
    }) else {
        return;
    };
    let _ = crate::shared_catalog::execute_with(
        &CatalogRequest {
            operation: CatalogOperation::Mutate {
                action: crate::shared_catalog::CatalogAction::DeleteInvalid,
                params: json!({"bvid": bvid}),
            },
            ..CatalogRequest::for_host()
        },
        &|request| {
            send(request).inspect_err(|error| {
                // Check the transport error before the catalog maps failures
                // to a generic response. A timeout could mean delivery.
                if error.kind == "upload_disabled" {
                    release_invalid_deletion(bvid, reserved_at);
                }
            })
        },
    );
}

fn release_invalid_deletion(bvid: &str, reserved_at: Instant) {
    let _ = with_app(|app| {
        // A later reservation for this BV must keep its own window.
        app.native()
            .invalid_catalog_deletions
            .retain(|(id, at)| id != bvid || *at != reserved_at);
        Ok(())
    });
}

fn admit_invalid_deletion(
    recent: &mut std::collections::VecDeque<(String, Instant)>,
    bvid: &str,
    now: Instant,
) -> bool {
    recent.retain(|(_, at)| now.saturating_duration_since(*at) < Duration::from_secs(60));
    if recent.len() >= 8 || recent.iter().any(|(old, _)| old == bvid) {
        return false;
    }
    recent.push_back((bvid.to_owned(), now));
    true
}

pub(super) fn read(context: &HostContext, path: &str, query: &str) -> Result<Value, ApiError> {
    let mut value = execute_catalog(&CatalogRequest {
        operation: CatalogOperation::Read {
            path: path.into(),
            query: query.into(),
        },
        ..CatalogRequest::for_host()
    })
    .map_err(|error| ApiError::new(error.status_code, &error.kind, error.message))?;
    if let Some(items) = value.get_mut("items").and_then(Value::as_array_mut) {
        // Local badges are optional enrichment, not a dependency of cloud reads.
        let _ =
            crate::gatcha_repository::annotate_local(&library::paths(&context.directory), items);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_upload_only_a_revoked_unsent_deletion_releases_its_slot() {
        let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let previous = with_app(|app| Ok(std::mem::take(app))).unwrap();
        let bvid = "BV1xx411c7mJ";
        let old = AtomicBool::new(true);
        delete_invalid_with(bvid, &old, |request| {
            // The Host turned sharing off after admission but before the HTTP send.
            old.store(false, Ordering::Release);
            let mut local = request.clone();
            local.base_url = "http://127.0.0.1:0".into();
            execute_guarded(&local, None, Some(&old))
        });
        let new = AtomicBool::new(true);
        let attempts = std::cell::Cell::new(0);
        for _ in 0..2 {
            delete_invalid_with(bvid, &new, |_| {
                attempts.set(attempts.get() + 1);
                Err(CloudflareServiceError {
                    kind: "timeout".into(),
                    message: "delivery unknown".into(),
                    status_code: None,
                    body_preview: None,
                })
            });
        }
        // Neither a late cancellation nor another BV sharing the same tick
        // may release the timeout's reservation.
        let timestamp =
            with_app(|app| Ok(app.native().invalid_catalog_deletions.front().map(|r| r.1)))
                .unwrap();
        if let Some(at) = timestamp {
            release_invalid_deletion(bvid, at - Duration::from_nanos(1));
            release_invalid_deletion("BV1xx411c7mK", at);
        }
        let recent = with_app(|app| {
            let recent = std::mem::take(&mut app.native().invalid_catalog_deletions);
            *app = previous;
            Ok(recent)
        })
        .unwrap();
        assert!(!old.load(Ordering::Acquire));
        assert_eq!(
            attempts.get(),
            1,
            "retry after opt-in, then deduplicate the timeout"
        );
        assert_eq!(recent.len(), 1);
    }

    #[test]
    fn invalid_video_deletions_are_deduplicated_and_bounded_across_routes() {
        let mut recent = std::collections::VecDeque::new();
        let now = std::time::Instant::now();
        for index in 0..8 {
            assert!(admit_invalid_deletion(
                &mut recent,
                &format!("BV{index:010}"),
                now
            ));
        }
        assert!(!admit_invalid_deletion(&mut recent, "BV0000000000", now));
        assert!(!admit_invalid_deletion(&mut recent, "BV0000000009", now));
        assert!(admit_invalid_deletion(
            &mut recent,
            "BV0000000009",
            now + Duration::from_secs(60)
        ));
        assert_eq!(recent.len(), 1);
    }
}

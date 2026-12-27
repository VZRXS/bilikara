// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::cast_platform::{
    self, InitializationFailure,
    test_support::{self, RecordingPlatform},
};

#[test]
fn critical_thermal_stop_is_fenced_by_the_current_output_lease() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let cancelled = with_app(|app| {
        let cast = &mut app.native().cast;
        cast.operation = 1;
        cast.platform_output_id = Some(40);
        cast.owns_playback = true;
        cast.phase = Phase::Active;
        Ok(cast.cancel.clone())
    })
    .unwrap();
    platform_stopped(39, 4);
    assert!(!cancelled.is_cancelled());
    assert_eq!(host.snapshot()["cast"]["phase"], "active");
    platform_stopped(40, 4);
    assert!(cancelled.is_cancelled());
    with_app(|app| {
        let cast = &mut app.native().cast;
        assert!(matches!(cast.pending, Some(Request::Disconnect)));
        assert_eq!(cast.platform_stop_error, Some("cast_output_thermal"));
        cast.pending = None;
        Ok(())
    })
    .unwrap();
}

/// The worker that a Disconnect cancels finishes before the Disconnect runs. In
/// between, clients must not read its own cancellation as a failure.
#[test]
fn a_disconnect_never_shows_the_cancelled_worker_as_an_error() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let show = |stop: Option<&'static str>| {
        with_app(|app| {
            let cast = &mut app.native().cast;
            cast.operation = 1;
            cast.connected = true;
            cast.owns_playback = true;
            cast.phase = Phase::Active;
            cast.replace(Request::Disconnect, Phase::Recovering);
            cast.platform_stop_error = stop;
            Ok(())
        })
        .unwrap();
    };
    for code in ["cancelled", "cast_receiver_unreachable"] {
        show(None);
        worker::restore(1, Some(code.into()));
        let between = host.snapshot();
        assert_eq!(between["cast"]["phase"], "idle", "{code}");
        assert_eq!(between["cast"]["error_code"], Value::Null, "{code}");
        assert_eq!(between["cast_connection"]["error_code"], Value::Null);
        worker::restore(2, None);
        assert_eq!(host.snapshot()["cast"]["error_code"], Value::Null);
    }
    // What the system itself stopped is still told.
    show(Some("cast_output_thermal"));
    worker::restore(1, Some("cancelled".into()));
    worker::restore(2, None);
    assert_eq!(host.snapshot()["cast"]["error_code"], "cast_output_thermal");
    with_app(|app| {
        app.native().cast.pending = None;
        Ok(())
    })
    .unwrap();
}

#[test]
fn platform_initialization_failure_keeps_host_running_and_reports_unavailable() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for reason in [
        InitializationFailure::InitializationFailed,
        InitializationFailure::InitializationTimedOut,
    ] {
        test_support::scoped(|| {
            // Same optional boundary used by Android bootstrap; the actual native
            // listener and unrelated playlist operations must still work afterward.
            cast_platform::initialize_optional(|| Err(reason));
            crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
            let seed = serde_json::from_value(json!({"session_users":["Alice"],"session_started_at":1,"session_played_file":"session.json","updated_at":1})).unwrap();
            assert!(
                crate::execute_app_state(AppStateRequest::Initialize {
                    schema_version: 1,
                    state: Box::new(seed)
                })
                .error()
                .is_none()
            );
            let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../.tmp")
                .join(format!("cast-bootstrap-{}", token().unwrap()));
            std::fs::create_dir_all(&directory).unwrap();
            let before = DELIVERY_PROBES.load(Ordering::SeqCst);
            let native = NativeHost::start(&directory, Arc::new(|_| None)).unwrap();
            let after_start = DELIVERY_PROBES.load(Ordering::SeqCst);
            drop(TcpStream::connect(("127.0.0.1", native.local_port())).unwrap());
            let identity = Identity {
                token: with_app(|app| Ok(app.native().host_token.clone())).unwrap(),
                loopback: true,
                client: "fixture".into(),
            };
            let host = Host {
                context: native.context.clone(),
                identity: identity.clone(),
            };
            host.song("after-platform-failure", 30);
            assert_eq!(
                host.snapshot()["current_item"]["id"],
                "after-platform-failure"
            );
            let post = |path, body| {
                api::dispatch(
                    &native.context,
                    &identity,
                    true,
                    &Method::POST,
                    path,
                    "",
                    body,
                )
            };
            let error = post(
                "/api/cast/connect",
                json!({"purek_qr":"invalid-but-not-yet-parsed"}),
            )
            .unwrap_err();
            assert_eq!(
                (error.status, error.code.as_str()),
                (409, "cast_platform_unavailable")
            );
            assert!(!with_app(|app| Ok(app.native().cast.owns_playback)).unwrap());
            assert!(with_app(|app| Ok(app.native().cast.pending.is_none())).unwrap());
            // A callback arriving after timeout cannot change the latched failure.
            assert_eq!(
                cast_platform::install(Arc::new(RecordingPlatform::default())),
                Err(cast_platform::PlatformError::AlreadyInstalled)
            );
            assert_eq!(cast_platform::initialization_failure(), Some(reason));
            drop(native);
            assert_eq!(
                after_start, before,
                "Host startup must not probe the cast companion"
            );
        });
    }
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

fn failed_check(host: &Host, receiver: &Receiver) {
    host.post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
        .unwrap();
    host.post("/api/cast/connect", json!({})).unwrap();
    host.wait(|s| {
        s["cast"]["phase"] == "idle"
            && s["cast_connection"]["busy"] == false
            && s["cast_connection"]["error_stage"] == "authorization"
    });
}
fn report(host: &Host) -> Value {
    api::dispatch(
        &host.context,
        &host.identity,
        true,
        &Method::GET,
        "/api/cast/report",
        "",
        json!({}),
    )
    .unwrap()
}

#[test]
fn rejected_room_scan_is_suppressed_without_reauthorizing() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    receiver.state.lock().unwrap().fault_on = Some("SetDeviceAuthorization");
    failed_check(&host, &receiver);
    let before = receiver.state.lock().unwrap().actions.clone();
    assert_eq!(before, ["SetDeviceAuthorization", "SetDeviceAuthorization"]);
    for (path, body) in [
        ("/api/purek/prepare", json!({"qr_url":receiver.qr()})),
        ("/api/purek/prepare", json!({"url":receiver.qr()})),
        ("/api/cast/connect", json!({"purek_qr":receiver.qr()})),
        ("/api/cast/connect", json!({"url":receiver.qr()})),
    ] {
        let error = host.post(path, body).unwrap_err();
        assert_eq!(
            (error.status, error.code.as_str()),
            (409, "purek_qr_unchanged")
        );
        assert_eq!(error.message, "二维码可能还没刷新，请等房台的码变化后再扫");
    }
    assert_eq!(receiver.state.lock().unwrap().actions, before);
    let diagnostic = report(&host);
    let evidence = &diagnostic["diagnostics"]["cast"]["session_evidence"]["pairing"];
    assert_eq!(evidence["qr_relation"], "same");
    assert_eq!(evidence["repeat_blocked"], true);
    assert_eq!(evidence["description"], "ok");
    assert_eq!(evidence["registration"], "failed");
    assert_eq!(evidence["confirmation"], "not_attempted");
    for secret in [
        sample_codes::TOKEN,
        sample_codes::BILL,
        "projection_url",
        "qr_fingerprint",
    ] {
        assert!(!diagnostic.to_string().contains(secret));
    }
    // An explicit check of the original candidate is independent of rescan.
    host.post("/api/cast/connect", json!({})).unwrap();
    host.wait(|s| {
        s["cast"]["phase"] == "idle"
            && s["cast_connection"]["busy"] == false
            && receiver.state.lock().unwrap().releases == 2
    });
    host.post("/api/purek/prepare", json!({"qr_url":receiver.next_qr()}))
        .unwrap();
    assert_eq!(
        report(&host)["diagnostics"]["cast"]["session_evidence"]["pairing"]["qr_relation"],
        "different"
    );
}

#[test]
fn assistance_must_have_a_valid_grant_and_does_not_replace_the_room_on_repeat() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    receiver.state.lock().unwrap().fault_on = Some("SetDeviceAuthorization");
    failed_check(&host, &receiver);
    let (identity, connection) = with_app(|app| {
        app.native().state_epoch = "fixture-host-epoch".into();
        let identity = Identity {
            token: app.native_join_remote("", "phone".into())?,
            loopback: false,
            client: "phone".into(),
        };
        app.native_register(&identity, &json!({"name":"Alice","claim":true}), false, 2.0)?;
        let id = super::super::super::purek::assistance::open_lan(app, &identity)?;
        Ok((identity, id))
    })
    .unwrap();
    let remote = |request| {
        super::super::super::purek::assistance::lan_route(
            &host.context,
            &identity,
            &json!({"connection_id":connection,"request":request}),
        )
    };
    let session = remote(json!({"operation":"ktv.scan.request"})).unwrap();
    let id = &session["session"]["request_id"];
    let epoch = &session["host_epoch"];
    let submit = |url: String| {
        remote(json!({"operation":"ktv.scan.submit","request_id":id,"host_epoch":epoch,"url":url}))
    };
    assert_ne!(
        submit(receiver.qr()).unwrap_err().code,
        "purek_qr_unchanged"
    );
    host.post(
        "/api/ktv/host",
        json!({"operation":"approve","request_id":id,"host_epoch":epoch}),
    )
    .unwrap();
    let generation = || with_app(|app| Ok(app.native().cast.room_generation)).unwrap();
    let original = generation();
    let revision = || with_app(|app| Ok(app.native().revision)).unwrap();
    let before_repeat = revision();
    assert_eq!(
        submit(receiver.qr()).unwrap_err().code,
        "purek_qr_unchanged"
    );
    assert_eq!(generation(), original);
    let host_view = || host.snapshot()["ktv_assistance"].clone();
    let phone_view = || {
        with_app(|app| {
            Ok(super::super::super::purek::assistance::connection_frame(
                app,
                &connection,
            ))
        })
        .unwrap()
    };
    for view in [host_view(), phone_view()] {
        assert_eq!(view["session"]["status"], "accepted");
        assert_eq!(view["session"]["error_code"], "purek_qr_unchanged");
        assert_eq!(view["session"]["request_id"], *id);
        for forbidden in [
            sample_codes::TOKEN,
            "fingerprint",
            "projection_url",
            "authorization_url",
        ] {
            assert!(!view["session"].to_string().contains(forbidden));
        }
    }
    // The SSE publisher checks the revision even for rejected requests.
    assert!(revision() > before_repeat);
    submit(receiver.next_qr()).unwrap();
    for view in [host_view(), phone_view()] {
        assert_eq!(view["session"]["status"], "authorization_pending");
        assert!(view["session"]["error_code"].is_null());
    }
    assert_eq!(generation(), original + 1);
    assert_eq!(receiver.state.lock().unwrap().actions.len(), 2);
}

#[test]
fn description_and_confirmation_gates_allow_explicit_check_after_official_approval() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for confirmation in [false, true] {
        let receiver = Receiver::new();
        let host = Host::new();
        assert!(
            crate::execute_app_state(AppStateRequest::SetCurrentItem {
                schema_version: 1,
                expected_queue_version: None,
                item_id: None,
                reset_av_delay: false,
                now: 5.0
            })
            .error()
            .is_none()
        );
        {
            let mut r = receiver.state.lock().unwrap();
            r.gated = !confirmation;
            r.gate_confirmation = confirmation;
        }
        host.post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
            .unwrap();
        host.post("/api/cast/connect", json!({})).unwrap();
        host.wait(|s| {
            s["cast"]["phase"] == "idle"
                && s["cast_connection"]["busy"] == false
                && s["cast_connection"]["error_stage"]
                    == if confirmation {
                        "revalidation"
                    } else {
                        "description"
                    }
        });
        let before = receiver.state.lock().unwrap().actions.clone();
        assert_eq!(before.len(), if confirmation { 2 } else { 0 });
        assert_eq!(
            host.post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
                .unwrap_err()
                .code,
            "purek_qr_unchanged"
        );
        let diagnostic = report(&host);
        let evidence = &diagnostic["diagnostics"]["cast"]["session_evidence"]["pairing"];
        assert_eq!(
            evidence["description"],
            if confirmation { "ok" } else { "failed" }
        );
        assert_eq!(
            evidence["registration"],
            if confirmation { "ok" } else { "not_attempted" }
        );
        assert_eq!(
            evidence["confirmation"],
            if confirmation {
                "failed"
            } else {
                "not_attempted"
            }
        );
        {
            let mut r = receiver.state.lock().unwrap();
            assert_eq!(r.actions, before);
            r.gated = false;
            r.gate_confirmation = false;
        }
        host.post("/api/cast/connect", json!({})).unwrap();
        host.wait(|s| s["cast"]["phase"] == "active" && s["cast_connection"]["connected"] == true);
        let diagnostic = report(&host);
        let evidence = &diagnostic["diagnostics"]["cast"]["session_evidence"]["pairing"];
        assert_eq!(evidence["qr_relation"], "same");
        assert_eq!(evidence["confirmation"], "ok");
        host.post("/api/cast/disconnect", json!({})).unwrap();
        host.wait(|s| s["cast"]["phase"] == "idle" && s["cast_connection"]["busy"] == false);
        host.post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
            .unwrap();
    }
}

#[test]
fn transport_error_does_not_blacklist_scanned_code() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    receiver.state.lock().unwrap().http_error_on = Some("SetDeviceAuthorization");
    failed_check(&host, &receiver);
    host.post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
        .unwrap();
    let proof = report(&host);
    assert_eq!(
        proof["diagnostics"]["cast"]["session_evidence"]["pairing"]["repeat_blocked"],
        false
    );
}

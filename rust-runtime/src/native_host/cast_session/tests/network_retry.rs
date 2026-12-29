// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A receiver behind a network that is not connected with this one: it says so
//! at once, and the next network brings the connection without another scan.
use super::super::super::purek::assistance;
use super::*;
use crate::dlna::silence::Silent;

struct Site {
    host: Host,
    receiver: Receiver,
    silent: Option<Silent>,
}
impl Site {
    /// Nothing reaches the receiver, and nothing is there to play.
    fn new() -> Self {
        Self::with(Host::new())
    }
    fn with(host: Host) -> Self {
        let cleared = crate::execute_app_state(AppStateRequest::SetCurrentItem {
            schema_version: 1,
            expected_queue_version: None,
            item_id: None,
            reset_av_delay: false,
            now: 5.0,
        });
        assert!(cleared.error().is_none());
        Self::playing(host)
    }
    fn playing(host: Host) -> Self {
        let receiver = Receiver::new();
        host.context.test_android_network(true);
        let silent = Some(Silent::new(receiver.address));
        Self {
            host,
            receiver,
            silent,
        }
    }
    fn location(&self) -> String {
        format!("http://{}/description", self.receiver.address)
    }
    fn home(&self) -> String {
        sample_codes::home(&self.receiver.address.to_string())
    }
    fn prepare(&self, code: String) {
        self.host
            .post("/api/purek/prepare", json!({"url":code}))
            .unwrap();
    }
    fn connect(&self, body: Value) {
        self.host.post("/api/cast/connect", body).unwrap();
    }
    /// The receiver as a search found it in another network.
    fn list(&self) -> String {
        let location = self.location();
        let description = "<root><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><friendlyName>Fixture TV</friendlyName><UDN>uuid:cast-fixture</UDN><serviceList><service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/av</controlURL></service></serviceList></device></root>";
        let renderer = crate::dlna::session_fixture::renderer(&location, description);
        let key = renderer_key(&renderer);
        with_app(|app| {
            app.native().cast.renderers = vec![renderer];
            Ok(())
        })
        .unwrap();
        key
    }
    fn failed(&self) -> Value {
        self.host.wait(|s| {
            s["cast"]["phase"] == "idle" && s["cast_connection"]["error_code"] == "cast_network"
        })
    }
    /// Another network, that reaches the receiver or not.
    fn change(&mut self, reaches: bool) {
        if reaches {
            self.silent = None;
        }
        self.host.context.test_android_network(true);
    }
    fn connected(&self) -> Value {
        self.host
            .wait(|s| s["cast_connection"]["connected"] == true)
    }
    fn waits(&self) -> bool {
        self.host.snapshot()["cast_connection"]["network_retry"] == true
    }
    /// Connections that said nothing, and everything that was asked.
    fn asked(&self) -> (usize, usize, Vec<String>) {
        let state = self.receiver.state.lock().unwrap();
        (state.knocks, state.descriptions, state.actions.clone())
    }
    /// Long enough for an attempt that must not come.
    fn stays_alone(&self, what: &str) {
        let before = self.asked();
        thread::sleep(Duration::from_millis(1_800));
        assert_eq!(self.asked(), before, "{what}");
        assert_eq!(
            self.host.snapshot()["cast_connection"]["connected"],
            false,
            "{what}"
        );
    }
    fn evidence(&self) -> Value {
        let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
        trace.report().diagnostics()["cast"]["session_evidence"]["reach"].clone()
    }
}
fn serial() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}
type Begin = fn(&Site);
/// Every way that a person connects by on the Host.
const WAYS: [(&str, Begin); 5] = [
    ("a room", |site| {
        site.prepare(site.receiver.qr());
        site.connect(json!({}));
    }),
    ("a receiver at home", |site| {
        site.prepare(site.home());
        site.connect(json!({}));
    }),
    ("a code at once", |site| {
        site.connect(json!({"purek_qr":site.receiver.qr()}))
    }),
    ("an address", |site| {
        site.connect(json!({"url":site.location()}))
    }),
    ("a listed device", |site| {
        let key = site.list();
        site.connect(json!({"device_key":key}));
    }),
];

#[test]
fn a_silent_receiver_is_given_up_within_two_seconds_and_asked_for_nothing() {
    let _serial = serial();
    for (way, begin) in WAYS {
        let site = Site::playing(Host::new());
        round1::start_local_playback(&site.host);
        let asked = Instant::now();
        begin(&site);
        let failed = site.failed();
        let took = asked.elapsed();
        assert!(took >= Duration::from_millis(1_900), "{way}: {took:?}");
        assert!(took < Duration::from_millis(3_200), "{way}: {took:?}");
        assert_eq!(site.asked(), (0, 0, vec![]), "{way}");
        assert_eq!(failed["cast_connection"]["error_stage"], "route", "{way}");
        // Waiting is not a connection, and playback is where it was.
        assert_eq!(failed["cast_connection"]["network_retry"], true, "{way}");
        assert_eq!(failed["cast_connection"]["busy"], false, "{way}");
        assert_eq!(failed["cast"]["busy"], false, "{way}");
        assert_eq!(failed["cast"]["owns_playback"], false, "{way}");
        assert!(failed["cast"]["waiting_network"].is_null(), "{way}");
        assert_eq!(failed["media_output"]["target"], "local", "{way}");
        let evidence = site.evidence();
        assert_eq!(evidence["outcome"], "silent", "{way}");
        assert!(evidence["elapsed_ms"].as_u64() >= Some(1_900), "{evidence}");
        assert_eq!(evidence["retries"], 0);
        assert_eq!(evidence["trigger"], Value::Null);
    }
}

#[test]
fn the_next_network_connects_without_another_scan() {
    let _serial = serial();
    for (way, begin) in WAYS {
        let mut site = Site::new();
        begin(&site);
        site.failed();
        let changed = Instant::now();
        site.change(true);
        let connected = site.connected();
        let took = changed.elapsed();
        // The network settles first.
        assert!(took >= Duration::from_secs(1), "{way}: {took:?}");
        assert!(took < Duration::from_secs(4), "{way}: {took:?}");
        assert_eq!(connected["cast_connection"]["network_retry"], false);
        assert_eq!(connected["cast_connection"]["error_code"], Value::Null);
        let evidence = site.evidence();
        assert_eq!(evidence["outcome"], "answered", "{way}");
        assert_eq!(evidence["retries"], 1, "{way}");
        assert_eq!(evidence["trigger"], "android_callback", "{way}");
        for private in [
            sample_codes::TOKEN,
            sample_codes::NAME,
            &site.receiver.address.to_string(),
        ] {
            assert!(!evidence.to_string().contains(private));
        }
        // It is an ordinary connection now: another change means nothing.
        let actions = site.asked().2;
        site.change(true);
        thread::sleep(Duration::from_millis(1_500));
        assert_eq!(site.asked().2, actions, "{way}");
        site.host.post("/api/cast/disconnect", json!({})).unwrap();
        site.host.wait(|s| s["cast"]["phase"] == "idle");
    }
}

#[test]
fn every_change_is_worth_one_attempt() {
    let _serial = serial();
    let mut site = Site::new();
    site.prepare(site.receiver.qr());
    site.connect(json!({}));
    site.failed();
    let retries = |site: &Site, expected: u32| {
        let until = Instant::now() + Duration::from_secs(6);
        while site.evidence()["retries"] != expected {
            assert!(Instant::now() < until, "{}", site.evidence());
            thread::sleep(Duration::from_millis(20));
        }
    };
    // Another one that does not lead there. Changes in a row count once.
    for _ in 0..3 {
        site.change(false);
        thread::sleep(Duration::from_millis(300));
        assert_eq!(site.evidence()["retries"], 0);
    }
    retries(&site, 1);
    let still = site.host.snapshot();
    assert_eq!(still["cast"]["phase"], "idle");
    assert_eq!(still["cast_connection"]["error_code"], "cast_network");
    // The receiver is there now, but nobody told about a change.
    site.silent = None;
    site.stays_alone("without a change");
    assert!(site.waits());
    // Without any network there is nobody to ask.
    site.host.context.test_android_network(false);
    site.stays_alone("without a network");
    site.change(true);
    site.connected();
    assert_eq!(site.evidence()["retries"], 2);
}

#[test]
fn a_phone_that_comes_back_to_the_app_asks_again_until_its_wifi_is_awake() {
    use crate::native_host::lifecycle::{Lifecycle, Phase};
    let _serial = serial();
    let mut site = Site::new();
    Lifecycle(Arc::downgrade(&site.host.context)).enter(Phase::Foreground, None);
    site.prepare(site.receiver.qr());
    site.connect(json!({}));
    site.failed();
    // The same network, and after a moment it carries something again.
    let until = Instant::now() + Duration::from_secs(9);
    while site.evidence()["retries"] == 0 {
        assert!(Instant::now() < until, "{}", site.evidence());
        thread::sleep(Duration::from_millis(20));
    }
    assert!(site.waits());
    site.silent = None;
    site.connected();
    let evidence = site.evidence();
    assert_eq!(
        (&evidence["outcome"], &evidence["trigger"]),
        (&json!("answered"), &json!("resume"))
    );
}

#[test]
fn a_target_is_forgotten_with_what_a_person_does_next() {
    let _serial = serial();
    let cancel: Begin = |site| {
        site.host.post("/api/cast/disconnect", json!({})).unwrap();
        site.host.wait(|s| s["cast"]["phase"] == "idle");
    };
    let scan: Begin = |site| {
        site.host
            .post(
                "/api/purek/prepare",
                json!({"url":"http://192.168.250.9:9/d.xml"}),
            )
            .unwrap();
    };
    let expire: Begin = |site| {
        with_app(|app| {
            app.native().cast.network_retry.expire();
            Ok(())
        })
        .unwrap();
        site.host
            .wait(|s| s["cast_connection"]["network_retry"] == false);
    };
    for (what, act) in [("cancel", cancel), ("scan", scan), ("five minutes", expire)] {
        // Before a change, and while an attempt is on its way.
        for late in [false, true] {
            let mut site = Site::new();
            WAYS[0].1(&site);
            site.failed();
            if late {
                site.change(false);
                thread::sleep(Duration::from_millis(1_300));
            }
            act(&site);
            assert!(!site.waits(), "{what}");
            site.change(true);
            site.stays_alone(what);
        }
    }
    // Whatever was connected to, one press on Cancel ends it.
    for (way, begin) in WAYS {
        let site = Site::new();
        begin(&site);
        site.failed();
        assert!(site.waits(), "{way}");
        site.host.post("/api/cast/disconnect", json!({})).unwrap();
        assert!(!site.waits(), "{way}");
    }
    // Another receiver that is chosen meanwhile is the one that is connected.
    let mut site = Site::new();
    let other = Receiver::new();
    site.connect(json!({"purek_qr":site.receiver.qr()}));
    site.failed();
    site.change(false);
    thread::sleep(Duration::from_millis(1_300));
    let location = format!("http://{}/description", other.address);
    site.connect(json!({"url":location}));
    site.connected();
    site.change(true);
    thread::sleep(Duration::from_millis(1_800));
    assert_eq!(site.asked(), (0, 0, vec![]));
}

/// Only a way that is missing is worth waiting for.
#[test]
fn other_failures_do_not_wait_for_a_network() {
    let _serial = serial();
    type Fault = fn(&mut ReceiverState);
    let faults: [(&str, Fault); 2] = [
        ("authorization", |r| {
            r.fault_on = Some("SetDeviceAuthorization")
        }),
        ("description", |r| r.gated = true),
    ];
    for (stage, fault) in faults {
        let mut site = Site::new();
        site.silent = None;
        fault(&mut site.receiver.state.lock().unwrap());
        site.prepare(site.receiver.qr());
        site.connect(json!({}));
        let failed = site
            .host
            .wait(|s| s["cast"]["phase"] == "idle" && s["cast_connection"]["error_stage"] == stage);
        assert_eq!(failed["cast_connection"]["network_retry"], false, "{stage}");
        assert_eq!(site.evidence()["outcome"], "answered");
        site.change(true);
        site.stays_alone(stage);
    }
    // A refusal says that the network is right: the later steps say more.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let site = Site::new();
    site.prepare(sample_codes::venue(&address.to_string()));
    site.connect(json!({}));
    let refused = site.host.wait(|s| {
        s["cast"]["phase"] == "idle" && s["cast_connection"]["error_stage"] == "description"
    });
    assert_eq!(refused["cast_connection"]["network_retry"], false);
    assert_eq!(site.evidence()["outcome"], "refused");
    // Neither does a refusal in the next network, which ends the waiting.
    let mut site = Site::new();
    WAYS[0].1(&site);
    site.failed();
    site.receiver.state.lock().unwrap().gated = true;
    site.change(true);
    let failed = site
        .host
        .wait(|s| s["cast_connection"]["error_stage"] == "description");
    assert_eq!(failed["cast_connection"]["network_retry"], false);
    assert_eq!(site.asked().2, Vec::<String>::new());
}

/// Without any network at all it is the same: the way there is missing.
#[test]
fn a_host_without_a_network_connects_when_it_has_one() {
    let _serial = serial();
    let mut site = Site::new();
    let offline = HookGuard(&worker::TEST_NO_LAN);
    offline.0.store(true, Ordering::Release);
    site.host.context.test_android_network(false);
    site.connect(json!({"url":site.location()}));
    let failed = site.failed();
    assert_eq!(failed["cast_connection"]["error_stage"], "route");
    assert_eq!(failed["cast_connection"]["network_retry"], true);
    drop(offline);
    site.change(true);
    site.connected();
}

/// The address of a listed device can belong to another one elsewhere.
#[test]
fn another_device_at_the_same_address_is_left_alone() {
    let _serial = serial();
    let mut site = Site::new();
    WAYS[4].1(&site);
    site.failed();
    with_app(|app| {
        app.native().cast.network_retry.expect_another_device();
        Ok(())
    })
    .unwrap();
    site.change(true);
    let failed = site
        .host
        .wait(|s| s["cast_connection"]["error_code"] == "cast_identity_changed");
    assert_eq!(failed["cast_connection"]["network_retry"], false);
    assert_eq!(failed["cast_connection"]["connected"], false);
    assert_eq!(site.asked().2, Vec::<String>::new());
}

/// An attempt that finds nobody again leaves local playback alone, and so does
/// the wait for it.
#[test]
fn waiting_does_not_touch_local_playback() {
    let _serial = serial();
    let mut site = Site::playing(Host::new());
    round1::start_local_playback(&site.host);
    // At home the receiver would take playback before it is asked.
    WAYS[1].1(&site);
    site.failed();
    let operation = site.host.snapshot()["cast"]["operation_id"].clone();
    site.change(false);
    let until = Instant::now() + Duration::from_millis(3_500);
    while Instant::now() < until {
        let s = site.host.snapshot();
        assert_eq!(s["cast"]["owns_playback"], false);
        assert_eq!(s["cast"]["phase"], "idle");
        assert_eq!(s["cast"]["operation_id"], operation);
        assert_eq!(s["media_output"]["target"], "local");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(site.evidence()["retries"], 1);
}

#[test]
fn an_assisted_room_waits_with_the_remote_and_ends_with_its_permission() {
    let _serial = serial();
    for cancelled in [false, true] {
        let mut site = Site::new();
        let (identity, connection) = with_app(|app| {
            app.native().state_epoch = "fixture-host-epoch".into();
            let identity = Identity {
                token: app.native_join_remote("", "phone".into())?,
                loopback: false,
                client: "phone".into(),
            };
            app.native_register(&identity, &json!({"name":"Alice","claim":true}), false, 2.0)?;
            let id = assistance::open_lan(app, &identity)?;
            Ok((identity, id))
        })
        .unwrap();
        let context = site.host.context.clone();
        let remote = |request| {
            let body = json!({"connection_id":connection,"request":request});
            assistance::lan_route(&context, &identity, &body).unwrap()
        };
        let session = remote(json!({"operation":"ktv.scan.request"}));
        let id = session["session"]["request_id"].clone();
        let epoch = session["host_epoch"].clone();
        let ask = |operation| json!({"operation":operation,"request_id":id,"host_epoch":epoch});
        site.host.post("/api/ktv/host", ask("approve")).unwrap();
        let mut submit = ask("ktv.scan.submit");
        submit["url"] = json!(site.receiver.qr());
        remote(submit);
        remote(ask("ktv.authorization.check"));
        site.failed();
        let view = || with_app(|app| Ok(assistance::connection_frame(app, &connection))).unwrap();
        let waiting = view();
        assert_eq!(waiting["session"]["status"], "error");
        assert_eq!(waiting["session"]["error_code"], "cast_network");
        assert_eq!(waiting["session"]["network_retry"], true);
        if cancelled {
            remote(ask("ktv.scan.cancel"));
            assert!(view()["session"].get("network_retry").is_none());
            assert!(!site.waits());
            site.change(true);
            site.stays_alone("a cancelled assistance");
        } else {
            site.change(true);
            site.connected();
            assert_eq!(view()["session"]["status"], "completed");
            assert_eq!(site.evidence()["retries"], 1);
        }
    }
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Whole-Host "Find devices": the real native HTTP Host, cast worker, Rust
//! discovery and production static pages. Kept outside `cast_session`, whose
//! ignored cases form the companion list CI pins; this one needs Node and
//! Playwright and runs through `npm run test:cast-scan`. Only the network is
//! replaced: a loopback SSDP responder and a description server that answers
//! exactly like an unpaired DpsPlayer (pupnp 204 with its 49-byte status page).
use crate::app_state::AppStateRequest;
use crate::dlna::discovery::diagnostic_fixture;
use crate::dlna::test_support::{CountingFixture, DPSPLAYER_UNPAIRED_204, Reply};
use serde_json::json;
use std::net::{Ipv4Addr, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

#[test]
#[ignore = "requires Node 24 and Playwright Chromium; invoked by npm run test:cast-scan"]
fn host_find_devices_lists_unpaired_dpsplayer_for_scan_authorization() {
    let _owned = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap();
    let directory = PathBuf::from(
        std::env::var_os("BILIKARA_TEST_CAST_SCAN_HOME").expect("isolated test home"),
    );
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();

    let description = CountingFixture::start(Reply::verbatim(204, DPSPLAYER_UNPAIRED_204));
    let location = format!("http://{}/description.xml", description.address);
    let ssdp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    ssdp.set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let destination = ssdp.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let responder = {
        let stop = stop.clone();
        thread::spawn(move || {
            let mut buffer = [0; 2048];
            let mut searches = 0;
            while !stop.load(Ordering::SeqCst) {
                if let Ok((size, peer)) = ssdp.recv_from(&mut buffer) {
                    if !buffer[..size].starts_with(b"M-SEARCH ") {
                        continue;
                    }
                    searches += 1;
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=100\r\nEXT:\r\nLOCATION: {location}\r\nSERVER: Windows/10.0 UPnP/1.0 Portable SDK for UPnP devices/17.1.8\r\nST: urn:schemas-upnp-org:device:MediaRenderer:1\r\nUSN: uuid:b73f7bba-0000-0000-0000-000000000002::urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n"
                    );
                    let _ = ssdp.send_to(reply.as_bytes(), peer);
                }
            }
            searches
        })
    };
    // A short window, so the page also observes the scan's final publication.
    let _scans = diagnostic_fixture::route_host_scans(destination, Duration::from_secs(4));

    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
    let seed = serde_json::from_value(json!({"session_users":["Fixture singer"],"session_started_at":1.0,"session_played_file":"fixture.json","updated_at":1.0})).unwrap();
    assert!(
        crate::initialize_native_host(&directory, seed)
            .error()
            .is_none()
    );
    let assets = super::desktop::asset_source(&repository.join("static")).unwrap();
    let host = super::start(&directory, assets, true, None).unwrap();

    let result = std::process::Command::new(
        std::env::var_os("BILIKARA_TEST_NODE").expect("Node executable"),
    )
    .arg(repository.join("tests/cast_scan_gate_browser.mjs"))
    .current_dir(&repository)
    .env("BILIKARA_TEST_CAST_SCAN_BOOTSTRAP", host.bootstrap_url())
    .env(
        "BILIKARA_TEST_CAST_SCAN_ADDRESS",
        description.address.to_string(),
    )
    .output()
    .unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(stdout.contains("cast-scan-gate-ok"), "{stdout}");

    // One scan fetched the description once. The fixture accepts only GET, so
    // no SetDeviceAuthorization (pairing) request reached the receiver.
    assert_eq!(description.count(), 1);
    stop.store(true, Ordering::SeqCst);
    assert!(responder.join().unwrap() > 0, "the Host sent M-SEARCH");
    drop(host);
    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
}

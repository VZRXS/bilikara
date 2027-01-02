// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Process-local host memory. Serialize only tests that use the real mirror key.
use super::*;

thread_local! {
    pub(super) static PROXY: std::cell::Cell<Option<std::net::SocketAddr>> = const { std::cell::Cell::new(None) };
}

pub(super) static SAMPLES: Mutex<()> = Mutex::new(());

#[test]
fn remembered_order_skips_peers_duplicates_and_the_fourth_host() {
    let _serial = SAMPLES.lock().unwrap();
    let a = "a.akamaized.net";
    let b = "upos-b.bilivideo.com";
    let c = "upos-c.bilivideo.com";
    let input = DownloadRequest {
        schema_version: 1,
        candidates: ["node.mcdn.akamaized.net", a, a, "127.0.0.1", b, c]
            .map(|host| DownloadCandidate {
                url: format!("http://{host}/media"),
                headers: Vec::new(),
            })
            .into(),
        destination: "unused".into(),
        connect_timeout_ms: 1000,
        request_timeout_ms: 5000,
        attempts_per_candidate: 1,
    };
    let now = Instant::now();
    let old = now + Duration::from_secs(10);
    SPEEDS.lock().unwrap().extend([
        (BILIBILI_UPOS_MIRROR_HOST.into(), (old, 100)),
        (a.into(), (old, 149)),
        (b.into(), (old, 151)),
        (c.into(), (old, 1000)),
    ]);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let gate = Arc::new(crate::download_pacing::Gate::default());
    let mut client = Client::new(
        &input,
        media_redirects(TrackFacts::default()),
        &|| false,
        Some(MEDIA_IDLE_TIMEOUT),
        TransferPurpose::Cache(Some(gate.track(1)), Some(TrackFacts::default())),
    )
    .unwrap();
    client.local_proxy(listener.local_addr().unwrap());
    let measuring = MEASURING.lock().unwrap();
    let started = Instant::now();
    assert_eq!(choose(&client, &input), Some(4));
    assert!(started.elapsed() < Duration::from_millis(250));
    drop(measuring);
    assert_eq!(
        client.facts.summary()["speeds"],
        serde_json::json!([100, 149, 151])
    );
    SPEEDS.lock().unwrap().get_mut(b).unwrap().1 = 0;
    assert_eq!(choose(&client, &input), None);
    assert_eq!(SPEEDS.lock().unwrap()[b], (old, 0));

    #[cfg(feature = "native-host")]
    {
        use bilikara_rust::download_pacing::{Input, Policy};
        gate.publish(
            Policy::default().step(Input {
                stream: Some((1, 1)),
                ..Default::default()
            }),
            0,
        );
        assert!(client.limited());
        SPEEDS.lock().unwrap().insert(b.into(), (now, 2000));
        assert_eq!(choose(&client, &input), None);
        assert!(!SPEEDS.lock().unwrap().contains_key(b));
        SPEEDS.lock().unwrap().insert(a.into(), (old, 150));
        assert_eq!(choose(&client, &input), Some(1));
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    for host in [BILIBILI_UPOS_MIRROR_HOST, a, b, c] {
        SPEEDS.lock().unwrap().remove(host);
    }
}

#[test]
fn a_refused_host_cannot_be_reached_by_redirect() {
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let facts = TrackFacts::default();
    facts
        .0
        .lock()
        .unwrap()
        .refused
        .insert("localhost".into(), 403);
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0; 1024];
        assert!(stream.read(&mut buf).unwrap() > 0);
        write!(
            stream,
            "HTTP/1.1 302 Found\r\nLocation: http://localhost:{}/next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            addr.port()
        ).unwrap();
        listener
    });
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(media_redirects(facts))
        .build()
        .unwrap();
    let err = client
        .get(format!("http://{addr}/start"))
        .send()
        .unwrap_err();
    assert!(err.is_redirect());
    let listener = server.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use download_bench::server::{Config, Protocol, Report, Server};
use download_bench::{Result, fill};
use reqwest::{Client, Version, header};
use std::time::Duration;
use tokio::sync::oneshot;

struct Fixture {
    base: String,
    client: Client,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<Result<Report>>,
}

impl Fixture {
    async fn new(config: Config) -> Result<Self> {
        let server = Server::bind(config).await?;
        let mut builder = Client::builder().no_proxy().timeout(Duration::from_secs(5));
        let scheme = if let Some(path) = &server.ready.cert {
            builder =
                builder.tls_certs_only([reqwest::Certificate::from_pem(&std::fs::read(path)?)?]);
            "https"
        } else {
            "http"
        };
        let base = format!("{scheme}://localhost:{}", server.ready.port);
        let client = builder.build()?;
        let (stop, rx) = oneshot::channel();
        let task = tokio::spawn(server.run(async move {
            let _ = rx.await;
        }));
        Ok(Self {
            base,
            client,
            stop,
            task,
        })
    }

    async fn finish(self) -> Result<Report> {
        drop(self.client);
        let _ = self.stop.send(());
        self.task.await?
    }
}

#[tokio::test]
async fn real_ranges_statuses_and_protocols() -> Result<()> {
    for protocol in [Protocol::Http, Protocol::Tls, Protocol::Alpn] {
        let server = Fixture::new(Config {
            protocol,
            total: 31,
            ..Config::default()
        })
        .await?;
        let url = format!("{}/31/9", server.base);
        let version = if protocol == Protocol::Alpn {
            Version::HTTP_2
        } else {
            Version::HTTP_11
        };
        for (range, start, len) in [
            ("bytes=0-0", 0, 1),
            ("bytes=3-", 3, 28),
            ("bytes=-2", 29, 2),
            ("bytes=29-90", 29, 2),
        ] {
            let res = server
                .client
                .get(&url)
                .header(header::RANGE, range)
                .send()
                .await?;
            assert_eq!(res.version(), version);
            assert_eq!(res.status(), 206);
            assert_eq!(res.content_length(), Some(len));
            assert_eq!(
                res.headers()[header::CONTENT_RANGE].to_str()?,
                format!("bytes {start}-{}/31", start + len - 1)
            );
            let mut buf = vec![0; len as usize];
            fill(start, 9, &mut buf);
            assert_eq!(res.bytes().await?.as_ref(), buf.as_slice());
        }
        let res = server
            .client
            .get(&url)
            .header(header::RANGE, "bytes=31-")
            .send()
            .await?;
        assert_eq!(res.status(), 416);
        assert_eq!(res.headers()[header::CONTENT_RANGE], "bytes */31");
        assert!(res.bytes().await?.is_empty());
        let res = server.client.get(&url).send().await?;
        assert_eq!(res.status(), 200);
        assert_eq!(res.bytes().await?.len(), 31);
        let zero = server
            .client
            .get(format!("{}/0/9", server.base))
            .header(header::RANGE, "bytes=0-")
            .send()
            .await?;
        assert_eq!(zero.status(), 416);
        assert_eq!(zero.headers()[header::CONTENT_RANGE], "bytes */0");
        let log = server.finish().await?;
        assert_eq!(log.requests.len(), 7);
        assert_eq!(log.unique_bytes, 31);
        assert!(log.t90_us.is_some());
        assert_eq!(log.requests.iter().map(|hit| hit.bytes).sum::<u64>(), 64);
        assert!(log.requests.iter().all(|r| !r.aborted));
        assert!(log.connections.iter().map(|c| c.wire_bytes).sum::<u64>() > 64);
        if protocol == Protocol::Alpn {
            assert!(log.requests.iter().all(|r| r.stream % 2 == 1));
            assert!(log.connections.iter().any(|c| c.handshake_us.is_some()));
        }
    }
    Ok(())
}

#[tokio::test]
async fn limits_count_connections_and_not_requests() -> Result<()> {
    for reject in [403, 429] {
        let server = Fixture::new(Config {
            limit: Some(1),
            reject: Some(reject),
            ..Config::default()
        })
        .await?;
        let url = format!("{}/100/1", server.base);
        for _ in 0..2 {
            assert_eq!(
                server.client.get(&url).send().await?.bytes().await?.len(),
                100
            );
        }
        let other = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()?;
        assert_eq!(other.get(&url).send().await?.status().as_u16(), reject);
        let log = server.finish().await?;
        assert_eq!(log.connections.len(), 2);
        assert!(log.connections[1].rejected);
    }
    Ok(())
}

#[tokio::test]
async fn skip_probe_then_select_every_fourth_data_connection() -> Result<()> {
    let server = Fixture::new(Config {
        skip: 1,
        every: 4,
        first: 8,
        ..Config::default()
    })
    .await?;
    let url = format!("{}/65536/123", server.base);
    for _ in 0..10 {
        let response = server
            .client
            .get(&url)
            .header(header::CONNECTION, "close")
            .send()
            .await?;
        assert_eq!(response.bytes().await?.len(), 65536);
    }
    let log = server.finish().await?;
    assert_eq!(log.connections.len(), 10);
    for (i, connection) in log.connections.iter().enumerate() {
        assert_eq!(connection.selected, i == 1 || i == 5);
        assert_eq!(
            connection.tcp_sent.is_some(),
            connection.tcp_retrans.is_some()
        );
        if let Some(sent) = connection.tcp_sent {
            assert!(sent >= 65536);
            assert!(sent <= connection.wire_bytes + connection.tcp_retrans.unwrap());
        }
    }
    Ok(())
}

#[tokio::test]
async fn bucket_and_slowdown_are_shared_by_successive_requests() -> Result<()> {
    for by_time in [true, false] {
        let server = Fixture::new(Config {
            rate_bps: 1048576,
            burst: 4096,
            every: 2,
            slow_bps: 262144,
            slow_after_bytes: (!by_time).then_some(32768),
            slow_after_ms: by_time.then_some(10),
            ..Config::default()
        })
        .await?;
        for _ in 0..2 {
            let response = server
                .client
                .get(format!("{}/65536/83", server.base))
                .send()
                .await?;
            assert_eq!(response.bytes().await?.len(), 65536);
        }
        let log = server.finish().await?;
        assert_eq!(log.connections.len(), 1);
        assert!(log.connections[0].slow);
        // The second 64 KiB costs at least (64 - 4) KiB / 256 KiB/s.
        let hit = &log.requests[1];
        assert!(hit.last_us.unwrap() - hit.request_us >= 230_000);
    }
    Ok(())
}

#[tokio::test]
async fn actual_clients_use_the_temporary_fixture_certificate() -> Result<()> {
    // Use separate processes: SSL_CERT_FILE is read when the verifier starts.
    let dir = tempfile::tempdir()?;
    let server = Server::bind(Config {
        protocol: Protocol::Alpn,
        total: 5242897,
        ..Config::default()
    })
    .await?;
    let cert = server.ready.cert.clone().unwrap();
    let case = serde_json::json!({
        "client": "product", "port":server.ready.port, "tls":true,
        "seed":47, "sizes":[5242897]
    });
    let (stop, rx) = oneshot::channel();
    let task = tokio::spawn(server.run(async move {
        let _ = rx.await;
    }));
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_bench-client"));
    command
        .arg(case.to_string())
        .env("SSL_CERT_FILE", &cert)
        .env_remove("SSL_CERT_DIR")
        .env("NO_PROXY", "*")
        .env("no_proxy", "*")
        .current_dir(dir.path());
    let output = tokio::task::spawn_blocking(move || command.output()).await??;
    let _ = stop.send(());
    let log = task.await??;
    assert!(!cert.exists());
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert!(report.get("verified_us").is_some(), "{report}");
    assert_eq!(log.unique_bytes, 5242897);
    assert!(log.connections.iter().any(|c| c.protocol == Some("h2")));
    assert!(log.requests[0].range.is_none());
    assert!(log.requests.len() >= 3);
    Ok(())
}

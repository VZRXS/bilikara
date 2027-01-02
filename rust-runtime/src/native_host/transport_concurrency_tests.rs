// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Real HTTP requests on the production two-worker router. Slow synchronous
//! state/asset work must not prevent the independent health route from running.
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::{Condvar, Mutex, atomic::AtomicUsize};
use std::time::Instant;

#[derive(Default)]
struct Stall(Mutex<bool>, Condvar);
impl Stall {
    fn wait(&self) {
        let (released, _) = self
            .1
            .wait_timeout_while(self.0.lock().unwrap(), Duration::from_secs(5), |v| !*v)
            .unwrap();
        assert!(*released, "test stall was not released");
    }
    fn release(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }
}
struct Release<'a>(&'a Stall);
impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.0.release();
    }
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "HTTP requests did not enter the stall"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn request(port: u16, path: &str) -> TcpStream {
    let mut socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    write!(socket, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: bilikara_native=transport-fixture\r\nConnection: close\r\n\r\n").unwrap();
    socket
}

pub(super) fn http_context(port: u16, assets: AssetSource) -> Arc<HostContext> {
    Arc::new(HostContext {
        sample_root: None,
        directory: PathBuf::new(),
        cache_root: PathBuf::new(),
        assets,
        stop: Arc::new(AtomicBool::new(false)),
        api_slots: Arc::new(Semaphore::new(32)),
        ear_slots: Arc::new(Semaphore::new(16)),
        export_slots: Arc::new(Semaphore::new(1)),
        stats: Default::default(),
        export_renderer: Default::default(),
        prepared_diagnostic: Default::default(),
        port,
        desktop: true,
        bind_address: std::net::Ipv4Addr::LOCALHOST,
        network: Default::default(),
        allowed_hosts: Default::default(),
        bbdown: None,
        aria2: Mutex::new(None),
        aria2_prepare: Mutex::new(()),
        shutdown_token: None,
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        local_media: std::sync::Mutex::default(),
        desktop_installation: None,
        cleanup: Default::default(),
        workers: Mutex::new(Vec::new()),
    })
}

fn health_while_stalled(assets: AssetSource, release: &Stall, stalled: impl Fn() -> bool) -> bool {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let context = http_context(port, assets);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let _release = Release(release);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let entered = Arc::new(AtomicUsize::new(0));
    let requests_entered = entered.clone();
    runtime.spawn(async move {
        let router =
            Router::new()
                .fallback(handle)
                .with_state(context)
                .layer(axum::middleware::from_fn(
                    move |request: Request<Body>, next: axum::middleware::Next| {
                        let entered = requests_entered.clone();
                        async move {
                            if request.uri().path() == "/app.js" {
                                entered.fetch_add(1, Ordering::AcqRel);
                            }
                            next.run(request).await
                        }
                    },
                ));
        axum::serve(
            tokio::net::TcpListener::from_std(listener).unwrap(),
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async {
            let _ = stopped.await;
        })
        .await
        .unwrap();
    });
    let pending = [request(port, "/app.js"), request(port, "/app.js")];
    wait_until(|| entered.load(Ordering::Acquire) == 2 && stalled());
    let mut line = String::new();
    let health = BufReader::new(request(port, "/api/health")).read_line(&mut line);
    release.release();
    for socket in pending {
        let mut status = String::new();
        BufReader::new(socket).read_line(&mut status).unwrap();
        assert!(
            status.starts_with("HTTP/1.1 200 "),
            "pending asset request: {status}"
        );
    }
    let _ = stop.send(());
    runtime.shutdown_timeout(Duration::from_secs(3));
    health.is_ok() && line.starts_with("HTTP/1.1 200 ")
}

fn isolated(action: impl FnOnce()) {
    let _owned = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let previous = with_app(|app| {
        let previous = std::mem::take(app.native());
        app.native().host_token = "transport-fixture".into();
        Ok(previous)
    })
    .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action));
    with_app(|app| {
        *app.native() = previous;
        Ok(())
    })
    .unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn stalled_state_admission_keeps_http_health_responsive() {
    isolated(|| {
        let stall = Stall::default();
        let held = AtomicBool::new(false);
        let responsive = thread::scope(|scope| {
            scope.spawn(|| {
                with_app(|_| {
                    held.store(true, Ordering::Release);
                    stall.wait();
                    Ok(())
                })
                .unwrap()
            });
            wait_until(|| held.load(Ordering::Acquire));
            health_while_stalled(
                Arc::new(|_| {
                    Some(Asset {
                        bytes: b"fixture".to_vec(),
                        mime: "text/javascript".into(),
                    })
                }),
                &stall,
                || true,
            )
        });
        assert!(
            responsive,
            "state admission must not occupy the HTTP I/O workers"
        );
    });
}

#[test]
fn stalled_asset_reads_keep_http_health_responsive() {
    isolated(|| {
        let stall = Arc::new(Stall::default());
        let reads = Arc::new(AtomicUsize::new(0));
        let assets = {
            let stall = stall.clone();
            let reads = reads.clone();
            Arc::new(move |_: &str| {
                reads.fetch_add(1, Ordering::AcqRel);
                stall.wait();
                Some(Asset {
                    bytes: b"fixture".to_vec(),
                    mime: "text/javascript".into(),
                })
            }) as AssetSource
        };
        let responsive =
            health_while_stalled(assets, &stall, || reads.load(Ordering::Acquire) == 2);
        assert!(
            responsive,
            "filesystem reads must not occupy the HTTP I/O workers"
        );
    });
}

#[test]
fn uncontended_lease_cleanup_remains_immediate_and_runs_once() {
    isolated(|| {
        let calls = Arc::new(AtomicUsize::new(0));
        let completed = calls.clone();
        retire_state(move |_| {
            completed.fetch_add(1, Ordering::AcqRel);
            Ok(())
        });
        assert_eq!(calls.load(Ordering::Acquire), 1);
    });
}

#[test]
fn contended_lease_cleanup_keeps_async_workers_running_and_drains_on_shutdown() {
    isolated(|| {
        let stall = Stall::default();
        let held = AtomicBool::new(false);
        let entered = Arc::new(AtomicUsize::new(0));
        let completed = Arc::new(AtomicUsize::new(0));
        let responsive = thread::scope(|scope| {
            scope.spawn(|| {
                with_app(|_| {
                    held.store(true, Ordering::Release);
                    stall.wait();
                    Ok(())
                })
                .unwrap()
            });
            wait_until(|| held.load(Ordering::Acquire));
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            let _release = Release(&stall);
            for _ in 0..2 {
                let entered = entered.clone();
                let completed = completed.clone();
                runtime.spawn(async move {
                    entered.fetch_add(1, Ordering::AcqRel);
                    retire_state(move |_| {
                        completed.fetch_add(1, Ordering::AcqRel);
                        Ok(())
                    });
                });
            }
            wait_until(|| entered.load(Ordering::Acquire) == 2);
            let (tick, ticked) = std::sync::mpsc::channel();
            runtime.spawn(async move {
                tokio::time::sleep(Duration::from_millis(1)).await;
                let _ = tick.send(());
            });
            let responsive = ticked.recv_timeout(Duration::from_millis(500)).is_ok();
            assert_eq!(completed.load(Ordering::Acquire), 0);
            stall.release();
            runtime.shutdown_timeout(Duration::from_secs(3));
            assert_eq!(completed.load(Ordering::Acquire), 2);
            responsive
        });
        assert!(
            responsive,
            "lease cancellation must not park the I/O workers"
        );
    });
}

#[test]
fn prepared_diagnostics_require_loopback_host_cookie_for_both_routes() {
    let _owned = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
    let remote = app.native_join_remote("", "remote-cookie".into()).unwrap();
    let previous = with_app(|current| Ok(std::mem::replace(current, app))).unwrap();
    let result = std::panic::catch_unwind(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let context = http_context(9123, Arc::new(|_| None));
            let get = "/api/diagnostics/prepared/missing?format=txt";
            for (method, path) in [
                (Method::POST, "/api/diagnostics/prepare"),
                (Method::GET, get),
            ] {
                for (cookie, peer) in [
                    ("", "127.0.0.1:1"),
                    (remote.as_str(), "127.0.0.1:1"),
                    (&host.token, "192.168.1.2:1"),
                ] {
                    let mut request = Request::builder()
                        .method(method.clone())
                        .uri(path)
                        .header("host", "127.0.0.1:9123")
                        .header("content-type", "application/json");
                    if !cookie.is_empty() {
                        request = request.header("cookie", format!("bilikara_native={cookie}"));
                    }
                    assert_eq!(
                        handle_inner(
                            context.clone(),
                            peer.parse().unwrap(),
                            request.body(Body::from("{}")).unwrap()
                        )
                        .await
                        .unwrap_err()
                        .status,
                        403
                    );
                }
            }
            let request = Request::builder()
                .uri(get)
                .header("host", "127.0.0.1:9123")
                .header("cookie", format!("bilikara_native={}", host.token))
                .body(Body::empty())
                .unwrap();
            assert_eq!(
                handle_inner(context, "127.0.0.1:1".parse().unwrap(), request)
                    .await
                    .unwrap_err()
                    .code,
                "diagnostics_missing"
            );
        });
    });
    with_app(|current| {
        *current = previous;
        Ok(())
    })
    .unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn pacing_setting_host_only_versioned_and_immediate() {
    use bilikara_rust::download_pacing::{Input, Policy};
    let owned = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
    let phone = Identity {
        token: app.native_join_remote("", "remote".into()).unwrap(),
        loopback: false,
        client: "tab".into(),
    };
    assert!(!app.native_authorize(&phone, false).unwrap());
    let gate = app.native().pacing.gate.clone();
    let track = gate.track(7);
    assert!(app.native_ear_enabled().unwrap());
    assert!(app.native().pacing_observation((0, 0), None).is_none());
    assert_eq!(track.read_budget(65536, || Ok(())).unwrap(), (65536, None));
    let previous = with_app(|current| Ok(std::mem::replace(current, app))).unwrap();
    let result = std::panic::catch_unwind(|| {
        let context = http_context(9123, Arc::new(|_| None));
        let change = |identity: &Identity, enabled: bool, version: u64| {
            api::dispatch(
                &context,
                identity,
                identity.loopback,
                &Method::POST,
                "/api/player/cast-download-pacing",
                "",
                json!({"enabled":enabled,"expected_version":version}),
            )
        };
        assert_eq!(change(&phone, false, 0).unwrap_err().status, 403);
        let live = Policy::default().step(Input {
            stream: Some((7, 4)),
            ..Default::default()
        });
        gate.publish(live, 0);
        assert!(track.read_budget(65536, || Ok(())).unwrap().1.is_some());
        let off = change(&host, false, 0).unwrap();
        assert_eq!(off["player_settings"]["cast_download_pacing_version"], 1);
        assert_eq!(
            off["player_settings"]["cast_download_pacing_enabled"],
            false
        );
        gate.publish(live, 200);
        assert_eq!(track.read_budget(65536, || Ok(())).unwrap(), (65536, None));
        assert_eq!(change(&host, true, 0).unwrap_err().status, 409);
        let remote = with_app(|state| state.native_snapshot(false)).unwrap();
        assert_eq!(
            remote["player_settings"]["cast_download_pacing_enabled"],
            false
        );
        assert_eq!(
            change(&host, true, 1).unwrap()["player_settings"]["cast_download_pacing_version"],
            2
        );
        assert!(track.read_budget(65536, || Ok(())).unwrap().1.is_some());
    });
    with_app(|current| {
        *current = previous;
        Ok(())
    })
    .unwrap();
    drop(owned);
    if let Err(e) = result {
        std::panic::resume_unwind(e)
    }
}

#[test]
fn diagnostics_render_leaves_the_cast_and_app_locks_free() {
    use crate::dlna::diagnostics::{Platform, REPORT_LOCK_PROBE, SessionTrace, TargetKind};
    let _owned = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
    let trace =
        Arc::new(SessionTrace::new(Platform::Windows, TargetKind::Generic, "0.9.0", "11").unwrap());
    app.native().cast.trace = Some(trace);
    let previous = with_app(|current| Ok(std::mem::replace(current, app))).unwrap();
    let result = std::panic::catch_unwind(|| {
        let mut context = http_context(9123, Arc::new(|_| None));
        Arc::get_mut(&mut context).unwrap().directory = std::env::temp_dir().join(token().unwrap());
        REPORT_LOCK_PROBE.set(Some((false, false)));
        let (mut request, report) = diagnostics::capture(&context, &host, &json!({})).unwrap();
        let available = REPORT_LOCK_PROBE.take();
        request.connectivity_override = Some(json!({}));
        let archive = diagnostics::assemble(&request, report.as_ref()).unwrap();
        assert!(archive.files.contains_key("diagnostics.cast.json"));
        use base64::Engine;
        let body = base64::engine::general_purpose::STANDARD
            .decode(&archive.files["runtime-state.json"])
            .unwrap();
        let runtime: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            runtime["player_settings"]["cast_download_pacing_enabled"],
            true
        );
        assert_eq!(
            available,
            Some((true, true)),
            "AppState and trace during report rendering"
        );
    });
    REPORT_LOCK_PROBE.set(None);
    with_app(|current| {
        *current = previous;
        Ok(())
    })
    .unwrap();
    drop(_owned);
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

#[test]
fn contributor_key_is_host_private_and_only_presence_reaches_diagnostics() {
    use base64::Engine;
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
    let remote = Identity {
        token: app.native_join_remote("", "remote".into()).unwrap(),
        loopback: false,
        client: "remote".into(),
    };
    let previous = with_app(|current| Ok(std::mem::replace(current, app))).unwrap();
    let directory = std::env::temp_dir().join(format!("catalog-contributor-{}", token().unwrap()));
    std::fs::create_dir(&directory).unwrap();
    let result = std::panic::catch_unwind(|| {
        let mut context = http_context(9123, Arc::new(|_| None));
        Arc::get_mut(&mut context).unwrap().directory = directory.clone();
        let route = |who: &Identity, method: &Method, body| {
            api::dispatch(
                &context,
                who,
                who.loopback,
                method,
                "/api/catalog/contributor-key",
                "",
                body,
            )
        };
        let key = "host-private-contributor-fixture";
        assert_eq!(
            route(&host, &Method::GET, Value::Null).unwrap(),
            json!({"configured":false})
        );
        for method in [Method::GET, Method::POST] {
            assert_eq!(
                route(&remote, &method, json!({"key":"other"}))
                    .unwrap_err()
                    .status,
                403
            );
        }
        assert_eq!(
            route(&host, &Method::POST, json!({"key":key})).unwrap(),
            json!({"configured":true})
        );
        assert_eq!(
            route(&host, &Method::GET, Value::Null).unwrap(),
            json!({"configured":true})
        );
        let expected = serde_json::from_value(json!(format!("Bearer {key}"))).unwrap();
        assert_eq!(
            catalog_append::completion(&directory).authorization,
            expected
        );
        assert!(route(&host, &Method::POST, json!({"key":"a\nb"})).is_err());
        let remote_state = with_app(|app| app.native_snapshot(false))
            .unwrap()
            .to_string();
        assert!(!remote_state.contains(key) && !remote_state.contains("pool_contributor"));
        let (mut request, _) = diagnostics::capture(&context, &host, &json!({})).unwrap();
        assert_eq!(
            request.runtime_state["diagnostics"]["pool_contributor_configured"],
            true
        );
        request.connectivity_override = Some(json!({}));
        let diagnostic = crate::diagnostics::build_diagnostic_artifact(&request).unwrap();
        for (name, file) in diagnostic.files {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(file)
                .unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains(key), "{name}");
        }
        assert!(!diagnostic.markdown.contains(key));
        assert!(diagnostic.markdown.contains("pool_contributor_configured"));
        assert_eq!(
            route(&host, &Method::POST, json!({"key":""})).unwrap(),
            json!({"configured":false})
        );
        assert!(!contributor_key::configured(&directory).unwrap());
        assert_eq!(
            catalog_append::completion(&directory).authorization,
            Default::default()
        );
    });
    with_app(|app| {
        *app = previous;
        Ok(())
    })
    .unwrap();
    std::fs::remove_dir_all(directory).unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

//! LAN ear-monitor transport. Clock samples share the playback-anchor origin.
//! GET /api/ear-monitor/clock is authenticated before sampling and bypasses
//! ordinary API slots. Listener leases are transient; only Q5 is persisted.
use super::*;
use crate::app_state::AppState;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::time::Instant;

#[derive(Default)]
pub(crate) struct ClockRequests(HashMap<String, VecDeque<Instant>>);

impl ClockRequests {
    fn admit(&mut self, token: &str, instant: Instant) -> Result<(), ApiError> {
        // A rolling second, with bounded digests only; client/tab headers cannot
        // evade the per-device budget. Expired devices need no background task.
        self.0.retain(|_, requests| {
            while requests
                .front()
                .is_some_and(|t| instant.saturating_duration_since(*t) >= Duration::from_secs(1))
            {
                requests.pop_front();
            }
            !requests.is_empty()
        });
        let digest = format!("{:x}", Sha256::digest(token.as_bytes()));
        if !self.0.contains_key(&digest) && self.0.len() >= 1024 {
            return Err(busy());
        }
        let requests = self.0.entry(digest).or_default();
        if requests.len() >= 10 {
            return Err(busy());
        }
        requests.push_back(instant);
        Ok(())
    }
}

fn busy() -> ApiError {
    ApiError::new(429, "ear_monitor_busy", "耳返请求较多，请稍后重试")
}

fn lan_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let octets = ip.octets();
            // S2: match the existing private cast transport's RFC 6598 rule.
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || (octets[0] == 100 && octets[1] & 0xc0 == 0x40)
        }
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or_else(
            || ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
            |ip| lan_address(IpAddr::V4(ip)),
        ),
    }
}

fn authorize_clock(
    app: &mut AppState,
    identity: &Identity,
    address: IpAddr,
    instant: Instant,
) -> Result<(), ApiError> {
    app.native_authorize(identity, false)?;
    if !app.native_ear_enabled()? {
        return Err(ApiError::new(
            403,
            "ear_monitor_disabled",
            "Host 已关闭局域网耳返",
        ));
    }
    if !lan_address(address) {
        return Err(ApiError::new(
            403,
            "ear_monitor_unavailable",
            "耳返仅限局域网使用",
        ));
    }
    app.native()
        .ear_clock_requests
        .admit(&identity.token, instant)
}

pub(super) async fn clock(identity: Identity, address: IpAddr) -> Result<Response, ApiError> {
    state_task(move |app| authorize_clock(app, &identity, address, Instant::now())).await?;
    // Stamp after authorization: no snapshot serialization or I/O between this
    // sample and the response, and no AppState lock while reading the clock.
    Ok(json_response(
        200,
        json!({"ok":true,"data":{"host_mono_ms":host_mono_ms()}}),
    ))
}

pub(super) fn heartbeat(revision: u64) -> String {
    format!(
        "event: heartbeat\ndata: {{\"state_revision\":{revision},\"host_mono_ms\":{}}}\n\n",
        host_mono_ms()
    )
}

pub(super) async fn route(
    context: Arc<HostContext>,
    identity: Identity,
    address: IpAddr,
    request: Request<Body>,
) -> Result<Response, ApiError> {
    let path = request.uri().path().to_owned();
    if path == "/api/ear-monitor/settings" && request.method() == Method::POST {
        let auth = identity.clone();
        state_task(move |app| app.native_authorize(&auth, true)).await?;
        let _permit = context
            .api_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        if !request
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("application/json"))
        {
            return Err(ApiError::new(415, "content_type", "仅支持 JSON 请求"));
        }
        let bytes =
            tokio::time::timeout(Duration::from_secs(5), to_bytes(request.into_body(), 1024))
                .await
                .map_err(|_| ApiError::new(408, "timeout", "请求接收超时"))?
                .map_err(|_| ApiError::invalid("设置请求过大"))?;
        let body: Value =
            serde_json::from_slice(&bytes).map_err(|_| ApiError::invalid("无效的耳返设置"))?;
        let enabled = body["enabled"]
            .as_bool()
            .ok_or_else(|| ApiError::invalid("缺少耳返开关状态"))?;
        let snapshot = state_task(move |app| {
            app.native_authorize(&identity, true)?;
            app.native_execute(crate::app_state::AppStateRequest::SetEarMonitorEnabled {
                schema_version: 1,
                enabled,
                now: now(),
            })?;
            app.native_snapshot(true)
        })
        .await?;
        return Ok(json_response(200, json!({"ok":true,"data":snapshot})));
    }
    Err(ApiError::new(404, "not_found", "耳返接口不存在"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_authorization_and_rolling_device_budget() {
        let (mut app, _) = crate::app_state::native_session::ear_monitor_tests::setup();
        let revision = app.native().revision;
        let host = Identity {
            token: "host".into(),
            loopback: true,
            client: "tab".into(),
        };
        let local = "127.0.0.1".parse().unwrap();
        let instant = Instant::now();
        assert!(
            authorize_clock(
                &mut app,
                &Identity {
                    token: "forged".into(),
                    ..host.clone()
                },
                local,
                instant
            )
            .is_err()
        );
        assert!(
            authorize_clock(
                &mut app,
                &Identity {
                    loopback: false,
                    ..host.clone()
                },
                local,
                instant
            )
            .is_err()
        );
        let remote = Identity {
            token: app.native_join_remote("", "phone".into()).unwrap(),
            loopback: false,
            client: "phone-tab".into(),
        };
        assert_eq!(
            authorize_clock(&mut app, &remote, "8.8.8.8".parse().unwrap(), instant)
                .unwrap_err()
                .code,
            "ear_monitor_unavailable"
        );
        for i in 0..10 {
            let identity = Identity {
                client: format!("tab-{i}"),
                ..remote.clone()
            };
            authorize_clock(&mut app, &identity, "192.168.1.2".parse().unwrap(), instant).unwrap();
        }
        let error = authorize_clock(
            &mut app,
            &remote,
            local,
            instant + Duration::from_millis(999),
        )
        .unwrap_err();
        assert_eq!(error.status, 429);
        assert_eq!(error.code, "ear_monitor_busy");
        authorize_clock(&mut app, &host, local, instant).unwrap();
        authorize_clock(&mut app, &remote, local, instant + Duration::from_secs(1)).unwrap();
        assert_eq!(app.native().revision, revision);
    }

    #[test]
    fn clock_rejects_public_peers_and_accepts_lan_address_families() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.1.2",
            "192.168.1.1",
            "100.64.0.1",
            "100.127.255.254",
            "169.254.1.2",
            "::1",
            "fd12::1",
            "fe80::1",
            "::ffff:192.168.1.2",
        ] {
            assert!(lan_address(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "172.32.1.1",
            "100.63.255.255",
            "100.128.0.1",
            "0.0.0.0",
            "::",
            "2001:4860:4860::8888",
            "::ffff:8.8.8.8",
        ] {
            assert!(!lan_address(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn heartbeat_uses_the_same_monotonic_clock_without_state_changes() {
        let before = host_mono_ms();
        let frame = heartbeat(42);
        let after = host_mono_ms();
        assert!(frame.starts_with("event: heartbeat\ndata: "));
        let data: Value = serde_json::from_str(
            frame
                .lines()
                .nth(1)
                .unwrap()
                .strip_prefix("data: ")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(data["state_revision"], 42);
        let stamp = data["host_mono_ms"].as_f64().unwrap();
        assert!(stamp.is_finite() && stamp >= before && stamp <= after);
    }

    #[test]
    fn clock_route_bypasses_saturated_api_slots_but_keeps_authorization() {
        let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let (fixture, _) = crate::app_state::native_session::ear_monitor_tests::setup();
        with_app(|app| {
            *app = fixture;
            Ok(())
        })
        .unwrap();
        let context = Arc::new(HostContext {
            directory: PathBuf::new(),
            cache_root: PathBuf::new(),
            assets: Arc::new(|_| None),
            sample_root: None,
            stop: Arc::new(AtomicBool::new(false)),
            api_slots: Arc::new(Semaphore::new(0)),
            export_slots: Arc::new(Semaphore::new(1)),
            export_renderer: Default::default(),
            port: 9123,
            desktop: true,
            bind_address: std::net::Ipv4Addr::LOCALHOST,
            allowed_hosts: Default::default(),
            bbdown: None,
            aria2: Default::default(),
            aria2_prepare: Default::default(),
            shutdown_token: None,
            desktop_installation: None,
            workers: Default::default(),
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let make_request = |token: &str| {
                Request::builder()
                    .uri("/api/ear-monitor/clock")
                    .header("host", "127.0.0.1:9123")
                    .header("cookie", format!("bilikara_native={token}"))
                    .body(Body::empty())
                    .unwrap()
            };
            let before = host_mono_ms();
            let response = handle_inner(
                context.clone(),
                "127.0.0.1:23456".parse().unwrap(),
                make_request("host"),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), 200);
            let value: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap())
                    .unwrap();
            assert_eq!(value["ok"], true);
            assert!(value["data"]["host_mono_ms"].as_f64().unwrap() >= before);
            let result = handle_inner(
                context,
                "127.0.0.1:23456".parse().unwrap(),
                make_request("forged"),
            )
            .await;
            assert_eq!(result.unwrap_err().status, 403);
        });
        with_app(|app| {
            *app = AppState::default();
            Ok(())
        })
        .unwrap();
    }
}

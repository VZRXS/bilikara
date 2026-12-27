// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Compatibility launch inputs. Persisted preferences take precedence over
//! defaults; update routes read only explicitly configured HTTP(S) endpoints.
use super::*;

pub(super) fn extra_sources(preview: bool) -> Vec<String> {
    urls(
        &std::env::var(if preview {
            "BILIKARA_APP_RELEASES_API_FALLBACKS"
        } else {
            "BILIKARA_APP_RELEASE_API_FALLBACKS"
        })
        .unwrap_or_default(),
    )
}

fn urls(raw: &str) -> Vec<String> {
    let mut result = Vec::new();
    for value in raw.split([',', ';', '\n']).map(str::trim) {
        if reqwest::Url::parse(value)
            .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
            && !result.iter().any(|url| url == value)
        {
            result.push(value.to_owned());
        }
    }
    result
}

pub(super) fn download_proxy() -> Option<bilikara_rust::UpdateDownloadProxy> {
    let template = std::env::var("BILIKARA_UPDATE_DOWNLOAD_PROXY").unwrap_or_default();
    let template = template.trim();
    if template.is_empty() {
        return None;
    }
    Some(bilikara_rust::UpdateDownloadProxy {
        template: template.into(),
        proxy_first: truthy(
            &std::env::var("BILIKARA_UPDATE_DOWNLOAD_PROXY_FIRST").unwrap_or_default(),
        ),
    })
}

fn truthy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

pub(super) fn initial_cache_items() -> usize {
    cache_items(std::env::var("BILIKARA_MAX_CACHE_ITEMS").ok().as_deref())
}

fn cache_items(raw: Option<&str>) -> usize {
    raw.map(|raw| raw.trim().parse::<i64>().unwrap_or(1).clamp(1, 5) as usize)
        .unwrap_or(3)
}

static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();

pub(super) fn configure_port(explicit: Option<String>) -> Result<(), String> {
    let port = launch_port(explicit.as_deref())?;
    PORT.set(port)
        .map_err(|_| "Desktop port already configured".to_owned())
}

fn launch_port(cli: Option<&str>) -> Result<u16, String> {
    configured_port(
        cli,
        std::env::var("BILIKARA_PORT").ok().as_deref(),
        std::env::var_os("BILIKARA_DESKTOP_PID").is_some(),
    )
}

fn configured_port(
    cli: Option<&str>,
    env: Option<&str>,
    shell_managed: bool,
) -> Result<u16, String> {
    // The shell inherits the user's environment. Only its CLI arguments are intentional overrides.
    for value in [cli, env.filter(|_| !shell_managed)]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let port: u16 = value
            .parse()
            .map_err(|_| "BILIKARA_PORT / --port must be 0–65535")?;
        if port != 0 {
            return Ok(port);
        }
    }
    Ok(0)
}

pub(super) fn listeners(
    desktop: bool,
    saved: Option<u16>,
) -> Result<(Vec<TcpListener>, std::net::Ipv4Addr, Port), ApiError> {
    let raw = if desktop {
        std::env::var("BILIKARA_HOST").unwrap_or_default()
    } else {
        String::new()
    };
    let bind = match raw.trim() {
        "" => std::net::Ipv4Addr::UNSPECIFIED,
        "localhost" => std::net::Ipv4Addr::LOCALHOST,
        value => {
            use std::net::ToSocketAddrs;
            (value, 0)
                .to_socket_addrs()
                .ok()
                .and_then(|addresses| {
                    addresses
                        .filter_map(|address| match address.ip() {
                            std::net::IpAddr::V4(ip) => Some(ip),
                            _ => None,
                        })
                        .next()
                })
                .ok_or_else(|| ApiError::invalid("BILIKARA_HOST 必须指向本机 IPv4 地址"))?
        }
    };
    let explicit = match PORT.get() {
        Some(port) => *port,
        None => launch_port(None).map_err(ApiError::invalid)?,
    };
    let (listeners, port) = select_port(bind, explicit, saved)?;
    Ok((listeners, bind, port))
}

use super::host_network_store::{Port, PortStatus};

fn select_port(
    bind: std::net::Ipv4Addr,
    explicit: u16,
    saved: Option<u16>,
) -> Result<(Vec<TcpListener>, Port), ApiError> {
    if explicit != 0 {
        return Ok((
            bind_listeners(bind, explicit)?,
            Port::new(explicit, PortStatus::Explicit, None),
        ));
    }
    let candidates = std::iter::from_fn(|| getrandom::u32().ok())
        .take(8)
        .map(|random| 20_000 + (random % 10_000) as u16);
    automatic_port(bind, saved, candidates)
}

fn automatic_port(
    bind: std::net::Ipv4Addr,
    saved: Option<u16>,
    mut candidates: impl Iterator<Item = u16>,
) -> Result<(Vec<TcpListener>, Port), ApiError> {
    let saved = saved.filter(|p| *p != 0);
    if let Some(port) = saved
        && let Ok(listeners) = bind_listeners(bind, port)
    {
        return Ok((listeners, Port::new(port, PortStatus::Persisted, None)));
    }
    let chosen = candidates.find_map(|port| bind_listeners(bind, port).ok());
    let listeners = match chosen {
        Some(listeners) => listeners,
        None => bind_listeners(bind, 0)?,
    };
    let port = listeners[0]
        .local_addr()
        .map_err(|e| ApiError::io("listen", "无法确定 Host 端口", e))?
        .port();
    let status = if saved.is_some() {
        PortStatus::Fallback
    } else {
        PortStatus::New
    };
    Ok((listeners, Port::new(port, status, saved)))
}

fn bind_listeners(bind: std::net::Ipv4Addr, port: u16) -> Result<Vec<TcpListener>, ApiError> {
    let error = |e| ApiError::io("listen", "无法开启 BILIKARA_HOST 指定的本地服务", e);
    let listener = listener::bind((bind, port).into()).map_err(error)?;
    let port = listener.local_addr().map_err(error)?.port();
    let mut listeners = vec![listener];
    // The shell always bootstraps through 127.0.0.1. A LAN-only listener must
    // retain a separate loopback listener on the same port for trusted Host I/O.
    if !bind.is_unspecified() && bind != std::net::Ipv4Addr::LOCALHOST {
        listeners
            .push(listener::bind((std::net::Ipv4Addr::LOCALHOST, port).into()).map_err(error)?);
    }
    Ok(listeners)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn wildcard_rejects_an_occupied_loopback_port() {
        use std::net::Ipv4Addr;
        let held = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let busy = held.local_addr().unwrap().port();
        let any = Ipv4Addr::UNSPECIFIED;

        assert_eq!(select_port(any, busy, None).unwrap_err().code, "listen");
        let (listeners, fallback) = select_port(any, 0, Some(busy)).unwrap();
        assert_eq!(fallback.status, PortStatus::Fallback);
        assert_eq!(fallback.previous, Some(busy));
        assert_ne!(fallback.value, busy);
        assert_eq!(listeners[0].local_addr().unwrap().port(), fallback.value);

        let (listeners, new) = automatic_port(any, None, std::iter::once(busy)).unwrap();
        assert_eq!(new.status, PortStatus::New);
        assert_ne!(new.value, busy);
        assert_eq!(listeners[0].local_addr().unwrap().port(), new.value);
    }

    #[test]
    fn listener_preferences_survive_restart_contention_and_an_explicit_override() {
        use super::super::host_network_store::HostNetworkFile;
        use std::{fs, net::Ipv4Addr};
        let directory = std::env::temp_dir().join(format!("host-network-{}", token().unwrap()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("host-network.json");
        let bind = Ipv4Addr::LOCALHOST;
        for broken in ["{broken", r#"{"port":0}"#, r#"{"port":70000}"#] {
            fs::write(&path, broken).unwrap();
            assert!(HostNetworkFile::load(&directory).port.is_none());
        }
        let mut preferences = HostNetworkFile::load(&directory);
        let (initial, new) = select_port(bind, 0, preferences.port).unwrap();
        assert_eq!(new.status, PortStatus::New);
        assert!((20_000..=29_999).contains(&new.value));
        assert!(new.previous.is_none());
        assert!(preferences.remember(new));
        preferences.save(&directory).unwrap();
        drop(initial);

        let mut reopened = HostNetworkFile::load(&directory);
        let (held, persisted) = select_port(bind, 0, reopened.port).unwrap();
        assert_eq!(persisted.status, PortStatus::Persisted);
        assert_eq!(persisted.value, new.value);
        assert!(persisted.previous.is_none());
        assert!(!reopened.remember(persisted));
        assert!(select_port(bind, persisted.value, None).is_err());

        let (replacement, fallback) = select_port(bind, 0, reopened.port).unwrap();
        assert_eq!(fallback.status, PortStatus::Fallback);
        assert_ne!(fallback.value, new.value);
        assert_eq!(fallback.previous, Some(new.value));
        assert!(reopened.remember(fallback));
        reopened.save(&directory).unwrap();
        assert_eq!(HostNetworkFile::load(&directory).port, Some(fallback.value));
        drop(held);
        let (_override, explicit) = select_port(bind, new.value, reopened.port).unwrap();
        assert_eq!(explicit.status, PortStatus::Explicit);
        assert!(explicit.previous.is_none());
        assert!(!reopened.remember(explicit));
        assert_eq!(reopened.port, Some(fallback.value));
        drop(replacement);

        fs::write(
            &path,
            r#"{"port":24680,"auto_switch_same_ssid":true,"future":1}"#,
        )
        .unwrap();
        let future = HostNetworkFile::load(&directory);
        assert_eq!(future.port, Some(24680));
        assert!(future.auto_switch_same_ssid);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn nonzero_cli_then_environment_then_automatic() {
        assert_eq!(
            configured_port(Some("23456"), Some("23457"), false).unwrap(),
            23456
        );
        assert_eq!(
            configured_port(Some("0"), Some("23457"), false).unwrap(),
            23457
        );
        assert_eq!(configured_port(None, Some("0"), false).unwrap(), 0);
        assert_eq!(configured_port(None, None, false).unwrap(), 0);
        assert!(configured_port(Some("65536"), None, false).is_err());
    }

    #[test]
    fn only_automatic_launches_fall_back_when_the_saved_port_is_busy() {
        use std::net::Ipv4Addr;
        let bind = Ipv4Addr::LOCALHOST;
        let held = TcpListener::bind((bind, 0)).unwrap();
        let occupied = held.local_addr().unwrap().port();
        let text = occupied.to_string();
        for (managed, cli, env) in [
            (true, None, Some(text.as_str())),
            (true, Some("0"), Some("invalid-inherited-port")),
            (false, None, None),
        ] {
            let requested = configured_port(cli, env, managed).unwrap();
            let (listeners, port) = select_port(bind, requested, Some(occupied)).unwrap();
            assert_eq!(port.status, PortStatus::Fallback);
            assert_eq!(port.previous, Some(occupied));
            assert_ne!(port.value, occupied);
            assert_eq!(listeners[0].local_addr().unwrap().port(), port.value);
        }
        for (managed, cli, env) in [
            (false, None, Some(text.as_str())),
            (
                false,
                Some(text.as_str()),
                Some("invalid-lower-priority-port"),
            ),
            (true, Some(text.as_str()), Some("invalid-inherited-port")),
        ] {
            let requested = configured_port(cli, env, managed).unwrap();
            assert_eq!(requested, occupied);
            assert_eq!(
                select_port(bind, requested, None).unwrap_err().code,
                "listen"
            );
        }
    }
    #[test]
    fn legacy_defaults_and_separators() {
        assert_eq!(
            urls("https://a.test/x; https://b.test\nhttps://a.test/x, file:///bad"),
            vec!["https://a.test/x", "https://b.test"]
        );
        for value in ["1", "TRUE", " yes ", "on"] {
            assert!(truthy(value));
        }
        assert!(!truthy("false"));
        assert_eq!(cache_items(None), 3);
        for (value, expected) in [("-1", 1), ("0", 1), ("4", 4), ("99", 5), ("invalid", 1)] {
            assert_eq!(cache_items(Some(value)), expected);
        }
    }
    #[test]
    fn explicit_interface_keeps_loopback_companion_on_same_port() {
        // Linux routes all of 127/8 to lo; macOS does not implicitly configure
        // 127.0.0.2. Exercise a real assigned interface on each native runner.
        let address = crate::networking::local_transport_addresses()
            .into_iter()
            .find_map(|address| match address {
                std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
                _ => None,
            })
            .expect("this native listener test requires an assigned non-loopback IPv4 interface");
        // As a start does: a port that is free here can be taken on loopback.
        let (listeners, _) = select_port(address, 0, None).unwrap();
        assert_eq!(listeners.len(), 2);
        assert_eq!(listeners[0].local_addr().unwrap().ip(), address);
        assert_eq!(
            listeners[0].local_addr().unwrap().port(),
            listeners[1].local_addr().unwrap().port()
        );
        assert_eq!(
            listeners[1].local_addr().unwrap().ip(),
            std::net::Ipv4Addr::LOCALHOST
        );
        for listener in listeners {
            std::net::TcpStream::connect_timeout(
                &listener.local_addr().unwrap(),
                Duration::from_secs(2),
            )
            .expect("both the assigned interface and loopback must accept connections");
        }
    }
}

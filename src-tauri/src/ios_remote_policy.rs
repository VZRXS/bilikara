// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Pure admission for an isolated, unprivileged iOS Remote WebView.
//! It never changes the Host WebView's navigation or IPC allowlist.
use std::net::Ipv4Addr;
use url::Url;

const PUBLIC_ORIGIN: &str = "https://rtc.kevinx96.icu";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteTarget {
    entry: String,
    origin: url::Origin,
    invitation: Option<String>,
    expires: Option<u64>,
}

impl RemoteTarget {
    /// Only a literal LAN IPv4 invitation or the existing fixed public-room
    /// invitation is accepted. The caller supplies actual interface addresses;
    /// JavaScript-provided "local addresses" are never trusted by this policy.
    pub fn parse(raw: &str, local_addresses: &[String], now_ms: u64) -> Option<Self> {
        if raw.is_empty()
            || raw.len() > 512
            || !raw.is_ascii()
            || raw.bytes().any(|byte| byte.is_ascii_whitespace())
        {
            return None;
        }
        let url = Url::parse(raw).ok()?;
        if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
            return None;
        }
        if let Some(fragment) = raw
            .strip_prefix(&format!("{PUBLIC_ORIGIN}/remote#"))
            .or_else(|| raw.strip_prefix(&format!("{PUBLIC_ORIGIN}/remote.html#")))
        {
            let mut fields = fragment.split('&');
            let room = fields.next()?.strip_prefix("room=")?;
            let join = fields.next()?.strip_prefix("join=")?;
            let expiry = fields.next()?.strip_prefix("expires=")?;
            let token = |value: &str, size| {
                value.len() == size
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            };
            let expires = expiry.parse::<u64>().ok()?;
            if fields.next().is_some()
                || !token(room, 27)
                || !token(join, 43)
                || expiry.starts_with('0')
                || expiry.len() > 16
                || expires <= now_ms
                || expires > 9_007_199_254_740_991
                || expiry != expires.to_string()
            {
                return None;
            }
            return Some(Self {
                entry: format!("{PUBLIC_ORIGIN}/remote#{fragment}"),
                origin: url.origin(),
                invitation: Some(fragment.to_owned()),
                expires: Some(expires),
            });
        }
        // Compare the spelling as well as parsed values. Url normalizes numeric
        // host aliases, default ports and path escapes; QR admission must not.
        let address = url.host_str()?.parse::<Ipv4Addr>().ok()?;
        let port = url.port_or_known_default()?;
        let [a, b, _, _] = address.octets();
        let local = a == 10
            || a == 172 && (16..=31).contains(&b)
            || a == 192 && b == 168
            || a == 169 && b == 254
            || a == 100 && (64..=127).contains(&b);
        if url.scheme() != "http"
            || !local
            || port == 0
            || url.fragment().is_some()
            || local_addresses
                .iter()
                .any(|value| value == &address.to_string())
            || !["/remote", "/remote/", "/remote.html"].contains(&url.path())
            || raw != format!("http://{address}:{port}{}", url.path())
        {
            return None;
        }
        Some(Self {
            entry: format!("http://{address}:{port}/remote"),
            origin: url.origin(),
            invitation: None,
            expires: None,
        })
    }

    pub fn entry(&self) -> &str {
        &self.entry
    }
    pub fn live(&self, now_ms: u64) -> bool {
        self.expires.is_none_or(|expires| expires > now_ms)
    }
    pub fn is_public(&self) -> bool {
        self.invitation.is_some()
    }

    /// Main document only. No popups, subframes, Host root, bootstrap route,
    /// custom schemes, credentials, query forwarding or cross-origin redirect.
    /// Public Remote may remove its own invitation hash after joining.
    pub fn allows_document(&self, raw: &str, main_frame: bool) -> bool {
        if !main_frame || raw.len() > 512 {
            return false;
        }
        let Ok(url) = Url::parse(raw) else {
            return false;
        };
        if url.origin() != self.origin
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || !["/remote", "/remote/", "/remote.html"].contains(&url.path())
        {
            return false;
        }
        if let Some(invitation) = &self.invitation {
            if url.path() == "/remote/" {
                return false;
            }
            url.fragment().is_none_or(|fragment| fragment == invitation)
        } else {
            url.fragment().is_none()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn room(expires: u64) -> String {
        format!(
            "{PUBLIC_ORIGIN}/remote#room={}&join={}&expires={expires}",
            "r".repeat(27),
            "j".repeat(43)
        )
    }

    #[test]
    fn admits_only_canonical_other_device_lan_and_live_fixed_public_room() {
        for address in [
            "10.0.0.2",
            "172.16.1.2",
            "172.31.1.2",
            "192.168.1.2",
            "169.254.1.2",
            "100.64.1.2",
            "100.127.1.2",
        ] {
            for suffix in ["", "/", ".html"] {
                let target = RemoteTarget::parse(
                    &format!("http://{address}:8080/remote{suffix}"),
                    &["192.168.1.3".into()],
                    100,
                )
                .unwrap();
                assert_eq!(target.entry(), format!("http://{address}:8080/remote"));
                assert!(!target.is_public());
            }
        }
        assert!(RemoteTarget::parse("http://10.0.0.2:80/remote", &[], 100).is_some());
        let public = RemoteTarget::parse(&room(12345), &[], 100).unwrap();
        assert!(public.is_public());
        assert!(public.live(12344));
        assert!(!public.live(12345));
    }

    #[test]
    fn rejects_own_addresses_aliases_credentials_and_unbounded_or_expired_targets() {
        for raw in [
            "http://127.0.0.1:9000/remote",
            "http://192.168.1.2:9000/remote",
            "http://8.8.8.8:80/remote",
            "http://172.32.1.2:80/remote",
            "http://100.128.1.2:80/remote",
            "http://host.local:80/remote",
            "http://localhost:9000/remote",
            "http://[::1]:80/remote",
            "http://192.168.01.1:80/remote",
            "http://0xc0a80101:80/remote",
            "http://10.0.0.2/remote",
            "http://10.0.0.2:080/remote",
            "http://10.0.0.2:0/remote",
            "http://10.0.0.2:65536/remote",
            "http://10.0.0.2:80/remote?next=/",
            "http://10.0.0.2:80/remote#x",
            "http://u@10.0.0.2:80/remote",
            "https://10.0.0.2:80/remote",
            "http://10.0.0.2:80/%72emote",
            "http://10.0.0.2:80/x/../remote",
            "http://10.0.0.2:80/remote\n",
        ] {
            assert!(
                RemoteTarget::parse(raw, &["192.168.1.2".into()], 100).is_none(),
                "{raw}"
            );
        }
        for raw in [
            room(100),
            room(9_007_199_254_740_992),
            room(200).replace("expires=200", "expires=0200"),
            room(200).replace("https://", "http://"),
            room(200).replace("icu/", "icu:443/"),
            format!("{}&other=x", room(200)),
        ] {
            assert!(RemoteTarget::parse(&raw, &[], 100).is_none(), "{raw}");
        }
    }

    #[test]
    fn navigation_cannot_reach_host_privileges_or_new_frames() {
        let lan = RemoteTarget::parse("http://10.0.0.2:80/remote", &[], 0).unwrap();
        for path in ["/remote", "/remote/", "/remote.html"] {
            assert!(lan.allows_document(&format!("http://10.0.0.2{path}"), true));
            assert!(lan.allows_document(&format!("http://10.0.0.2:80{path}"), true));
        }
        for raw in [
            "http://10.0.0.2/",
            "http://10.0.0.2/index.html",
            "http://10.0.0.2/api/state",
            "http://10.0.0.2/bootstrap/secret",
            "http://10.0.0.3/remote",
            "http://10.0.0.2:81/remote",
            "http://10.0.0.2/remote?x=1",
            "http://10.0.0.2/remote#room=x",
            "https://10.0.0.2/remote",
            "http://user@10.0.0.2/remote",
            "file:///remote",
            "about:blank",
            "tauri://localhost/remote.html",
            "javascript:alert(1)",
        ] {
            assert!(!lan.allows_document(raw, true), "{raw}");
        }
        assert!(!lan.allows_document(lan.entry(), false));
        let public = RemoteTarget::parse(&room(200), &[], 0).unwrap();
        assert!(public.allows_document(public.entry(), true));
        assert!(public.allows_document(&room(200).replace("/remote#", "/remote.html#"), true));
        assert!(public.allows_document(&format!("{PUBLIC_ORIGIN}/remote.html"), true));
        assert!(!public.allows_document(&room(201), true));
        assert!(!public.allows_document(&format!("{PUBLIC_ORIGIN}/remote/"), true));
        assert!(!public.allows_document(&format!("{PUBLIC_ORIGIN}/"), true));
    }
}

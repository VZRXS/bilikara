//! Pure validation for the iOS main-frame system bridge. No business state.
use serde::Deserialize;
use url::Url;

#[derive(Clone)]
pub(crate) struct HostFramePolicy {
    origin: url::Origin,
    port: u16,
}

impl HostFramePolicy {
    pub fn new(bootstrap: &str) -> Result<Self, &'static str> {
        let url = Url::parse(bootstrap).map_err(|_| "ios_bridge_origin")?;
        if url.scheme() != "http"
            || url.host_str() != Some("127.0.0.1")
            || !url.port().is_some_and(|port| port > 0)
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("ios_bridge_origin");
        }
        Ok(Self {
            origin: url.origin(),
            port: url.port().unwrap(),
        })
    }
    pub fn origin(&self) -> String {
        self.origin.ascii_serialization()
    }
    pub fn allows_origin(&self, scheme: &str, host: &str, port: i64) -> bool {
        scheme == "http" && host == "127.0.0.1" && port == i64::from(self.port)
    }
    pub fn allows(
        &self,
        main_frame: bool,
        same_webview: bool,
        source: &str,
        current: &str,
    ) -> bool {
        let allowed = |value| {
            Url::parse(value).is_ok_and(|url| {
                url.origin() == self.origin
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && matches!(url.path(), "/" | "/index.html")
            })
        };
        main_frame && same_webview && allowed(source) && allowed(current)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub schema_version: u32,
    pub document_id: String,
    pub id: u32,
    pub action: String,
    pub url: Option<String>,
    pub active: Option<bool>,
    pub dock: Option<Dock>,
    pub export: Option<ExportOptions>,
    pub diagnostic_token: Option<String>,
    pub diagnostic_format: Option<DiagnosticFormat>,
    pub anchor: Option<ShareAnchor>,
    pub json_request: Option<serde_json::Value>,
    pub native_media: Option<serde_json::Value>,
    pub remote: Option<RemoteOptions>,
}

impl Request {
    pub fn parse(body: &str) -> Result<Self, &'static str> {
        if body.len() > 600 * 1024 {
            return Err("ios_platform_request");
        }
        let request: Self = serde_json::from_str(body).map_err(|_| "ios_platform_request")?;
        if request.schema_version != 1
            || (request.id == 0 && !matches!(request.action.as_str(), "document" | "retire"))
            || request.document_id.len() != 32
            || !request.document_id.bytes().all(|b| b.is_ascii_hexdigit())
            || !matches!(
                request.action.as_str(),
                "open-bilibili-login"
                    | "open-bilibili-video"
                    | "open-qr-web-link"
                    | "open-release-page"
                    | "open-remote-mode"
                    | "cancel-remote-mode"
                    | "wait-remote-mode-close"
                    | "cancel"
                    | "set-player-fullscreen"
                    | "dim-screen"
                    | "background-playback"
                    | "document"
                    | "retire"
                    | "sync-dock"
                    | "save-history"
                    | "save-cast-report"
                    | "save-diagnostics"
                    | "share-cast-report"
                    | "share-diagnostics"
                    | "request-json"
                    | "native-media"
            )
        {
            return Err("ios_platform_request");
        }
        let fields_valid = match request.action.as_str() {
            "open-remote-mode" => {
                request.active.is_none()
                    && request.remote.as_ref().is_some_and(RemoteOptions::valid)
                    && request
                        .url
                        .as_deref()
                        .is_some_and(|value| value.len() <= 512)
            }
            "native-media" => {
                request.url.is_none()
                    && request.active.is_none()
                    && request.native_media.as_ref().is_some_and(|value| {
                        value.as_object().is_some_and(|fields| {
                            fields.len() <= 2
                                && fields
                                    .keys()
                                    .all(|key| matches!(key.as_str(), "method" | "body"))
                        }) && value["method"].as_str().is_some_and(|method| {
                            matches!(
                                method,
                                "status"
                                    | "preference"
                                    | "surface"
                                    | "command"
                                    | "poll"
                                    | "snapshot"
                            )
                        })
                    })
            }
            "request-json" => {
                request.url.is_none()
                    && request.active.is_none()
                    && request
                        .json_request
                        .as_ref()
                        .is_some_and(serde_json::Value::is_object)
            }
            "save-history" => {
                request.url.is_none()
                    && request.active.is_none()
                    && request.export.as_ref().is_some_and(ExportOptions::valid)
            }
            "save-diagnostics" | "share-diagnostics" => {
                request.url.is_none()
                    && request.active.is_none()
                    && request.diagnostic_token.as_ref().is_some_and(|token| {
                        token.len() == 43
                            && token.bytes().all(|byte| {
                                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
                            })
                    })
            }
            "sync-dock" => {
                request.active.is_none()
                    && request.url.is_none()
                    && request.dock.as_ref().is_some_and(Dock::valid)
            }
            "open-bilibili-login" => request.active.is_none(),
            "open-bilibili-video" => {
                request.active.is_none()
                    && request
                        .url
                        .as_deref()
                        .is_some_and(|value| video_url(value).is_ok())
            }
            "open-qr-web-link" => {
                request.active.is_none()
                    && request
                        .url
                        .as_deref()
                        .is_some_and(|value| qr_web_url(value).is_some())
            }
            "open-release-page" => {
                request.active.is_none()
                    && request
                        .url
                        .as_deref()
                        .is_some_and(|value| release_page_url(value).is_some())
            }
            "set-player-fullscreen" | "dim-screen" | "background-playback" => {
                request.active.is_some() && request.url.is_none()
            }
            _ => request.active.is_none() && request.url.is_none(),
        };
        if !fields_valid
            || (request.action != "sync-dock" && request.dock.is_some())
            || (request.action != "save-history" && request.export.is_some())
            || (!matches!(
                request.action.as_str(),
                "save-diagnostics" | "share-diagnostics"
            ) && (request.diagnostic_token.is_some() || request.diagnostic_format.is_some()))
            || (request.anchor.is_some()
                && (!matches!(
                    request.action.as_str(),
                    "share-diagnostics" | "share-cast-report"
                ) || !request.anchor.as_ref().is_some_and(ShareAnchor::valid)))
            || (request.action != "request-json" && request.json_request.is_some())
            || (request.action != "native-media" && request.native_media.is_some())
            || (request.action != "open-remote-mode" && request.remote.is_some())
            || (request.action != "request-json" && body.len() > 8192)
        {
            return Err("ios_platform_request");
        }
        Ok(request)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RemoteTheme {
    #[default]
    Light,
    Dark,
    Blue,
}

/// Receipt for the existing Host-only suspension. It never reaches the peer.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RemoteOptions {
    pub lease_id: String,
    pub client_id: String,
    pub language: String,
    #[serde(default)]
    pub theme: RemoteTheme,
}
impl RemoteOptions {
    fn valid(&self) -> bool {
        self.lease_id.len() == 43
            && self
                .lease_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            && !self.client_id.is_empty()
            && self.client_id.len() <= 128
            && self
                .client_id
                .bytes()
                .all(|byte| byte.is_ascii() && !byte.is_ascii_control())
            && ["zh", "zh-CN", "en", "ja"].contains(&self.language.as_str())
    }
}

/// The existing prepared diagnostic service owns both representations.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DiagnosticFormat {
    #[default]
    Zip,
    Txt,
}
impl DiagnosticFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Txt => "txt",
        }
    }
}

/// Normalized visible-viewport geometry only. UIKit maps this to its owned
/// WebView bounds; the page cannot select another view or native controller.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShareAnchor {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl ShareAnchor {
    fn valid(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|n| n.is_finite())
            && self.x >= 0.0
            && self.y >= 0.0
            && self.width > 0.0
            && self.height > 0.0
            && self.x + self.width <= 1.000_001
            && self.y + self.height <= 1.000_001
    }
}

/// A release check may open this project's GitHub page, never an arbitrary
/// external URL, a package download, a query redirect or an installation URL.
pub(crate) fn release_page_url(value: &str) -> Option<Url> {
    if value.len() > 160 || value.trim() != value {
        return None;
    }
    let url = Url::parse(value).ok()?;
    if url.as_str() != value
        || url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let path = url.path();
    let allowed = path == "/VZRXS/bilikara/releases"
        || path
            .strip_prefix("/VZRXS/bilikara/releases/tag/")
            .is_some_and(|tag| {
                tag.starts_with('v')
                    && tag.len() <= 80
                    && tag
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
            });
    allowed.then_some(url)
}

/// Revalidate the scanned destination at the UIKit boundary.
pub(crate) fn qr_web_url(value: &str) -> Option<Url> {
    let (scheme, rest) = value.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if value.len() > 4096
        || !["http", "https"]
            .iter()
            .any(|prefix| scheme.eq_ignore_ascii_case(prefix))
        || authority.is_empty()
        || authority.contains('@')
        || value
            .bytes()
            .any(|b| b <= b' ' || matches!(b, 0x7f | b'\\' | b'<' | b'>' | b'"' | b'`'))
    {
        return None;
    }
    let is_unsafe_escape = |bytes: &[u8]| {
        bytes[0] == b'%'
            && u8::from_str_radix(std::str::from_utf8(&bytes[1..]).unwrap_or(""), 16)
                .is_ok_and(|b| b < b' ' || matches!(b, 0x7f | b'\\'))
    };
    if value.as_bytes().windows(3).any(is_unsafe_escape) {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    (!matches!(host, "wx.chunk.cn" | "conn.dolphinstar.cn") && url.port() != Some(0)).then_some(url)
}

/// Save-only options. No caller paths, arbitrary URLs or supplied record data.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ExportOptions {
    pub format: String,
    pub source: String,
    pub page_size: usize,
}
impl ExportOptions {
    fn valid(&self) -> bool {
        ["csv", "image"].contains(&self.format.as_str())
            && [50, 60, 80, 100, 150, 200, 300].contains(&self.page_size)
            && !self.source.is_empty()
            && self.source.len() <= 140
            && self
                .source
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    }
}

/// The Host's reason for a failed history export, for its own page. Only the
/// export service (`native_host/exports.rs`) uses these codes, each with one
/// fixed sentence. Every other error, such as a file error that may name a
/// path, stays in the log.
pub(crate) fn export_failure_message(error: &str) -> Option<&str> {
    let (code, message) = error.split_once(": ")?;
    let public = matches!(
        code,
        "export_busy" | "export_failed" | "export_unavailable" | "session_not_found"
    );
    public.then_some(message)
}

/// Presentation facts only; no arbitrary native selectors or navigation URLs.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Dock {
    pub visible: bool,
    #[serde(default = "dock_interactive_default")]
    pub interactive: bool,
    #[serde(default)]
    pub modal_covered: bool,
    #[serde(default)]
    pub sequence: u32,
    #[serde(default)]
    pub back_enabled: bool,
    #[serde(default)]
    pub back_exclusions: Vec<[f64; 4]>,
    pub selected: usize,
    pub labels: Vec<String>,
    pub viewport_width: f64,
    pub viewport_height: f64,
    pub dark: bool,
    pub accent: [u8; 3],
}
fn dock_interactive_default() -> bool {
    true
}
impl Dock {
    fn valid(&self) -> bool {
        self.back_exclusions.len() <= 96
            && self.back_exclusions.iter().all(|rect| {
                rect.iter()
                    .all(|v| v.is_finite() && (0.0..=10000.0).contains(v))
            })
            && (!self.back_enabled || (self.visible && self.interactive && !self.modal_covered))
            && self.sequence < u32::MAX
            && !(self.modal_covered && self.interactive)
            && self.selected < 5
            && self.labels.len() == 5
            && self.labels.iter().all(|v| {
                !v.is_empty() && v.chars().count() <= 64 && !v.chars().any(char::is_control)
            })
            && [self.viewport_width, self.viewport_height]
                .iter()
                .all(|v| v.is_finite() && (100.0..=10000.0).contains(v))
    }
}

// Only the active document may operate UIKit. WK messages are ordered, but an
// asynchronous old completion or a BFCache page must not revive retired UI.
#[derive(Default)]
pub(crate) struct DocumentSession {
    active: Option<String>,
    retired: std::collections::VecDeque<String>,
}

impl DocumentSession {
    pub fn is_current(&self, document: &str) -> bool {
        self.active.as_deref() == Some(document)
    }
    pub fn accept(&mut self, request: &Request) -> bool {
        self.accept_message(&request.document_id, &request.action)
    }
    pub fn accept_message(&mut self, document: &str, action: &str) -> bool {
        if self.retired.iter().any(|old| old == document) {
            return false;
        }
        if action == "document" {
            if !self.is_current(document) {
                self.retire();
                self.active = Some(document.into());
            }
            return true;
        }
        if !self.is_current(document) {
            return false;
        }
        if action == "retire" {
            self.retire();
        }
        true
    }

    fn retire(&mut self) {
        if let Some(old) = self.active.take() {
            self.retired.push_back(old);
            // Requests and callbacks are independently bounded/timed out.
            if self.retired.len() > 16 {
                self.retired.pop_front();
            }
        }
    }
}

pub(crate) fn video_url(value: &str) -> Result<Url, &'static str> {
    let invalid = "ios_video_url";
    if value.len() > 128 {
        return Err(invalid);
    }
    let tail = value
        .strip_prefix("https://www.bilibili.com/video/")
        .ok_or(invalid)?;
    let (bvid, query) = tail
        .split_once('?')
        .map_or((tail, None), |(b, q)| (b, Some(q)));
    if bvid.len() != 12
        || !bvid.starts_with("BV")
        || !bvid.bytes().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(invalid);
    }
    if let Some(query) = query {
        let page = query.strip_prefix("p=").ok_or(invalid)?;
        let parsed = page.parse::<u32>().map_err(|_| invalid)?;
        if parsed == 0 || parsed > i32::MAX as u32 || parsed.to_string() != page {
            return Err(invalid);
        }
    }
    let url = Url::parse(value).map_err(|_| invalid)?;
    if url.as_str() != value {
        return Err(invalid);
    }
    Ok(url)
}

pub(crate) fn login_url(value: &str) -> Result<Url, &'static str> {
    if value.len() > 4096
        || value.trim() != value
        || value.chars().any(char::is_control)
        || value.contains('\\')
    {
        return Err("ios_login_url");
    }
    let url = Url::parse(value).map_err(|_| "ios_login_url")?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
        || url.fragment().is_some()
        || !matches!(
            url.host_str(),
            Some("account.bilibili.com" | "passport.bilibili.com")
        )
    {
        return Err("ios_login_url");
    }
    Ok(url)
}

#[cfg(test)]
mod tests {

    #[test]
    fn qr_web_handoff_rejects_credentials_controls_and_purek_hosts() {
        assert!(super::qr_web_url("https://example.org/pair?q=demo").is_some());
        for value in [
            "https://@example.org/",
            "https:///example.org/",
            "https://example.org/%0D",
            "https://example.org/%5c",
            "https://example.org/a\tb",
            "https://wx.chunk.cn../projection/login",
            "https://conn.dolphinstar.cn/",
            "intent://example.org/",
            "javascript:alert(1)",
            "https://example.org:0/",
        ] {
            assert!(super::qr_web_url(value).is_none(), "{value:?}");
        }
        assert!(super::qr_web_url(&format!("https://example.org/{}", "a".repeat(4096))).is_none());
    }

    #[test]
    fn video_only_handoff_keeps_login_authorization_separate() {
        let base = "https://www.bilibili.com/video/BV1yyjzzCEQn";
        assert!(video_url(base).is_ok());
        assert!(video_url(&format!("{base}?p=2")).is_ok());
        assert!(login_url(base).is_err());
        for value in [
            "http://www.bilibili.com/video/BV1yyjzzCEQn",
            "https://www.bilibili.com:443/video/BV1yyjzzCEQn",
            "https://www.bilibili.com:8443/video/BV1yyjzzCEQn",
            "https://evil@www.bilibili.com/video/BV1yyjzzCEQn",
            "https://www.bilibili.com.evil.test/video/BV1yyjzzCEQn",
            "https://account.bilibili.com/login",
            "javascript:alert(1)",
            "file:///video/BV1yyjzzCEQn",
            "https://www.bilibili.com/video/BV1",
            "https://www.bilibili.com/video/BV1yyjzzCEQn/",
        ] {
            assert!(video_url(value).is_err(), "{value}");
        }
        for suffix in [
            "?p=0",
            "?p=-1",
            "?p=01",
            "?p=1.5",
            "?p=2147483648",
            "?p=2&p=3",
            "?redirect=x",
            "#fragment",
            "?p=2&redirect=x",
        ] {
            assert!(video_url(&format!("{base}{suffix}")).is_err());
        }
        assert!(video_url(&format!("{base}{}", "x".repeat(200))).is_err());
        let body = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,"action":"open-bilibili-video","url":base});
        assert!(Request::parse(&body.to_string()).is_ok());
        let mut wrong = body.clone();
        wrong["active"] = serde_json::json!(true);
        assert!(Request::parse(&wrong.to_string()).is_err());
        wrong = body;
        wrong["url"] = serde_json::json!("https://account.bilibili.com/login");
        assert!(Request::parse(&wrong.to_string()).is_err());
    }
    use super::*;
    #[test]
    fn cast_report_save_accepts_only_the_fixed_action() {
        let request = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,"action":"save-cast-report"});
        assert!(Request::parse(&request.to_string()).is_ok());
        for (field, value) in [
            ("url", serde_json::json!("http://127.0.0.1/private")),
            (
                "export",
                serde_json::json!({"format":"csv","source":"history","pageSize":50}),
            ),
            ("json_request", serde_json::json!({"path":"/api/state"})),
        ] {
            let mut modified = request.clone();
            modified[field] = value;
            assert!(Request::parse(&modified.to_string()).is_err());
        }
    }

    #[test]
    fn diagnostic_save_requires_a_prepared_token_only() {
        let request = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,
            "action":"save-diagnostics","diagnostic_token":"a".repeat(43)});
        assert!(Request::parse(&request.to_string()).is_ok());
        for (field, value) in [
            ("diagnostic_token", serde_json::Value::Null),
            (
                "diagnostic_token",
                serde_json::json!(format!("{}/x", "a".repeat(41))),
            ),
            ("action", serde_json::json!("save-cast-report")),
            ("url", serde_json::json!("http://127.0.0.1/api/state")),
            ("path", serde_json::json!("/private/file")),
        ] {
            let mut modified = request.clone();
            modified[field] = value;
            assert!(Request::parse(&modified.to_string()).is_err());
        }
    }

    #[test]
    fn diagnostic_formats_and_share_anchors_are_narrow_presentation_facts() {
        let base = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,
            "action":"share-diagnostics","diagnostic_token":"a".repeat(43),"diagnostic_format":"txt",
            "anchor":{"x":0.2,"y":0.3,"width":0.1,"height":0.05}});
        assert!(Request::parse(&base.to_string()).is_ok());
        for format in ["txt", "zip"] {
            let mut saving = base.clone();
            saving["action"] = serde_json::json!("save-diagnostics");
            saving["diagnostic_format"] = serde_json::json!(format);
            saving.as_object_mut().unwrap().remove("anchor");
            let parsed = Request::parse(&saving.to_string()).unwrap();
            assert_eq!(parsed.diagnostic_format.unwrap().extension(), format);
        }
        for (field, value) in [
            ("diagnostic_format", serde_json::json!("../private")),
            ("diagnostic_format", serde_json::json!("html")),
            ("diagnostic_token", serde_json::Value::Null),
            ("action", serde_json::json!("save-diagnostics")),
            ("url", serde_json::json!("file:///private/secret")),
            (
                "anchor",
                serde_json::json!({"x":-0.1,"y":0.0,"width":0.1,"height":0.1}),
            ),
            (
                "anchor",
                serde_json::json!({"x":0.9,"y":0.0,"width":0.2,"height":0.1}),
            ),
            (
                "anchor",
                serde_json::json!({"x":0.0,"y":0.0,"width":0.0,"height":0.1}),
            ),
            (
                "anchor",
                serde_json::json!({"x":0.0,"y":0.0,"width":0.1,"height":0.1,"view":"private"}),
            ),
        ] {
            let mut invalid = base.clone();
            invalid[field] = value;
            assert!(Request::parse(&invalid.to_string()).is_err(), "{invalid}");
        }
        let mut report = base;
        report["action"] = serde_json::json!("share-cast-report");
        report.as_object_mut().unwrap().remove("diagnostic_token");
        assert!(Request::parse(&report.to_string()).is_err());
        report.as_object_mut().unwrap().remove("diagnostic_format");
        assert!(Request::parse(&report.to_string()).is_ok());
        report.as_object_mut().unwrap().remove("anchor");
        assert!(
            Request::parse(&report.to_string()).is_ok(),
            "native center fallback needs no page geometry"
        );
    }

    #[test]
    fn export_accepts_save_options_without_paths_records_or_unbounded_work() {
        let good = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,"action":"save-history",
          "export":{"format":"image","source":"played-2026.json","pageSize":50}});
        assert!(Request::parse(&good.to_string()).is_ok());
        let mut large = good.clone();
        large["export"]["pageSize"] = serde_json::json!(300);
        assert!(Request::parse(&large.to_string()).is_ok());
        for (key, value) in [
            ("format", serde_json::json!("exe")),
            ("pageSize", serde_json::json!(301)),
            ("pageSize", serde_json::json!(1)),
            ("source", serde_json::json!("../host-state.json")),
            ("path", serde_json::json!("/private/file")),
            ("rows", serde_json::json!([])),
        ] {
            let mut bad = good.clone();
            bad["export"][key] = value;
            assert!(Request::parse(&bad.to_string()).is_err());
        }
        let mut bad = good;
        bad["action"] = serde_json::json!("sync-dock");
        assert!(Request::parse(&bad.to_string()).is_err());
    }

    #[test]
    fn only_the_export_services_own_reasons_reach_the_page() {
        assert_eq!(
            export_failure_message("export_busy: 另一项导出正在进行，请稍后重试"),
            Some("另一项导出正在进行，请稍后重试")
        );
        for error in [
            "/private/var/mobile/export-1/a.csv: Permission denied (os error 13)",
            "No such file or directory (os error 2)",
            "invalid_request: ../host-state.json",
            "state_unavailable: http://127.0.0.1:1/bootstrap/secret",
            "cast_report_unavailable",
            "export_busy",
            "",
        ] {
            assert_eq!(export_failure_message(error), None, "{error}");
        }
    }

    #[test]
    fn native_dock_accepts_only_bounded_five_page_presentation() {
        let good = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,"action":"sync-dock",
            "dock":{"visible":true,"selected":0,"labels":["播放","队列","点歌","本场用户","我的"],"viewport_width":393,"viewport_height":844,"dark":false,"accent":[200,80,55]}});
        let dock = Request::parse(&good.to_string()).unwrap().dock.unwrap();
        assert!(dock.visible);
        assert!(!dock.dark);
        assert_eq!(dock.accent, [200, 80, 55]);
        for (key, value) in [
            ("selected", serde_json::json!(5)),
            ("labels", serde_json::json!(["One"])),
            ("viewport_width", serde_json::json!(0)),
            ("viewport_height", serde_json::json!(10001)),
            ("accent", serde_json::json!([256, 0, 0])),
            ("back_exclusions", serde_json::json!([[0, -1, 20, 30]])),
            (
                "back_exclusions",
                serde_json::json!(vec![[0, 1, 20, 30]; 97]),
            ),
            ("url", serde_json::json!("http://evil.invalid")),
        ] {
            let mut bad = good.clone();
            bad["dock"][key] = value;
            assert!(Request::parse(&bad.to_string()).is_err(), "{key}");
        }
        let mut bad = good.clone();
        bad["action"] = serde_json::json!("document");
        bad["id"] = serde_json::json!(0);
        assert!(Request::parse(&bad.to_string()).is_err());
        let mut bad = good;
        bad["dock"]["labels"][0] = serde_json::json!("x".repeat(65));
        assert!(Request::parse(&bad.to_string()).is_err());
    }

    #[test]
    fn only_native_created_origin_and_main_host_paths_can_call_system_actions() {
        let policy = HostFramePolicy::new("http://127.0.0.1:12345/bootstrap/private").unwrap();
        assert_eq!(policy.origin(), "http://127.0.0.1:12345");
        let host = "http://127.0.0.1:12345/";
        assert!(policy.allows(true, true, host, host));
        assert!(policy.allows(true, true, "http://127.0.0.1:12345/index.html", host));
        assert!(!policy.allows(false, true, host, host));
        assert!(!policy.allows(true, false, host, host));
        assert!(policy.allows_origin("http", "127.0.0.1", 12345));
        assert!(!policy.allows_origin("http", "127.0.0.1", 12346));
        assert!(!policy.allows_origin("https", "127.0.0.1", 12345));
        for url in [
            "https://account.bilibili.com/login",
            "http://127.0.0.1:12346/",
            "http://localhost:12345/",
            "http://127.0.0.1:12345/remote",
            "http://127.0.0.1:12345/controller.html",
            "http://127.0.0.1:12345/?redirect=1",
            "http://user@127.0.0.1:12345/",
            "http://127.0.0.1:12345/#iframe",
            "about:blank",
            "tauri://localhost/ios-startup.html",
        ] {
            assert!(!policy.allows(true, true, url, host), "{url}");
            assert!(!policy.allows(true, true, host, url), "{url}");
        }
    }
    #[test]
    fn login_opener_is_https_two_hosts_without_credentials_ports_or_schemes() {
        for url in [
            "https://account.bilibili.com/login",
            "https://passport.bilibili.com:443/h5-app/passport/login/scan?key=test",
        ] {
            assert!(login_url(url).is_ok());
        }
        for url in [
            "https://www.bilibili.com/",
            "http://account.bilibili.com/login",
            "https://account.bilibili.com.evil.test/",
            "https://account.bilibili.com@evil.test/",
            "https://user:password@account.bilibili.com/",
            "https://passport.bilibili.com:444/",
            "weixin://login",
            "javascript:alert(1)",
            "file:///private/data",
            "https://passport.bilibili.com/#credential",
            " https://account.bilibili.com/",
            "https://account.bilibili.com/\n",
            "https://account.bilibili.com\\@evil.test/",
        ] {
            assert!(login_url(url).is_err(), "{url}");
        }
    }
    #[test]
    fn native_media_transport_is_main_document_bound_and_rejects_other_actions() {
        let mut req = serde_json::json!({
            "schema_version": 1, "document_id": "b".repeat(32), "id": 3,
            "action": "native-media", "native_media": {"method": "status", "body": null}
        });
        assert!(Request::parse(&req.to_string()).is_ok());
        req["native_media"]["method"] = serde_json::json!("arbitrary-call");
        assert!(Request::parse(&req.to_string()).is_err());
        req["native_media"]["method"] = serde_json::json!("command");
        req["native_media"]["extra"] = serde_json::json!("not a method/body field");
        assert!(Request::parse(&req.to_string()).is_err());
        req["native_media"].as_object_mut().unwrap().remove("extra");
        req["action"] = serde_json::json!("cancel");
        assert!(Request::parse(&req.to_string()).is_err());
    }

    #[test]
    fn json_transport_is_typed_and_cannot_add_ui_or_export_fields() {
        let base = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":7,
            "action":"request-json","json_request":{"method":"POST","path":"/api/player/control","client_id":"fixture","body":{"action":"pause"}}});
        assert!(Request::parse(&base.to_string()).is_ok());
        for (key, value) in [
            ("url", serde_json::json!("http://example.invalid/")),
            ("active", serde_json::json!(true)),
            ("dock", serde_json::json!({})),
            (
                "export",
                serde_json::json!({"format":"csv","source":"history","pageSize":50}),
            ),
            ("json_request", serde_json::json!([])),
        ] {
            let mut bad = base.clone();
            bad[key] = value;
            assert!(Request::parse(&bad.to_string()).is_err());
        }
        let mut bad = base.clone();
        bad["action"] = serde_json::json!("cancel");
        assert!(Request::parse(&bad.to_string()).is_err());
        let mut large = base;
        large["json_request"]["body"]["data"] = serde_json::json!("x".repeat(600 * 1024));
        assert!(Request::parse(&large.to_string()).is_err());
    }

    #[test]
    fn wire_requests_are_bounded_typed_and_reject_unknown_actions_and_fields() {
        let request = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,
            "action":"open-bilibili-login","url":"https://account.bilibili.com/login"});
        assert!(Request::parse(&request.to_string()).is_ok());
        for (key, value) in [
            ("schema_version", serde_json::json!(2)),
            ("document_id", serde_json::json!("old")),
            ("id", serde_json::json!(0)),
            ("id", serde_json::json!(4294967296_u64)),
            ("action", serde_json::json!("open-any-url")),
            ("private_field", serde_json::json!("secret")),
        ] {
            let mut bad = request.clone();
            bad[key] = value;
            assert!(Request::parse(&bad.to_string()).is_err());
        }
        assert!(Request::parse(&"x".repeat(8193)).is_err());
    }

    #[test]
    fn release_opener_only_accepts_this_projects_https_release_pages() {
        let base = "https://github.com/VZRXS/bilikara/releases";
        for url in [
            base.to_owned(),
            format!("{base}/tag/v0.9.1"),
            format!("{base}/tag/v0.9.1-preview.2"),
        ] {
            assert!(super::release_page_url(&url).is_some());
            let request = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,
                "action":"open-release-page","url":url});
            assert!(Request::parse(&request.to_string()).is_ok());
        }
        for url in [
            "http://github.com/VZRXS/bilikara/releases",
            "https://github.com.evil.org/VZRXS/bilikara/releases",
            "https://github.com/other/project/releases",
            "https://github.com/VZRXS/bilikara/releases/download/v1/app.ipa",
            "https://github.com/VZRXS/bilikara/releases?redirect=https://evil.org",
            "https://user@github.com/VZRXS/bilikara/releases",
            "https://github.com:444/VZRXS/bilikara/releases",
            "https://github.com:443/VZRXS/bilikara/releases",
            "https://github.com/VZRXS/bilikara/releases/tag/v1%2fother",
        ] {
            assert!(super::release_page_url(url).is_none(), "{url}");
            let request = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,
                "action":"open-release-page","url":url});
            assert!(Request::parse(&request.to_string()).is_err(), "{url}");
        }
    }

    #[test]
    fn remote_opener_has_only_a_bounded_receipt_and_cannot_mix_privileged_requests() {
        let base = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,
            "action":"open-remote-mode","url":"http://192.168.1.2:8000/remote",
            "remote":{"lease_id":"l".repeat(43),"client_id":"host-client","language":"en"}});
        assert!(Request::parse(&base.to_string()).is_ok());
        assert_eq!(
            Request::parse(&base.to_string())
                .unwrap()
                .remote
                .unwrap()
                .theme,
            RemoteTheme::Light
        );
        for (name, theme) in [
            ("light", RemoteTheme::Light),
            ("dark", RemoteTheme::Dark),
            ("blue", RemoteTheme::Blue),
        ] {
            let mut themed = base.clone();
            themed["remote"]["theme"] = name.into();
            assert_eq!(
                Request::parse(&themed.to_string())
                    .unwrap()
                    .remote
                    .unwrap()
                    .theme,
                theme
            );
        }
        let cancel = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,"action":"cancel-remote-mode"});
        assert!(Request::parse(&cancel.to_string()).is_ok());
        let mut session = DocumentSession::default();
        let cancel_request = Request::parse(&cancel.to_string()).unwrap();
        assert!(!session.accept(&cancel_request));
        assert!(session.accept_message(&"a".repeat(32), "document"));
        assert!(session.accept(&Request::parse(&base.to_string()).unwrap()));
        assert!(session.accept(&cancel_request));
        let wait = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":2,"action":"wait-remote-mode-close"});
        let wait_request = Request::parse(&wait.to_string()).unwrap();
        assert!(session.accept(&wait_request));
        assert!(session.accept_message(&"b".repeat(32), "document"));
        assert!(!session.accept(&cancel_request));
        assert!(!session.accept(&wait_request));
        for (field, value) in [
            ("theme", serde_json::json!("system")),
            ("theme", serde_json::json!({"light":true})),
            ("lease_id", serde_json::json!("short")),
            ("client_id", serde_json::json!("")),
            ("client_id", serde_json::json!("bad\nclient")),
            ("language", serde_json::json!("unsupported")),
            ("path", serde_json::json!("/private/file")),
        ] {
            let mut bad = base.clone();
            bad["remote"][field] = value;
            assert!(Request::parse(&bad.to_string()).is_err(), "{field}");
        }
        for (field, value) in [
            ("url", serde_json::json!("x".repeat(513))),
            ("active", serde_json::json!(true)),
            ("remote", serde_json::Value::Null),
            ("json_request", serde_json::json!({"path":"/api/state"})),
            ("native_media", serde_json::json!({"method":"command"})),
            ("action", serde_json::json!("cancel")),
        ] {
            let mut bad = base.clone();
            bad[field] = value;
            assert!(Request::parse(&bad.to_string()).is_err(), "{field}");
        }
    }

    #[test]
    fn fullscreen_has_typed_fields_and_only_active_documents_can_change_ui() {
        let base = serde_json::json!({"schema_version":1,"document_id":"a".repeat(32),"id":1,
            "action":"set-player-fullscreen","active":true});
        let parsed = |value: &serde_json::Value| Request::parse(&value.to_string()).unwrap();
        let mut session = DocumentSession::default();
        assert!(!session.accept(&parsed(&base)));
        let mut document = base.clone();
        document["id"] = serde_json::json!(0);
        document["action"] = serde_json::json!("document");
        document.as_object_mut().unwrap().remove("active");
        assert!(session.accept(&parsed(&document)));
        assert!(session.is_current(&"a".repeat(32)));
        assert!(session.accept(&parsed(&document))); // Re-announcing is idempotent.
        assert!(session.accept(&parsed(&base)));
        let mut retire = document.clone();
        retire["action"] = serde_json::json!("retire");
        assert!(session.accept(&parsed(&retire)));
        assert!(!session.accept(&parsed(&base)));
        assert!(!session.accept(&parsed(&document)));
        document["document_id"] = serde_json::json!("b".repeat(32));
        assert!(session.accept(&parsed(&document)));
        assert!(!session.accept(&parsed(&retire)));
        let mut dim = base.clone();
        dim["action"] = serde_json::json!("dim-screen");
        assert!(Request::parse(&dim.to_string()).is_ok());
        dim["action"] = serde_json::json!("background-playback");
        assert!(Request::parse(&dim.to_string()).is_ok());
        dim.as_object_mut().unwrap().remove("active");
        assert!(Request::parse(&dim.to_string()).is_err());
        let mut bad = base.clone();
        bad["active"] = serde_json::json!("true");
        assert!(Request::parse(&bad.to_string()).is_err());
        bad["active"] = serde_json::json!(false);
        bad["url"] = serde_json::json!("https://account.bilibili.com/");
        assert!(Request::parse(&bad.to_string()).is_err());
        bad.as_object_mut().unwrap().remove("url");
        bad.as_object_mut().unwrap().remove("active");
        assert!(Request::parse(&bad.to_string()).is_err());
    }
}

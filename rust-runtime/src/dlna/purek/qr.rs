// Adapted from bilikara-next 7750dca, native_host/purek/protocol.rs (MIT),
// and ChunK-Helper 3b00533, Qr/PureKQrParser.cs (MIT, (c) 2026 键盘Office).
// Rewritten with bounded, redacted inputs. See THIRD_PARTY_NOTICES.md.
//! Pure QR interpretation. No network access or authorization side effects.

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::HashMap;

pub const MAX_QR_BYTES: usize = 32_768;
pub const MAX_TOKEN_BYTES: usize = 4_096;
static STANDARD_TOKEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^[0-9a-f]{8}-[0-9a-f]{4}$").expect("fixed standard QR token pattern")
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastQrVendor {
    Lebo,
    Youzi,
    Dangbei,
}

impl CastQrVendor {
    pub fn error_code(self) -> &'static str {
        match self {
            Self::Lebo => "purek_qr_lebo",
            Self::Youzi => "purek_qr_youzi",
            Self::Dangbei => "purek_qr_dangbei",
        }
    }
}

pub(crate) fn cast_qr_vendor(raw: &str) -> Option<CastQrVendor> {
    let url = Url::parse(raw.trim()).ok()?;
    match url.scheme() {
        "lelink" | "hpplay" => Some(CastQrVendor::Lebo),
        "youzi" | "youzicast" => Some(CastQrVendor::Youzi),
        "dangbei" => Some(CastQrVendor::Dangbei),
        "http" | "https" => {
            let host = url.domain()?.trim_end_matches('.');
            [
                ("hpplay.cn", CastQrVendor::Lebo),
                ("hpplay.com.cn", CastQrVendor::Lebo),
                ("youzicast.com", CastQrVendor::Youzi),
                ("dangbei.com", CastQrVendor::Dangbei),
            ]
            .into_iter()
            .find_map(|(domain, vendor)| {
                let prefix = host.strip_suffix(domain)?;
                (prefix.is_empty() || prefix.ends_with('.')).then_some(vendor)
            })
        }
        _ => None,
    }
}

pub(crate) fn is_official_qr(raw: &str) -> bool {
    raw.starts_with("conn.dolphinstar.cn/Remote?")
        || Url::parse(raw)
            .is_ok_and(|url| matches!(url.host_str(), Some("wx.chunk.cn" | "conn.dolphinstar.cn")))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomKind {
    Ktv,
    Home,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressClass {
    Private,
    Shared,
    LinkLocal,
    Hostname,
    LoopbackFixture,
}

pub(super) fn address_class(address: Ipv4Addr, policy: NetworkPolicy) -> Option<AddressClass> {
    if !policy.allows(address) {
        None
    } else if address.is_loopback() {
        Some(AddressClass::LoopbackFixture)
    } else if address.is_private() {
        Some(AddressClass::Private)
    } else if address.is_link_local() {
        Some(AddressClass::LinkLocal)
    } else {
        Some(AddressClass::Shared)
    }
}

/// Only these facts may enter a diagnostic record. Room values are ephemeral.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrFacts {
    pub place_present: bool,
    pub bill_present: bool,
    pub token_present: bool,
    pub token_bytes: usize,
    pub name_present: bool,
    pub appid_present: bool,
    pub address_class: AddressClass,
    pub requires_address_confirmation: bool,
}

#[derive(Clone)]
pub struct Room {
    pub(super) description: Url,
    pub(super) token: String,
    authorization_url: String,
    name: String,
    pub(super) facts: QrFacts,
}

impl std::fmt::Debug for Room {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Room")
            .field("facts", &self.facts)
            .finish_non_exhaustive()
    }
}

impl Room {
    pub fn parse(raw: &str) -> Result<Self, PureKError> {
        Self::parse_on(raw, NetworkPolicy::Lan)
    }

    /// Include the parsed destination and the outer room/bill binding.
    /// The caller holds a new random salt for a single failed attempt.
    pub(crate) fn retry_key(&self, salt: &[u8; 32]) -> [u8; 16] {
        let mut digest = Sha256::new();
        digest.update(salt);
        digest.update(self.description.as_str().as_bytes());
        digest.update([0]);
        digest.update(self.token.as_bytes());
        digest.update([0]);
        digest.update(self.authorization_url.as_bytes());
        digest.finalize()[..16].try_into().expect("SHA-256 prefix")
    }

    pub fn facts(&self) -> &QrFacts {
        &self.facts
    }

    pub fn kind(&self) -> RoomKind {
        if self.facts.place_present {
            RoomKind::Ktv
        } else {
            RoomKind::Home
        }
    }

    /// Sensitive, for explicit local UI use only; never log or persist this URL.
    pub fn authorization_url(&self) -> &str {
        &self.authorization_url
    }

    /// Sensitive room label, for the local UI only, never diagnostic metadata.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Private Host adapter input, never a public snapshot or diagnostic field.
    pub(crate) fn description_url(&self) -> &Url {
        &self.description
    }

    pub(super) fn parse_on(raw: &str, policy: NetworkPolicy) -> Result<Self, PureKError> {
        Self::parse_with_discovery(raw, policy, None)
    }

    pub(crate) fn parse_with_discovery(
        raw: &str,
        policy: NetworkPolicy,
        discovered_location: Option<&str>,
    ) -> Result<Self, PureKError> {
        let raw = raw.trim();
        if raw.len() > MAX_QR_BYTES || raw.chars().any(char::is_control) {
            return Err(invalid());
        }
        if let Some(vendor) = cast_qr_vendor(raw) {
            return Err(PureKError::new(
                PureKErrorCode::ThirdPartyQr(vendor),
                PolicyError::InvalidUrl.into(),
            ));
        }
        if raw.starts_with("conn.dolphinstar.cn/Remote?") {
            return Self::parse_home(&format!("https://{raw}"), policy, discovered_location);
        }
        if Url::parse(raw).is_ok_and(|url| url.host_str() == Some("conn.dolphinstar.cn")) {
            return Self::parse_home(raw, policy, discovered_location);
        }
        let outer = web(raw, "wx.chunk.cn", "/projection/login")?;
        let fields = query(&outer)?;
        let place = required(&fields, "place_code")?;
        let encoded = required(&fields, "projection_url")?
            .replace('-', "+")
            .replace('_', "/");
        let encoded: String = encoded.chars().filter(|c| *c != ' ').collect();
        let encoded = format!("{encoded}{}", "=".repeat((4 - encoded.len() % 4) % 4));
        let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
        let inner = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
        let inner = web(inner, "conn.dolphinstar.cn", "/Remote")
            .or_else(|_| web(&decode(inner, false)?, "conn.dolphinstar.cn", "/Remote"))?;
        let inner_fields = query(&inner)?;
        let mut description = safe_web(required(&inner_fields, "url")?)?;
        // Like ChunK's DescriptionUrl, accept receiver query/fragment syntax
        // without sending QR room/bill parameters to HTTP or multicast peers.
        description.set_query(None);
        description.set_fragment(None);
        // Intentional production policy: confirmation never permits public
        // literals or public DNS answers, keeping registration tokens on LAN.
        // Hostname confirmation only admits resolution to allowed IPv4 addresses.
        let class = match description.host() {
            Some(url::Host::Ipv4(address)) => address_class(address, policy).ok_or_else(invalid)?,
            Some(url::Host::Domain(host))
                if host.len() <= 253
                    && host.split('.').all(|part| {
                        !part.is_empty()
                            && part.len() <= 63
                            && !part.starts_with('-')
                            && !part.ends_with('-')
                            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    }) =>
            {
                AddressClass::Hostname
            }
            _ => return Err(invalid()),
        };
        let path = description.path().trim_end_matches('/');
        if !path.to_ascii_lowercase().ends_with("/description.xml") {
            let path = format!("{path}/description.xml");
            description.set_path(&path);
        }
        let token = required(&inner_fields, "token")?.to_owned();
        if token.len() > MAX_TOKEN_BYTES {
            return Err(invalid());
        }
        let name = inner_fields
            .get("name")
            .filter(|name| !name.trim().is_empty());
        if name.is_some_and(|name| name.chars().count() > 100) {
            return Err(invalid());
        }
        let facts = QrFacts {
            place_present: !place.is_empty(),
            bill_present: present(&fields, "bill_id"),
            token_present: true,
            token_bytes: token.len(),
            name_present: name.is_some(),
            appid_present: present(&inner_fields, "appid"),
            address_class: class,
            requires_address_confirmation: class == AddressClass::Hostname,
        };
        Ok(Self {
            description,
            token,
            authorization_url: outer.into(),
            name: name.cloned().unwrap_or_else(|| format!("房间 {place}")),
            facts,
        })
    }

    fn parse_home(
        raw: &str,
        policy: NetworkPolicy,
        discovered_location: Option<&str>,
    ) -> Result<Self, PureKError> {
        let inner = safe_web_on(raw, false)?;
        let (authority, path) = raw
            .split_once("://")
            .and_then(|(_, rest)| rest.split_once('/'))
            .ok_or_else(invalid)?;
        if !authority.eq_ignore_ascii_case("conn.dolphinstar.cn")
            || !path.starts_with("Remote?")
            || inner.host_str() != Some("conn.dolphinstar.cn")
            || inner.path() != "/Remote"
            || inner.port().is_some()
            || inner.fragment().is_some()
        {
            return Err(invalid());
        }
        let mut fields = query_on(&inner, true)?;
        if fields
            .keys()
            .any(|key| !["url", "token", "name", "appid"].contains(&key.as_str()))
        {
            return Err(invalid());
        }
        let discovered = if fields.get("url").is_none_or(String::is_empty) {
            let mut location = safe_web(discovered_location.ok_or_else(invalid)?)?;
            if location.scheme() != "http" {
                return Err(invalid());
            }
            let host = location.host_str().ok_or_else(invalid)?;
            let port = location.port_or_known_default().ok_or_else(invalid)?;
            fields.insert("url".into(), format!("http://{host}:{port}"));
            location.set_fragment(None);
            Some(location)
        } else {
            None
        };
        let base = required(&fields, "url")?;
        let mut description = safe_web(base)?;
        let address = match description.host() {
            Some(url::Host::Ipv4(address))
                if address.is_private()
                    || policy == NetworkPolicy::LoopbackFixture && address.is_loopback() =>
            {
                address
            }
            _ => return Err(invalid()),
        };
        let base_authority = base.split_once("://").ok_or_else(invalid)?.1;
        let authority = base_authority.strip_suffix('/').unwrap_or(base_authority);
        let (host, port) = authority.split_once(':').ok_or_else(invalid)?;
        if description.scheme() != "http"
            || description.path() != "/"
            || description.query().is_some()
            || description.fragment().is_some()
            || host != address.to_string()
            || port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().ok().is_none_or(|port| port == 0)
        {
            return Err(invalid());
        }
        let token = required(&fields, "token")?;
        if !STANDARD_TOKEN.is_match(token)
            || fields
                .get("appid")
                .is_some_and(|id| id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(invalid());
        }
        let name = fields.get("name").filter(|name| !name.trim().is_empty());
        if name.is_some_and(|name| name.chars().count() > 100) {
            return Err(invalid());
        }
        if let Some(location) = discovered {
            description = location;
        } else {
            description.set_path("/description.xml");
        }
        // Re-encode the decoded label as UTF-8. The private link can then round
        // trip through prepare/assistance and the registration parser unchanged.
        let mut authorization = inner;
        authorization.query_pairs_mut().clear();
        for key in ["url", "token", "name", "appid"] {
            if let Some(value) = fields.get(key) {
                authorization.query_pairs_mut().append_pair(key, value);
            }
        }
        Ok(Self {
            description,
            token: token.to_owned(),
            authorization_url: authorization.into(),
            name: name.cloned().unwrap_or_else(|| "Dolphinstar".into()),
            facts: QrFacts {
                place_present: false,
                bill_present: false,
                token_present: true,
                token_bytes: token.len(),
                name_present: name.is_some(),
                appid_present: present(&fields, "appid"),
                address_class: address_class(address, policy).ok_or_else(invalid)?,
                requires_address_confirmation: false,
            },
        })
    }
}

fn invalid() -> PureKError {
    PureKError::new(PureKErrorCode::InvalidQr, PolicyError::InvalidUrl.into())
}

pub(super) fn safe_web(raw: &str) -> Result<Url, PureKError> {
    safe_web_on(raw, true)
}

fn safe_web_on(raw: &str, utf8_query: bool) -> Result<Url, PureKError> {
    if raw.len() > MAX_QR_BYTES
        || raw.chars().any(char::is_control)
        || raw.contains(['\\', '<', '>', '"', '`'])
    {
        return Err(invalid());
    }
    let url = Url::parse(raw).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() == Some(0)
    {
        return Err(invalid());
    }
    // URL parsers otherwise normalize away some dangerous encoded characters.
    let path = decode(url.path(), false)?;
    if utf8_query {
        decode(url.query().unwrap_or_default(), false)?;
    }
    if path.chars().any(char::is_control) || path.contains(['\\', '<', '>', '"', '`']) {
        return Err(invalid());
    }
    Ok(url)
}

fn web(raw: &str, host: &str, path: &str) -> Result<Url, PureKError> {
    let mut url = safe_web(raw)?;
    if url.host_str() != Some(host) || !url.path().trim_end_matches('/').eq_ignore_ascii_case(path)
    {
        return Err(invalid());
    }
    url.set_fragment(None);
    Ok(url)
}

fn present(fields: &HashMap<String, String>, key: &str) -> bool {
    fields.get(key).is_some_and(|value| !value.is_empty())
}

fn required<'a>(fields: &'a HashMap<String, String>, key: &str) -> Result<&'a str, PureKError> {
    fields
        .get(key)
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(invalid)
}

fn query(url: &Url) -> Result<HashMap<String, String>, PureKError> {
    query_on(url, false)
}

fn query_on(url: &Url, gbk_name: bool) -> Result<HashMap<String, String>, PureKError> {
    let mut fields = HashMap::new();
    for pair in url
        .query()
        .unwrap_or_default()
        .split('&')
        .filter(|s| !s.is_empty())
    {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode(key, false)?.to_ascii_lowercase();
        let value = if gbk_name && key == "name" {
            let bytes = decode_bytes(value, true)?;
            let decoded = std::str::from_utf8(&bytes)
                .map(std::borrow::Cow::Borrowed)
                .ok()
                .or_else(|| {
                    encoding_rs::GBK.decode_without_bom_handling_and_without_replacement(&bytes)
                })
                .ok_or_else(invalid)?
                .into_owned();
            if decoded.chars().any(char::is_control) {
                return Err(invalid());
            }
            decoded
        } else {
            decode(value, key == "name")?
        };
        if fields.insert(key, value).is_some() {
            return Err(invalid());
        }
    }
    Ok(fields)
}

/// Percent-decode exactly once; only raw '+' in a name is a form space.
/// Malformed escapes remain errors, unlike ChunK's Uri.UnescapeDataString.
/// Keep this strict interpretation until actual InvalidQr samples justify it.
fn decode(value: &str, form: bool) -> Result<String, PureKError> {
    let decoded = String::from_utf8(decode_bytes(value, form)?).map_err(|_| invalid())?;
    if decoded.chars().any(char::is_control) {
        return Err(invalid());
    }
    Ok(decoded)
}

fn decode_bytes(value: &str, form: bool) -> Result<Vec<u8>, PureKError> {
    let mut bytes = Vec::with_capacity(value.len());
    let mut input = value.bytes();
    while let Some(byte) = input.next() {
        bytes.push(match byte {
            b'%' => {
                let high = input
                    .next()
                    .and_then(|b| (b as char).to_digit(16))
                    .ok_or_else(invalid)?;
                let low = input
                    .next()
                    .and_then(|b| (b as char).to_digit(16))
                    .ok_or_else(invalid)?;
                ((high << 4) | low) as u8
            }
            b'+' if form => b' ',
            _ => byte,
        });
    }
    Ok(bytes)
}

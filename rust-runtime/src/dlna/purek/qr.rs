// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The two codes: a venue wraps the address that a code at home is.
//!
//! `docs/purek-protocol.md` shows the codes that were seen. No venue can be
//! visited for a test, so more than that is read; each such place is marked
//! "Tolerated" and rests on no code that anybody has seen.

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use url::Host;

const MAX_CODE_BYTES: usize = 32 * 1024;
const MAX_NAME_CHARS: usize = 100;
/// Shown for a code that names neither a room nor a place. The page shows the
/// name as it is, so it has to read the same in every language.
const UNNAMED: &str = "KTV";
/// Host and path of the vendor's pages.
/// Tolerated: https, any port, any case and `/` at the end of the path.
const VENUE: (&str, &str) = ("wx.chunk.cn", "/projection/login");
const RECEIVER: (&str, &str) = ("conn.dolphinstar.cn", "/remote");
/// All that a code may hold. Tolerated: a venue without `bill_id`, a code at
/// home with `appid`, and either without a name.
const VENUE_FIELDS: &[&str] = &["bill_id", "place_code", "projection_url"];
const RECEIVER_FIELDS: &[&str] = &["url", "token", "name", "appid"];

/// Other casting apps whose codes a person may scan by mistake.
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

/// By scheme or by domain, subdomains included.
pub fn cast_qr_vendor(raw: &str) -> Option<CastQrVendor> {
    if raw.len() > MAX_CODE_BYTES {
        return None;
    }
    match raw.split_once(':')?.0.to_ascii_lowercase().as_str() {
        "lelink" | "hpplay" => return Some(CastQrVendor::Lebo),
        "youzi" | "youzicast" => return Some(CastQrVendor::Youzi),
        "dangbei" => return Some(CastQrVendor::Dangbei),
        _ => {}
    }
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    [
        ("hpplay.cn", CastQrVendor::Lebo),
        ("hpplay.com.cn", CastQrVendor::Lebo),
        ("youzicast.com", CastQrVendor::Youzi),
        ("dangbei.com", CastQrVendor::Dangbei),
    ]
    .into_iter()
    .find(|(domain, _)| {
        host.strip_suffix(domain)
            .is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
    })
    .map(|(_, vendor)| vendor)
}

/// Whether the text is a link to one of the vendor's own hosts. It may still
/// be a code that `Room::parse` refuses.
pub fn is_official_qr(raw: &str) -> bool {
    raw.len() <= MAX_CODE_BYTES
        && Url::parse(raw).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && [VENUE.0, RECEIVER.0]
                    .iter()
                    .any(|host| url.host_str() == Some(host))
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomKind {
    Ktv,
    Home,
}

/// A code that was understood. Nothing was asked of the receiver yet.
#[derive(Clone)]
pub struct Room {
    kind: RoomKind,
    name: String,
    pub(super) token: String,
    code: Url,
    address: Address,
    facts: QrFacts,
}

/// Where the receiver is.
#[derive(Clone)]
struct Address {
    description: Url,
    /// Path of the address in the code, without `/` at its end. The vendor's
    /// page puts the path of the service behind the whole address, so the
    /// description and the registration both lie below it.
    prefix: String,
    class: AddressClass,
}

impl std::fmt::Debug for Room {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Room")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

fn invalid() -> PureKError {
    PureKError::new(PureKErrorCode::InvalidQr, PolicyError::InvalidUrl)
}

fn not_allowed() -> PureKError {
    PureKError::new(
        PureKErrorCode::AddressNotAllowed,
        PolicyError::AddressNotAllowed,
    )
}

impl Room {
    pub fn parse(raw: &str) -> Result<Self, PureKError> {
        Self::parse_with_discovery(raw, AddressScope::Lan, None)
    }

    /// `discovered_location` is the description of the only fitting receiver
    /// that discovery found.
    /// Tolerated: it completes a code at home without an address.
    pub fn parse_with_discovery(
        raw: &str,
        policy: AddressScope,
        discovered_location: Option<&str>,
    ) -> Result<Self, PureKError> {
        if let Some(vendor) = cast_qr_vendor(raw) {
            return Err(PureKError::new(
                PureKErrorCode::ThirdPartyQr(vendor),
                PolicyError::InvalidUrl,
            ));
        }
        if let Some(code) = official(raw, RECEIVER) {
            let fields = Fields::read(&code, RECEIVER_FIELDS)?;
            let address = match (fields.text("url")?, discovered_location) {
                (Some(value), _) => receiver(&value, RoomKind::Home, policy)?,
                (None, Some(location)) => discovered(location, policy)?,
                (None, None) => return Err(invalid()),
            };
            return Self::new(RoomKind::Home, &code, &fields, address, None, false);
        }
        let code = official(raw, VENUE).ok_or_else(invalid)?;
        let outer = Fields::read(&code, VENUE_FIELDS)?;
        let place = outer.text("place_code")?.ok_or_else(invalid)?;
        let wrapped = outer.text("projection_url")?.ok_or_else(invalid)?;
        let inner = official(&unwrap(&wrapped).ok_or_else(invalid)?, RECEIVER);
        let inner = inner.ok_or_else(invalid)?;
        let fields = Fields::read(&inner, RECEIVER_FIELDS)?;
        let address = fields.text("url")?.ok_or_else(invalid)?;
        let address = receiver(&address, RoomKind::Ktv, policy)?;
        let bill = outer.text("bill_id")?.is_some();
        Self::new(RoomKind::Ktv, &code, &fields, address, Some(&place), bill)
    }

    fn new(
        kind: RoomKind,
        code: &Url,
        fields: &Fields<'_>,
        address: Address,
        place: Option<&str>,
        bill_present: bool,
    ) -> Result<Self, PureKError> {
        let token = fields.text("token")?.ok_or_else(invalid)?;
        let name = fields.name()?;
        let facts = QrFacts {
            place_present: place.is_some(),
            bill_present,
            token_present: true,
            token_bytes: token.len(),
            name_present: name.is_some(),
            appid_present: fields.text("appid")?.is_some(),
            address_class: address.class,
            requires_address_confirmation: address.class == AddressClass::Hostname,
        };
        // The number alone, because a word beside it would have a language.
        let name = name.as_deref().or(place).unwrap_or(UNNAMED);
        Ok(Self {
            kind,
            name: name.chars().take(MAX_NAME_CHARS).collect(),
            token,
            code: code.clone(),
            address,
            facts,
        })
    }

    pub fn kind(&self) -> RoomKind {
        self.kind
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn facts(&self) -> &QrFacts {
        &self.facts
    }

    /// The scanned link itself. A venue admits a phone on that page.
    pub fn authorization_url(&self) -> &str {
        self.code.as_str()
    }

    pub fn description_url(&self) -> &Url {
        &self.address.description
    }

    /// `path` of the receiver as the code addresses it.
    pub(super) fn path_on_receiver(&self, path: &str) -> String {
        format!("{}{path}", self.address.prefix)
    }

    /// Tells two codes apart without keeping them.
    pub fn retry_key(&self, salt: &[u8]) -> [u8; 16] {
        let digest = Sha256::new()
            .chain_update(salt)
            .chain_update(self.code.as_str())
            .finalize();
        let mut key = [0; 16];
        key.copy_from_slice(&digest[..16]);
        key
    }
}

/// `raw` as a link to exactly this page of the vendor.
fn official(raw: &str, (host, path): (&str, &str)) -> Option<Url> {
    // `Url` drops tabs and line ends in silence, so look for them first.
    if raw.len() > MAX_CODE_BYTES || raw.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host_str() == Some(host)
        && url.path().trim_end_matches('/').eq_ignore_ascii_case(path)
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

/// Standard base64 without end marks.
/// Tolerated: end marks and the alphabet for links.
fn unwrap(value: &str) -> Option<String> {
    let value = value.trim_end_matches('=');
    let standard: String = value
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    String::from_utf8(STANDARD_NO_PAD.decode(standard).ok()?).ok()
}

/// The receiver that a code names: a private IPv4 address with its port.
/// Tolerated in both: a path, and a query, which is dropped. In a venue also
/// the other local addresses, a host name and a missing port.
fn receiver(value: &str, kind: RoomKind, policy: AddressScope) -> Result<Address, PureKError> {
    let mut url = Url::parse(value).map_err(|_| invalid())?;
    if url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err(invalid());
    }
    let class = match url.host() {
        Some(Host::Ipv4(address)) if policy.admits(address) => AddressClass::of(address),
        // Whether the name may be used is asked before it is looked up.
        Some(Host::Domain(_)) => AddressClass::Hostname,
        _ => return Err(not_allowed()),
    };
    if kind == RoomKind::Home {
        // No page of the vendor vouches for this address, so it has to be as
        // plain as the receiver writes it: a private address with its port.
        if !matches!(class, AddressClass::Private | AddressClass::LoopbackOnly) {
            return Err(not_allowed());
        }
        if !names_port(value) {
            return Err(invalid());
        }
    }
    let prefix = url.path().trim_end_matches('/').to_owned();
    url.set_path(&format!("{prefix}/description.xml"));
    url.set_query(None);
    Ok(Address {
        description: url,
        prefix,
        class,
    })
}

/// `Url::port` is empty for a written `:80`.
fn names_port(value: &str) -> bool {
    value
        .split_once("://")
        .and_then(|(_, rest)| rest.split(['/', '?']).next())
        .and_then(|authority| authority.rsplit_once(':'))
        .is_some_and(|(_, port)| !port.is_empty())
}

/// A description may lie anywhere on the receiver, so a found one tells no
/// prefix.
fn discovered(location: &str, policy: AddressScope) -> Result<Address, PureKError> {
    let (url, address) = dlna_policy::local_url(location, policy)
        .map_err(|error| PureKError::new(PureKErrorCode::AddressNotAllowed, error))?;
    Ok(Address {
        description: url,
        prefix: String::new(),
        class: AddressClass::of(address),
    })
}

/// The query of a code as it stands there. The address and the name in it are
/// not escaped, so only `&` and the first `=` separate.
/// Tolerated: escaped values.
struct Fields<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Fields<'a> {
    fn read(code: &'a Url, known: &[&str]) -> Result<Self, PureKError> {
        let mut fields = Vec::new();
        for part in code.query().ok_or_else(invalid)?.split('&') {
            let (key, value) = part.split_once('=').ok_or_else(invalid)?;
            if !known.contains(&key) || fields.iter().any(|(seen, _)| *seen == key) {
                return Err(invalid());
            }
            fields.push((key, value));
        }
        Ok(Self(fields))
    }

    fn raw(&self, key: &str) -> Option<&'a str> {
        self.0
            .iter()
            .find(|(name, value)| *name == key && !value.is_empty())
            .map(|(_, value)| *value)
    }

    /// `None` when it is missing or empty.
    fn text(&self, key: &str) -> Result<Option<String>, PureKError> {
        self.raw(key)
            .map(|value| readable(String::from_utf8(unescape(value)).ok()))
            .transpose()
    }

    /// Tolerated: `+` for a space and GBK. Only here, because a name is shown
    /// and never sent back.
    fn name(&self) -> Result<Option<String>, PureKError> {
        self.raw("name")
            .map(|value| {
                let bytes = unescape(&value.replace('+', " "));
                readable(
                    String::from_utf8(bytes)
                        .or_else(|error| {
                            encoding_rs::GBK
                                .decode_without_bom_handling_and_without_replacement(
                                    error.as_bytes(),
                                )
                                .map(|name| name.into_owned())
                                .ok_or(error)
                        })
                        .ok(),
                )
            })
            .transpose()
    }
}

fn readable(text: Option<String>) -> Result<String, PureKError> {
    text.filter(|text| !text.chars().any(char::is_control))
        .ok_or_else(invalid)
}

/// Resolves `%xx`; anything else stays as it is, `+` as well.
fn unescape(value: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(value.len());
    let mut rest = value.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let digit = |at: usize| tail.get(at).and_then(|&b| char::from(b).to_digit(16));
        match (first, digit(0), digit(1)) {
            (b'%', Some(high), Some(low)) => {
                bytes.push((high * 16 + low) as u8);
                rest = &tail[2..];
            }
            _ => {
                bytes.push(first);
                rest = tail;
            }
        }
    }
    bytes
}

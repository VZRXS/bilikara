//! Pure K QR / UPnP wire validation. Protocol reference: ChunK-Helper (MIT),
//! e223fac61e3991689bf7ef7125297583f5b56b9e; attribution in third-party notices.
use super::*;

#[derive(Clone)]
pub(crate) struct Room {
    pub name: String,
    pub description: Url,
    pub authorization: Option<crate::dlna::purek::Room>,
}
fn invalid() -> ApiError {
    failure(400, "qr_invalid", "请使用完整的纯 K 房间投屏二维码")
}
pub(super) fn local_address(url: &Url) -> Result<Ipv4Addr, ApiError> {
    let ip = url
        .host_str()
        .and_then(|s| s.parse::<Ipv4Addr>().ok())
        .ok_or_else(invalid)?;
    let allowed = ip.is_private();
    #[cfg(test)]
    let allowed = allowed || ip.is_loopback();
    if !matches!(url.scheme(), "http" | "https")
        || !allowed
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
    {
        return Err(invalid());
    }
    Ok(ip)
}
impl Room {
    #[cfg(test)]
    pub fn from_input(raw: &str) -> Result<Self, ApiError> {
        Self::from_input_at(raw, None)
    }

    pub fn from_input_at(raw: &str, discovered_location: Option<&str>) -> Result<Self, ApiError> {
        if t9::qr::is_official_qr(raw.trim()) || t9::qr::cast_qr_vendor(raw).is_some() {
            Self::parse_at(raw, discovered_location)
        } else {
            Self::dlna(raw)
        }
    }

    pub fn dlna(raw: &str) -> Result<Self, ApiError> {
        let invalid = || failure(400, "description_invalid", "请填写局域网 DLNA 设备描述地址");
        if raw.len() > 4096 || raw.chars().any(char::is_control) {
            return Err(invalid());
        }
        let description = Url::parse(raw.trim()).map_err(|_| invalid())?;
        local_address(&description).map_err(|_| invalid())?;
        Ok(Self {
            name: "DLNA".into(),
            description,
            authorization: None,
        })
    }

    pub fn connection_type(&self) -> &'static str {
        if self.authorization.is_some() {
            "purek"
        } else {
            "dlna"
        }
    }

    pub fn room_kind(&self) -> Option<&'static str> {
        self.authorization.as_ref().map(|room| match room.kind() {
            t9::RoomKind::Ktv => "ktv",
            t9::RoomKind::Home => "home",
        })
    }

    pub fn authorization_url(&self) -> Option<&str> {
        self.authorization
            .as_ref()
            .map(crate::dlna::purek::Room::authorization_url)
    }

    #[cfg(test)]
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        Self::parse_at(raw, None)
    }

    pub fn parse_at(raw: &str, discovered_location: Option<&str>) -> Result<Self, ApiError> {
        use crate::dlna::dlna_policy::NetworkPolicy;
        let parsed = t9::Room::parse_with_discovery(raw, NetworkPolicy::Lan, discovered_location);
        #[cfg(test)]
        let parsed = parsed.or_else(|_| {
            t9::Room::parse_with_discovery(raw, NetworkPolicy::LoopbackFixture, discovered_location)
        });
        let authorization = parsed.map_err(|error| super::authorization_error(&error))?;
        Ok(Self::from_authorization(authorization))
    }

    pub fn from_authorization(authorization: t9::Room) -> Self {
        Self {
            name: authorization.name().to_owned(),
            description: authorization.description_url().clone(),
            authorization: Some(authorization),
        }
    }
}

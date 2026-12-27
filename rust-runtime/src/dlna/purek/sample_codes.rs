// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Codes for tests, in the shapes of `docs/purek-protocol.md`. All values are
//! invented.
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};

pub(crate) const TOKEN: &str = "0a1b2c3d-4e5f";
/// What the same room shows after its code has changed.
pub(crate) const NEXT_TOKEN: &str = "f5e4d3c2-b1a0";
pub(crate) const NAME: &str = "纯K-测试分店";
pub(crate) const PLACE: &str = "203";
pub(crate) const APPID: &str = "00112233445566778899aabbccddeeff";
pub(crate) const BILL: &str = "01234567-89ab-4cde-8f01-23456789abcd";

/// `address` is what follows `http://`.
pub(crate) fn home(address: &str) -> String {
    home_with(address, TOKEN)
}

fn home_with(address: &str, token: &str) -> String {
    format!("http://conn.dolphinstar.cn/Remote?url=http://{address}&token={token}&name={NAME}")
}

/// The code of a venue around the link of a receiver.
pub(crate) fn wrap(inner: &str) -> String {
    format!(
        "http://wx.chunk.cn/projection/login?bill_id={BILL}&place_code={PLACE}&projection_url={}",
        STANDARD_NO_PAD.encode(inner)
    )
}

pub(crate) fn venue(address: &str) -> String {
    venue_with(address, TOKEN)
}

pub(crate) fn venue_with(address: &str, token: &str) -> String {
    wrap(&format!("{}&appid={APPID}", home_with(address, token)))
}

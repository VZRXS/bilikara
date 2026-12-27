// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Redacted at capture. Never retain a response header, XML text or URL.
use super::dlna_policy::DescriptionFailure;
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderMap};
use serde::Serialize;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DescriptionFacts {
    body_bytes: Option<usize>,
    content_length_present: Option<bool>,
    content_length_matches: Option<bool>,
    mime: Option<&'static str>,
    charset: Option<&'static str>,
    xml_encoding: Option<&'static str>,
    has_doctype: Option<bool>,
    #[serde(flatten, serialize_with = "serialize_failure")]
    pub(super) failure: DescriptionFailure,
}

fn serialize_failure<S: serde::Serializer>(
    facts: &DescriptionFailure,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut fields = serializer.serialize_map(Some(4))?;
    fields.serialize_entry("xml_line", &facts.xml_line)?;
    fields.serialize_entry("xml_column", &facts.xml_column)?;
    fields.serialize_entry("control_address_class", &facts.control_address_class)?;
    fields.serialize_entry("control_port_same", &facts.control_port_same)?;
    fields.end()
}

fn allowed(value: &[u8], known: &[&'static str]) -> &'static str {
    known
        .iter()
        .copied()
        .find(|item| value.eq_ignore_ascii_case(item.as_bytes()))
        .unwrap_or("other")
}
fn encoding(value: &[u8]) -> &'static str {
    allowed(
        value,
        &[
            "utf-8",
            "utf8",
            "utf-16",
            "utf-16le",
            "utf-16be",
            "gb2312",
            "gbk",
            "gb18030",
            "big5",
            "us-ascii",
            "iso-8859-1",
            "windows-1252",
            "shift_jis",
        ],
    )
}

impl DescriptionFacts {
    pub(super) fn headers(&mut self, headers: &HeaderMap) -> Option<u64> {
        let length = headers.get(CONTENT_LENGTH);
        self.content_length_present = Some(length.is_some());
        if let Some(value) = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
            let mut fields = value.split(';');
            self.mime = fields.next().map(|s| {
                allowed(
                    s.trim().as_bytes(),
                    &[
                        "text/xml",
                        "application/xml",
                        "text/html",
                        "text/plain",
                        "application/octet-stream",
                        "application/json",
                    ],
                )
            });
            self.charset = fields
                .filter_map(|p| p.split_once('='))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case("charset"))
                .map(|(_, v)| encoding(v.trim().trim_matches('"').as_bytes()));
        }
        length.and_then(|v| v.to_str().ok()?.trim().parse().ok())
    }
    pub(super) fn body(&mut self, bytes: &[u8], received: usize, declared: Option<u64>) {
        static ENCODING: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
            regex::bytes::Regex::new(
                r#"(?-u)^(?:\xEF\xBB\xBF)?<\?xml(?:\s+[^?]*?)?\s+encoding\s*=\s*["']([^"']+)["']"#,
            )
            .expect("XML declaration pattern")
        });
        self.body_bytes = Some(received);
        self.content_length_matches = declared.map(|n| n == received as u64);
        // XML markup is ASCII-compatible in GBK and most legacy encodings.
        // UTF-16 needs a diagnostic view even though the transport rejects it.
        let utf16 = if bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"<\0?\0") {
            Some(encoding_rs::UTF_16LE)
        } else if bytes.starts_with(b"\xfe\xff") || bytes.starts_with(b"\0<\0?") {
            Some(encoding_rs::UTF_16BE)
        } else {
            None
        };
        let decoded = utf16.map(|enc| enc.decode_with_bom_removal(bytes).0);
        let markup = decoded.as_ref().map_or(bytes, |text| text.as_bytes());
        self.xml_encoding = ENCODING.captures(markup).map(|caps| encoding(&caps[1]));
        self.has_doctype = Some(markup.windows(9).any(|w| w == b"<!DOCTYPE"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf16_declaration_and_doctype_are_visible_as_categories() {
        let body: Vec<_> = "\u{feff}<?xml version='1.0' encoding='UTF-16'?><!DOCTYPE r><r/>"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let mut facts = DescriptionFacts::default();
        facts.body(&body, body.len(), None);
        assert_eq!(facts.xml_encoding, Some("utf-16"));
        assert_eq!(facts.has_doctype, Some(true));
    }
    #[test]
    fn unknown_labels_and_missing_length_are_redacted() {
        let mut facts = DescriptionFacts::default();
        let mut headers = HeaderMap::new();
        headers.insert(
            CONTENT_TYPE,
            "application/secret; charset=private-id".parse().unwrap(),
        );
        let declared = facts.headers(&headers);
        let bytes = b"<?xml version='1.0' encoding='private-id'?>";
        facts.body(bytes, bytes.len(), declared);
        let value = serde_json::json!(facts);
        assert_eq!(value["content_length_present"], false);
        assert!(value["content_length_matches"].is_null());
        for key in ["mime", "charset", "xml_encoding"] {
            assert_eq!(value[key], "other");
        }
        assert!(!value.to_string().contains("secret"));
        assert!(!value.to_string().contains("private-id"));
    }
}

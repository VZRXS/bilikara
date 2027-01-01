// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Source identity and quick-request policy, independent of network and state.
mod wire;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MediaSource {
    #[default]
    Bilibili,
    YouTube {
        video_id: String,
    },
    Local {
        device_id: String,
        file_id: String,
    },
}

pub const LOCAL_HOST: &str = "host";

/// An opaque registration ID, never an input to a path or URL builder.
pub fn valid_local_file_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_device_id(id: &str) -> bool {
    !id.trim().is_empty()
        && id.len() <= 128
        && !matches!(id, "." | "..")
        && !id.contains([':', '/', '\\'])
        && !id.chars().any(char::is_control)
}

/// Record-only adapters (including statistics) can recognize a stored local
/// key without inferring a provider from a missing BV or a display label.
pub fn is_local_key(key: &str) -> bool {
    key.strip_prefix("local:")
        .and_then(|s| s.split_once(':'))
        .is_some_and(|(device, file)| valid_device_id(device) && valid_local_file_id(file))
}

/// Statistics merge Bilibili pages, but keep provider-scoped record keys
/// for other sources and for legacy Bilibili records that have only an aid.
pub fn stats_song_key<'a>(key: &'a str, bvid: &'a str) -> &'a str {
    if is_local_key(key) || key.starts_with("youtube:") || bvid.is_empty() {
        key
    } else {
        bvid
    }
}

impl MediaSource {
    pub fn local_host(file_id: &str) -> Option<Self> {
        valid_local_file_id(file_id).then(|| Self::Local {
            device_id: LOCAL_HOST.into(),
            file_id: file_id.into(),
        })
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local { .. })
    }

    pub fn local_key(&self) -> Option<String> {
        match self {
            Self::Local { device_id, file_id } => Some(format!("local:{device_id}:{file_id}")),
            Self::Bilibili | Self::YouTube { .. } => None,
        }
    }

    /// Extract one video identity from a URL or pasted share text. Only the
    /// validated eleven-character ID reaches network/download services.
    pub fn youtube_input(input: &str) -> Result<Option<Self>, &'static str> {
        let links = regex::Regex::new(
            r#"(?i)(?:[a-z][a-z0-9+.-]*://|(?:(?:www|m|music)\.)?(?:youtube\.com|youtu\.be|youtube-nocookie\.com)/)[A-Za-z0-9:/?&=#.%_+~@!$*\\-]+"#,
        )
        .expect("constant video-link expression");
        let mut selected = None;
        let mut invalid_youtube = false;
        for candidate in links.find_iter(input) {
            // Do not recognize a suffix inside another hostname, URL or email.
            if input[..candidate.start()]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || "_-.@/=?&#%".contains(c))
            {
                continue;
            }
            let link = candidate
                .as_str()
                .trim_end_matches(['.', ',', '!', ';', ')', ']', '}', '>', '\'', '"']);
            // ASCII quotation/bracket delimiters can border a shared URL too.
            let link = link.split(['<', '>', '"', '\'']).next().unwrap_or("");
            match youtube_link(link) {
                Ok(Some(source)) => {
                    if selected
                        .as_ref()
                        .is_some_and(|previous| previous != &source)
                    {
                        return Err("Multiple YouTube videos found; paste one video link");
                    }
                    selected = Some(source);
                }
                Err(_) => invalid_youtube = true,
                Ok(None) => {}
            }
        }
        if selected.is_some() || !invalid_youtube {
            Ok(selected)
        } else {
            Err("Invalid YouTube video link")
        }
    }

    // Retain the existing public Rust entry point for callers using watch URLs.
    pub fn youtube_watch(input: &str) -> Result<Option<Self>, &'static str> {
        Self::youtube_input(input)
    }

    pub fn canonical_url(&self) -> Option<String> {
        match self {
            Self::Bilibili | Self::Local { .. } => None,
            Self::YouTube { video_id } => {
                Some(format!("https://www.youtube.com/watch?v={video_id}"))
            }
        }
    }

    pub fn is_bilibili(&self) -> bool {
        matches!(self, Self::Bilibili)
    }

    pub fn is_valid(&self) -> bool {
        match self {
            Self::Bilibili => true,
            Self::YouTube { video_id } => valid_youtube_id(video_id),
            Self::Local { device_id, file_id } => {
                valid_device_id(device_id) && valid_local_file_id(file_id)
            }
        }
    }
}

fn youtube_link(input: &str) -> Result<Option<MediaSource>, &'static str> {
    let (scheme, rest) = input.split_once("://").unwrap_or(("https", input));
    let (authority, tail) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    let host = host.to_ascii_lowercase();
    if !matches!(
        host.as_str(),
        "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtu.be"
            | "www.youtu.be"
            | "youtube-nocookie.com"
            | "www.youtube-nocookie.com"
    ) {
        return Ok(None);
    }
    let error = "Invalid YouTube video link";
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || !authority.eq_ignore_ascii_case(&host)
        || input.contains('\\')
    {
        return Err(error);
    }
    let tail = tail.split('#').next().unwrap_or("");
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    let id = if matches!(host.as_str(), "youtu.be" | "www.youtu.be") {
        path
    } else if path == "watch" && !host.ends_with("youtube-nocookie.com") {
        let mut ids = query.split('&').filter_map(|pair| pair.strip_prefix("v="));
        let id = ids.next().ok_or(error)?;
        if ids.next().is_some() {
            return Err(error);
        }
        id
    } else {
        let (kind, id) = path.split_once('/').ok_or(error)?;
        if !matches!(kind, "shorts" | "live" | "embed" | "v")
            || (host.ends_with("youtube-nocookie.com") && kind != "embed")
        {
            return Err(error);
        }
        id
    };
    if !valid_youtube_id(id) {
        return Err(error);
    }
    Ok(Some(MediaSource::YouTube {
        video_id: id.to_owned(),
    }))
}

pub fn valid_youtube_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_wire_is_a_bounded_pair_and_keeps_foreign_ids_without_a_url() {
        let file = "0123456789abcdef0123456789abcdef";
        let host = MediaSource::local_host(file).unwrap();
        assert_eq!(host.canonical_url(), None);
        assert_eq!(host.local_key(), Some(format!("local:host:{file}")));
        assert!(is_local_key(&host.local_key().unwrap()));
        let mut wire = serde_json::to_value(host).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({"provider":"local","device_id":"host","file_id":file})
        );
        wire["device_id"] = "future-device".into();
        let foreign: MediaSource = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&foreign).unwrap(), wire);
        assert_eq!(
            foreign.local_key(),
            Some(format!("local:future-device:{file}"))
        );
        for bad in [
            "",
            "../private",
            "file://x",
            "a:b",
            "a\0b",
            &"x".repeat(129),
        ] {
            wire["device_id"] = bad.into();
            assert!(serde_json::from_value::<MediaSource>(wire.clone()).is_err());
        }
        wire["device_id"] = "host".into();
        for bad in [
            "",
            &file[1..],
            &file.to_uppercase(),
            &"g".repeat(32),
            "../private",
        ] {
            assert!(MediaSource::local_host(bad).is_none());
            wire["file_id"] = bad.into();
            assert!(serde_json::from_value::<MediaSource>(wire.clone()).is_err());
        }
        wire["file_id"] = file.into();
        wire["path"] = "PRIVATE".into();
        assert!(serde_json::from_value::<MediaSource>(wire).is_err());
    }

    #[test]
    fn common_links_and_shared_text_follow_the_cross_client_fixtures() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/youtube_inputs.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let input = case["input"].as_str().unwrap();
            let actual = MediaSource::youtube_input(input);
            if case["error"] == true {
                assert!(actual.is_err(), "{input}: {actual:?}");
            } else {
                let expected = case["video_id"].as_str().map(|id| MediaSource::YouTube {
                    video_id: id.into(),
                });
                assert_eq!(actual, Ok(expected), "{input}");
            }
        }
    }

    #[test]
    fn watch_is_canonical_and_never_enqueues_a_playlist() {
        let source = MediaSource::youtube_watch(
            "https://m.youtube.com/watch?v=YE7VzlLtp-4&list=RDxxx&radio=1&start_radio=1&t=35#x",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            source.canonical_url().as_deref(),
            Some("https://www.youtube.com/watch?v=YE7VzlLtp-4")
        );
        assert_eq!(MediaSource::youtube_watch("BV1xx411c7mD"), Ok(None));
        for input in [
            "https://www.youtube.com/watch?v=bad",
            "https://www.youtube.com/watch?v=YE7VzlLtp-4&v=abcdefghijk",
            "https://www.youtube.com/playlist?list=xxx",
            "https://user@www.youtube.com/watch?v=YE7VzlLtp-4",
            "https://www.youtube.com:81/watch?v=YE7VzlLtp-4",
        ] {
            assert!(MediaSource::youtube_watch(input).is_err(), "{input}");
        }
        assert_eq!(
            MediaSource::youtube_watch("https://www.youtube.com.evil.invalid/watch?v=YE7VzlLtp-4"),
            Ok(None)
        );
    }
}

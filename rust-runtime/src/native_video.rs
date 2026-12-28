// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Shared desktop/native metadata I/O and adaptation to the canonical Rust page-binding
//! policy. No downloader subprocess, Python rule mirror, or client-supplied
//! arbitrary network destination is fetched. Short-link hops are allowlisted.
use crate::app_state::{ContentCheck, PlaylistItem};
use crate::bilibili_service::BilibiliHttpClient;
use bilikara_rust::content_gate::{self, Block, VideoFacts};
use bilikara_rust::{
    AudioBindingMode, AudioBindingRequest, AudioBindingResult, AudioPageDescriptor,
    DefaultAudioTrack, decide_audio_binding,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::OnceLock;

// Match the existing desktop BILIBILI_HEADERS web profile. Some media CDN
// nodes reject abbreviated product UAs even when the metadata API accepts them.
// Metadata, QR login and every native media candidate share this value.
pub(crate) const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (X11; Linux x86_64) ",
    "AppleWebKit/537.36 (KHTML, like Gecko) ",
    "Chrome/123.0.0.0 Safari/537.36"
);
// Keep native metadata on the same current API as the desktop Host adapter.
pub(crate) const VIEW_ENDPOINT: &str = "https://api.bilibili.com/x/web-interface/wbi/view";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeVideoRequest {
    #[serde(skip)]
    pub default_audio_track: DefaultAudioTrack,
    pub url: String,
    #[serde(default)]
    pub selected_video_page: Option<i64>,
    #[serde(default)]
    pub selected_audio_pages: Option<Vec<i64>>,
}

/// Desktop transport options are host-supplied, never a public endpoint override.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VideoServiceRequest {
    #[serde(default)]
    pub default_audio_track: DefaultAudioTrack,
    pub operation: VideoOperation,
    pub url: String,
    #[serde(default, deserialize_with = "selected_video_integer")]
    pub selected_video_page: Option<i64>,
    #[serde(default)]
    pub selected_audio_pages: Value,
    #[serde(default)]
    pub cookie: String,
    pub user_agent: String,
    pub referer: String,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoOperation {
    Item,
    Owner,
    Reference,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NativeVideoError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub official_url: Option<Box<str>>,
    #[serde(skip)]
    pub missing_bvid: Option<String>,
}
impl NativeVideoError {
    fn invalid(message: &str) -> Self {
        Self {
            code: "invalid_video".into(),
            message: message.into(),
            binding: None,
            missing_bvid: None,
            official_url: None,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct VideoServiceError {
    pub kind: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_code: Option<i64>,
}
impl From<NativeVideoError> for VideoServiceError {
    fn from(e: NativeVideoError) -> Self {
        Self {
            kind: e.code,
            message: e.message,
            binding: e.binding,
            status_code: None,
            api_code: None,
        }
    }
}
impl From<crate::bilibili_service::BilibiliServiceError> for VideoServiceError {
    fn from(e: crate::bilibili_service::BilibiliServiceError) -> Self {
        Self {
            kind: e.kind,
            message: e.message,
            binding: None,
            status_code: e.status_code,
            api_code: e.api_code,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct Page {
    page: i64,
    cid: i64,
    duration: i64,
    part: String,
}
#[derive(Debug)]
struct View {
    aid: i64,
    bvid: String,
    title: String,
    pic: String,
    pages: Vec<Page>,
    owner: Owner,
}
#[derive(Debug, Default)]
struct Owner {
    mid: i64,
    name: String,
}
#[derive(Debug, Serialize)]
struct VideoReference {
    original_url: String,
    resolved_url: String,
    bvid: String,
    aid: i64,
    page: i64,
}

fn selected_video_integer<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<i64>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    integer(&value)
        .map(Some)
        .ok_or_else(|| serde::de::Error::custom("invalid selected video page"))
}

fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n.as_i64().or_else(|| {
            n.as_f64()
                .filter(|v| v.is_finite() && *v >= i64::MIN as f64 && *v < i64::MAX as f64)
                .map(|v| v as i64)
        }),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}
fn text(value: &Value) -> String {
    value.as_str().unwrap_or("").to_owned()
}
fn owner(data: &Value) -> Owner {
    Owner {
        mid: integer(&data["owner"]["mid"]).unwrap_or(0),
        name: text(&data["owner"]["name"]).trim().to_owned(),
    }
}
fn owner_url(mid: i64) -> String {
    if mid != 0 {
        format!("https://space.bilibili.com/{mid}")
    } else {
        String::new()
    }
}
pub(crate) fn flag(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(v) => Some(*v),
        Value::Number(n) => match n.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        Value::String(s) => match s.as_str() {
            "1" | "true" => Some(true),
            "0" | "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn restriction(data: &Value) -> Result<(), Block> {
    let rights = &data["rights"];
    let marked = |name: &str| flag(&data[name]) == Some(true) || flag(&rights[name]) == Some(true);
    let redirect = data["redirect_url"].as_str().unwrap_or_default();
    // Most submissions have no redirect. Only an official destination can
    // identify a series or a course, never a matching path on another site.
    let url = (!redirect.is_empty())
        .then(|| {
            url::Url::parse("https://www.bilibili.com/")
                .unwrap()
                .join(redirect)
                .ok()
        })
        .flatten()
        .filter(|url| {
            matches!(url.scheme(), "http" | "https")
                && matches!(
                    url.host_str(),
                    Some("www.bilibili.com" | "bilibili.com" | "m.bilibili.com")
                )
        });
    content_gate::metadata(VideoFacts {
        redirect_path: url.as_ref().map_or("", url::Url::path),
        lesson: marked("is_lesson_video"),
        supporters: marked("is_upower_exclusive") || marked("is_charging_arc"),
        paid: ["pay", "ugc_pay", "arc_pay"].into_iter().any(marked),
        vip: ["is_vip_only", "vip_only", "is_vip_exclusive"]
            .into_iter()
            .any(marked),
        preview: ["is_preview", "isPreview", "is_trial", "isTrial"]
            .into_iter()
            .any(marked),
    })
}

pub(crate) fn official_video(bvid: &str, aid: i64) -> String {
    let id = if bvid.starts_with("BV") && bvid.bytes().all(|b| b.is_ascii_alphanumeric()) {
        bvid.to_owned()
    } else {
        format!("av{aid}")
    };
    format!("https://www.bilibili.com/video/{id}")
}

pub(crate) fn check_metadata(data: &Value) -> ContentCheck {
    let code = restriction(data).err().map(|b| b.code().to_owned());
    #[cfg(feature = "native-host")]
    if let Some(reason) = &code {
        let _ = crate::app_state::native_session::with_app(|app| {
            crate::native_host::content::remember(app, &text(&data["bvid"]), reason);
            Ok(())
        });
    }
    #[cfg(feature = "native-host")]
    if flag(&data["is_chargeable_season"]) == Some(true) {
        let _ = crate::app_state::native_session::with_app(|app| {
            app.native_diagnostic(
                &json!({"event":"content-field-observed","phase":"metadata","kind":"is_chargeable_season"}),
                crate::native_host::now(),
            );
            Ok(())
        });
    }
    #[cfg(feature = "native-host")]
    if flag(&data["is_upower_exclusive"]).is_none() || flag(&data["rights"]["pay"]).is_none() {
        let _ = crate::app_state::native_session::with_app(|app| {
            app.native_diagnostic(
                &json!({"event":"content-fields-missing","phase":"metadata"}),
                crate::native_host::now(),
            );
            Ok(())
        });
    }
    ContentCheck {
        checked: true,
        interactive: flag(&data["rights"]["is_stein_gate"]) == Some(true),
        code,
        official_url: official_video(
            &text(&data["bvid"]),
            integer(&data["aid"]).unwrap_or_default(),
        ),
    }
}

#[cfg(feature = "native-host")]
pub(crate) fn lookup_check(
    bvid: &str,
    aid: i64,
    cookie: &str,
) -> Result<ContentCheck, NativeVideoError> {
    let client =
        BilibiliHttpClient::for_video(cookie, USER_AGENT, "https://www.bilibili.com/", 5000)
            .map_err(network_error)?;
    lookup_check_with(bvid, aid, |url| {
        client.get_video_json(url).map_err(network_error)
    })
}

#[cfg(feature = "native-host")]
fn lookup_check_with(
    bvid: &str,
    aid: i64,
    fetch: impl FnOnce(&str) -> Result<Value, NativeVideoError>,
) -> Result<ContentCheck, NativeVideoError> {
    let url = if !bvid.is_empty() {
        format!(
            "{VIEW_ENDPOINT}?bvid={}",
            url::form_urlencoded::byte_serialize(bvid.as_bytes()).collect::<String>()
        )
    } else if aid > 0 {
        format!("{VIEW_ENDPOINT}?aid={aid}")
    } else {
        return Err(NativeVideoError::invalid("视频编号缺失"));
    };
    let payload = fetch(&url)?;
    if payload["data"].get("v_voucher").is_some() {
        return Err(NativeVideoError {
            code: "risk_control".into(),
            ..NativeVideoError::invalid("B 站暂时限制请求，请稍后重试")
        });
    }
    let matches = if bvid.is_empty() {
        integer(&payload["data"]["aid"]) == Some(aid)
    } else {
        payload["data"]["bvid"] == bvid
    };
    if payload["code"] != 0 || !matches {
        return Err(NativeVideoError::invalid("视频信息不完整"));
    }
    Ok(check_metadata(&payload["data"]))
}

fn parse_view(data: &Value) -> Result<View, NativeVideoError> {
    let invalid = || NativeVideoError::invalid("B 站视频信息不完整");
    let aid = integer(&data["aid"])
        .filter(|v| *v > 0)
        .ok_or_else(invalid)?;
    let bvid = data["bvid"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(invalid)?
        .to_owned();
    let mut pages = Vec::new();
    for (index, raw) in data["pages"].as_array().into_iter().flatten().enumerate() {
        if !raw.is_object() {
            continue;
        }
        let cid = integer(&raw["cid"]).unwrap_or(0);
        if cid <= 0 {
            continue;
        }
        let page = integer(&raw["page"])
            .filter(|v| *v != 0)
            .unwrap_or(index as i64 + 1);
        let part = text(&raw["part"]).trim().to_owned();
        pages.push(Page {
            page,
            cid,
            duration: integer(&raw["duration"]).unwrap_or(0),
            part: if part.is_empty() {
                format!("P{page}")
            } else {
                part
            },
        });
    }
    if pages.iter().any(|p| p.duration >= 10) {
        pages.retain(|p| p.duration >= 10);
    }
    Ok(View {
        aid,
        bvid,
        title: text(&data["title"]).trim().to_owned(),
        pic: text(&data["pic"]),
        pages,
        owner: owner(data),
    })
}

// Share sheets prepend a title and may append prose without a space. Extract
// the supported link before resolving short URLs; never fetch the surrounding text.
fn video_share_reference(input: &str) -> &str {
    static LINK: OnceLock<regex::Regex> = OnceLock::new();
    let input = input.trim();
    let pattern = LINK.get_or_init(|| {
        regex::Regex::new(r#"(?i)https?://[^\s【】《》「」『』<>"，。！？；（）]+"#).unwrap()
    });
    for link in pattern.find_iter(input) {
        let candidate = link
            .as_str()
            .trim_end_matches([')', ']', ',', '.', ';', '!']);
        if let Ok(url) = url::Url::parse(candidate)
            && matches!(
                url.host_str(),
                Some(
                    "bilibili.com"
                        | "www.bilibili.com"
                        | "m.bilibili.com"
                        | "b23.tv"
                        | "bili2233.cn"
                )
            )
        {
            return candidate;
        }
    }
    input
}

// 去除语言路径，如 https://www.bilibili.com/zh-Hans/video/BV17x411w7KC
fn strip_language_path(url: String) -> String {
    static LANGUAGE: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = LANGUAGE.get_or_init(|| {
        regex::Regex::new(r"^(https://www\.bilibili\.com)/[a-z]{2}(?:-[A-Za-z]{2,4})?(/)").unwrap()
    });
    match pattern.replace(&url, "$1$2") {
        std::borrow::Cow::Owned(stripped) => stripped,
        std::borrow::Cow::Borrowed(_) => url,
    }
}

fn desktop_reference(
    input: &str,
    client: &BilibiliHttpClient,
) -> Result<VideoReference, VideoServiceError> {
    resolve_reference(input, |url| client.resolve_video_short_url(url))
}

fn resolve_reference(
    input: &str,
    short: impl FnOnce(&str) -> Result<String, crate::bilibili_service::BilibiliServiceError>,
) -> Result<VideoReference, VideoServiceError> {
    static BARE: OnceLock<regex::Regex> = OnceLock::new();
    static PATH: OnceLock<regex::Regex> = OnceLock::new();
    let input = video_share_reference(input);
    if input.is_empty() {
        return Err(NativeVideoError::invalid("请输入 B 站视频链接").into());
    }
    let bare = BARE.get_or_init(|| regex::Regex::new(r"(?i)^(BV[0-9A-Za-z]+|av[0-9]+)$").unwrap());
    let original_url = if bare.is_match(input) {
        format!("https://www.bilibili.com/video/{input}")
    } else if !input.starts_with("http://") && !input.starts_with("https://") {
        format!("https://{input}")
    } else {
        input.to_owned()
    };
    let original_url = strip_language_path(original_url);
    let invalid = || NativeVideoError::invalid("当前仅支持普通 B 站视频 URL 或 BV/av 号");
    let parsed = url::Url::parse(&original_url).map_err(|_| invalid())?;
    let resolved_url =
        if matches!(parsed.host_str(), Some("b23.tv" | "bili2233.cn")) && parsed.port().is_none() {
            strip_language_path(short(&original_url)?)
        } else {
            original_url.clone()
        };
    let parsed = url::Url::parse(&resolved_url).map_err(|_| invalid())?;
    if matches!(
        parsed.host_str(),
        Some("www.bilibili.com" | "bilibili.com" | "m.bilibili.com")
    ) && let Err(block) = content_gate::metadata(VideoFacts {
        redirect_path: parsed.path(),
        ..Default::default()
    }) {
        return Err(VideoServiceError {
            kind: block.code().into(),
            message: format!("https://www.bilibili.com{}", parsed.path()),
            binding: None,
            status_code: None,
            api_code: None,
        });
    }
    let pattern =
        PATH.get_or_init(|| regex::Regex::new(r"(?i)/video/(BV[0-9A-Za-z]+|av[0-9]+)").unwrap());
    let captures = pattern.captures(parsed.path()).ok_or_else(invalid)?;
    let vid = &captures[1];
    let page = parsed
        .query_pairs()
        .find(|(k, v)| k == "p" && !v.is_empty())
        .map(|(_, v)| v.trim().parse::<i64>())
        .transpose()
        .map_err(|_| NativeVideoError::invalid("视频分P参数无效"))?
        .unwrap_or(1)
        .max(1);
    let (bvid, aid) = if vid[..2].eq_ignore_ascii_case("bv") {
        (vid.to_owned(), 0)
    } else {
        (String::new(), vid[2..].parse().map_err(|_| invalid())?)
    };
    Ok(VideoReference {
        original_url,
        resolved_url,
        bvid,
        aid,
        page,
    })
}

pub fn execute_video(request: &VideoServiceRequest) -> Result<Value, VideoServiceError> {
    let client = BilibiliHttpClient::for_video(
        &request.cookie,
        &request.user_agent,
        &request.referer,
        request.timeout_ms,
    )?;
    let reference = desktop_reference(&request.url, &client)?;
    execute_with_reference(request, reference, &client, |client, url| {
        client.get_video_json(url)
    })
}

fn execute_with_reference(
    request: &VideoServiceRequest,
    reference: VideoReference,
    client: &BilibiliHttpClient,
    fetch: impl FnOnce(
        &BilibiliHttpClient,
        &str,
    ) -> Result<Value, crate::bilibili_service::BilibiliServiceError>,
) -> Result<Value, VideoServiceError> {
    if matches!(request.operation, VideoOperation::Reference) {
        return Ok(json!(reference));
    }
    let query = if reference.bvid.is_empty() {
        format!("aid={}", reference.aid)
    } else {
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("bvid", &reference.bvid)
            .finish()
    };
    let payload = fetch(client, &format!("{VIEW_ENDPOINT}?{query}"))?;
    if payload.get("code").and_then(Value::as_i64) != Some(0) || !payload["data"].is_object() {
        return Err(NativeVideoError::invalid("B 站接口响应格式异常").into());
    }
    let data = &payload["data"];
    if matches!(request.operation, VideoOperation::Owner) {
        let owner = owner(data);
        return Ok(
            json!({"owner_mid":owner.mid,"owner_name":owner.name,"owner_url":owner_url(owner.mid)}),
        );
    }
    let view = parse_view(data)?;
    let mut id = [0_u8; 6];
    getrandom::fill(&mut id)
        .map_err(|_| NativeVideoError::invalid("设备无法生成安全的点歌标识"))?;
    Ok(json!(assemble(
        request,
        &reference,
        view,
        id.iter().map(|b| format!("{b:02x}")).collect()
    )?))
}

fn reference(input: &str) -> Result<(String, i64), NativeVideoError> {
    static REFERENCE: OnceLock<regex::Regex> = OnceLock::new();
    if input.len() > 4096 {
        return Err(NativeVideoError::invalid("视频链接过长"));
    }
    let pattern = REFERENCE.get_or_init(|| {
        regex::Regex::new(r"(?i)\b(BV[0-9A-Za-z]{10}|av[1-9][0-9]{0,15})\b")
            .expect("reference pattern")
    });
    let identifier = pattern
        .find(input)
        .ok_or_else(|| {
            NativeVideoError::invalid(
                "请输入 BV 号、av 号或包含 BV/av 的完整视频链接；请检查视频号或链接",
            )
        })?
        .as_str();
    let query = if identifier[..2].eq_ignore_ascii_case("bv") {
        format!("bvid=BV{}", &identifier[2..])
    } else {
        format!("aid={}", &identifier[2..])
    };
    // Share text may join the title and URL without any intervening whitespace.
    // Stop at prose punctuation without swallowing a valid query or fragment.
    let link = input
        .find("https://")
        .or_else(|| input.find("http://"))
        .map(|start| {
            input[start..]
                .split(|c: char| c.is_whitespace() || "】》」』\"<>，。".contains(c))
                .next()
                .unwrap_or_default()
        })
        .unwrap_or(input.trim());
    let page = url::Url::parse(link)
        .ok()
        .and_then(|url| {
            url.query_pairs()
                .find(|(key, _)| key == "p")
                .and_then(|(_, value)| value.parse::<i64>().ok())
        })
        .unwrap_or(1)
        .max(1);
    Ok((query, page))
}

#[cfg(test)]
thread_local! {pub(crate) static VIEW_FIXTURE: std::cell::Cell<Option<Value>> = const {std::cell::Cell::new(None)};}

pub fn fetch_native_video(
    request: &NativeVideoRequest,
    cookie: &str,
) -> Result<PlaylistItem, NativeVideoError> {
    match bilikara_rust::media_source::MediaSource::youtube_input(&request.url) {
        Ok(Some(bilikara_rust::media_source::MediaSource::YouTube { video_id })) => {
            if request.selected_video_page.is_some_and(|p| p != 1)
                || request
                    .selected_audio_pages
                    .as_ref()
                    .is_some_and(|pages| !pages.is_empty() && pages.as_slice() != [1])
            {
                return Err(NativeVideoError::invalid(
                    "YouTube videos have one video/audio selection",
                ));
            }
            return youtube_item(crate::youtube::metadata(&video_id).map_err(|e| {
                NativeVideoError {
                    code: e.code.into(),
                    message: e.message.into(),
                    binding: None,
                    missing_bvid: None,
                    official_url: Block::from_code(e.code).map(|_| {
                        format!("https://www.youtube.com/watch?v={video_id}").into_boxed_str()
                    }),
                }
            })?);
        }
        Err(message) => return Err(NativeVideoError::invalid(message)),
        _ => {}
    }
    let mut aid = None;
    let mut result = fetch_native_video_with(request, cookie, |client, url| {
        #[cfg(test)]
        if let Some(response) = VIEW_FIXTURE.take() {
            return Ok(response);
        }
        let response = client.get_video_json(url)?;
        aid = response["data"]["aid"].as_u64();
        Ok(response)
    });
    if let Err(error) = &mut result
        && let Some(binding) = &mut error.binding
        && let Some(avid) = aid
    {
        annotate_audio_sources(
            binding,
            || crate::media_routing::durl_companion().is_some(),
            |cid| {
                crate::bilibili_service::fetch_dash_playurl(
                    &crate::bilibili_service::BilibiliDashRequest {
                        schema_version: 1,
                        bvid: String::new(),
                        avid,
                        cid,
                        qn: 127,
                        fnval: 4048,
                        cookie: cookie.to_owned(),
                        user_agent: USER_AGENT.into(),
                        referer: "https://www.bilibili.com/".into(),
                        timeout_ms: 1200,
                    },
                )
                .ok()
            },
        );
    }
    result
}

// Manual picker only. Never fan out over a whole anthology or fail a request
// because a preview timed out. The cache resolver always takes a fresh decision.
fn annotate_audio_sources(
    binding: &mut Value,
    can_extract: impl Fn() -> bool,
    mut lookup: impl FnMut(u64) -> Option<crate::bilibili_service::BilibiliDashResult>,
) {
    let Some(pages) = binding["pages"].as_array_mut() else {
        return;
    };
    let start = std::time::Instant::now();
    let available = OnceLock::new();
    for (index, page) in pages.iter_mut().enumerate() {
        page["audio_source"] = json!("unknown");
        if index >= 4 || start.elapsed().as_millis() >= 1800 {
            continue;
        }
        let Some(dash) = page["cid"].as_u64().and_then(&mut lookup) else {
            continue;
        };
        if !crate::cache_runtime::durl::needs_extraction(&dash, crate::ExpectedMediaKind::Audio) {
            page["audio_source"] = json!("dash");
        } else if dash.durl.is_some() {
            page["audio_source"] = json!(if *available.get_or_init(&can_extract) {
                "durl"
            } else {
                "unavailable"
            });
        }
    }
}

fn youtube_item(metadata: crate::youtube::Metadata) -> Result<PlaylistItem, NativeVideoError> {
    let mut bytes = [0_u8; 6];
    getrandom::fill(&mut bytes)
        .map_err(|_| NativeVideoError::invalid("Cannot generate request identity"))?;
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let url = metadata
        .source
        .canonical_url()
        .ok_or_else(|| NativeVideoError::invalid("Invalid YouTube identity"))?;
    // Empty BV/zero AID/CID mean not applicable, never fabricated Bilibili IDs.
    // Page 1 is only the shared player's single-track slot, not a YouTube part.
    serde_json::from_value(json!({
        "media_source":metadata.source,"id":id,"original_url":url,"resolved_url":url,
        "bvid":"","aid":0,"cid":0,"page":1,"video_page":1,
        "title":metadata.title,"display_title":metadata.title,"part_title":"",
        "cover_url":metadata.cover_url,"embed_url":"","owner_name":metadata.author,
        "selected_pages":[1],"selected_cids":[0],"selected_durations":[metadata.duration],"selected_parts":["Audio"],
        "available_pages":[1],"available_cids":[0],"available_durations":[metadata.duration],"available_parts":["Audio"],
        "selected_audio_variant_id":crate::cache_runtime::variant_id(1,"Audio",0)
    })).map_err(|_| NativeVideoError::invalid("Cannot adapt YouTube metadata"))
}

fn fetch_native_video_with(
    request: &NativeVideoRequest,
    cookie: &str,
    fetch: impl FnOnce(
        &BilibiliHttpClient,
        &str,
    ) -> Result<Value, crate::bilibili_service::BilibiliServiceError>,
) -> Result<PlaylistItem, NativeVideoError> {
    let shared = VideoServiceRequest {
        default_audio_track: request.default_audio_track,
        operation: VideoOperation::Item,
        url: request.url.clone(),
        selected_video_page: request.selected_video_page,
        selected_audio_pages: json!(request.selected_audio_pages),
        cookie: cookie.into(),
        user_agent: USER_AGENT.into(),
        referer: "https://www.bilibili.com/".into(),
        timeout_ms: 15_000,
    };
    let mut resolved_bvid = String::new();
    let mut check = ContentCheck::default();
    let result = (|| {
        let client = BilibiliHttpClient::for_video(cookie, USER_AGENT, &shared.referer, 15_000)?;
        // Preserve the native caller's accepted pasted identifiers; all ordinary
        // desktop forms and allowlisted short links use the shared resolver.
        let resolved = match desktop_reference(&request.url, &client) {
            Ok(r) => r,
            Err(e) if e.kind == "invalid_video" => {
                let (query, page) = reference(&request.url)?;
                let mut r = desktop_reference(
                    &format!(
                        "https://www.bilibili.com/video/{}?p={page}",
                        if query.starts_with("bvid=") {
                            query.trim_start_matches("bvid=").to_owned()
                        } else {
                            format!("av{}", query.trim_start_matches("aid="))
                        }
                    ),
                    &client,
                )?;
                r.original_url = request.url.clone();
                r
            }
            Err(e) => return Err(e),
        };
        resolved_bvid.clone_from(&resolved.bvid);
        execute_with_reference(&shared, resolved, &client, |client, url| {
            let payload = fetch(client, url)?;
            if payload["code"] == 0 && payload["data"].is_object() {
                check = check_metadata(&payload["data"]);
                if let Some(code) = &check.code {
                    return Err(crate::bilibili_service::BilibiliServiceError {
                        kind: code.clone(),
                        message: code.clone(),
                        status_code: None,
                        api_code: None,
                    });
                }
            }
            Ok(payload)
        })
    })();
    match result {
        Ok(value) => {
            let mut item: PlaylistItem = serde_json::from_value(value)
                .map_err(|_| NativeVideoError::invalid("B 站视频信息不完整"))?;
            item.content = Some(check);
            item.original_url = request.url.clone();
            item.cover_url = item.cover_url.replace("http://", "https://");
            item.cache_message = "等待缓存队列".into();
            Ok(item)
        }
        Err(e) if Block::from_code(&e.kind).is_some() => Err(NativeVideoError {
            message: e.kind.clone(),
            code: e.kind,
            binding: None,
            missing_bvid: None,
            official_url: Some(if check.official_url.is_empty() {
                e.message.into_boxed_str()
            } else {
                check.official_url.into_boxed_str()
            }),
        }),
        Err(e)
            if e.status_code.is_some()
                || e.api_code.is_some()
                || e.kind != "invalid_video" && e.kind != "manual_binding_required" =>
        {
            let missing = e.api_code == Some(-404) && !resolved_bvid.is_empty();
            let mut error = network_error(crate::bilibili_service::BilibiliServiceError {
                kind: e.kind,
                message: e.message,
                status_code: e.status_code,
                api_code: e.api_code,
            });
            error.missing_bvid = missing.then_some(resolved_bvid);
            Err(error)
        }
        Err(e) => Err(NativeVideoError {
            code: e.kind,
            message: e.message,
            binding: e.binding,
            missing_bvid: None,
            official_url: None,
        }),
    }
}

pub(crate) fn network_error(
    error: crate::bilibili_service::BilibiliServiceError,
) -> NativeVideoError {
    // Do not expose response bodies, request URLs or cookies to other devices.
    let message = match error.api_code {
        Some(-101) => "B 站登录已失效，请在 Host 重新登录".to_owned(),
        Some(-404 | 62002) => "视频不存在或不可访问".to_owned(),
        Some(-352 | -412 | 412) => "B 站暂时限制请求，请稍后重试".to_owned(),
        Some(code) => format!("B 站返回错误（{code}）"),
        None => match error.status_code {
            Some(412 | 429) => "B 站暂时限制请求，请稍后重试（HTTP 412/429）".to_owned(),
            Some(status) => format!("获取视频信息失败（HTTP {status}），请稍后重试"),
            None => format!("无法获取视频信息（{}），请检查网络", error.kind),
        },
    };
    NativeVideoError {
        code: if matches!(error.status_code, Some(412 | 429)) {
            "risk_control".into()
        } else {
            error.kind
        },
        message,
        binding: None,
        missing_bvid: None,
        official_url: None,
    }
}

fn assemble(
    request: &VideoServiceRequest,
    reference: &VideoReference,
    view: View,
    id: String,
) -> Result<PlaylistItem, NativeVideoError> {
    let mut seen = HashSet::new();
    if view.pages.is_empty() {
        return Err(NativeVideoError::invalid("视频没有可播放的分 P 信息"));
    }
    if view
        .pages
        .iter()
        .any(|p| p.page <= 0 || p.cid <= 0 || !seen.insert(p.page))
    {
        return Err(NativeVideoError::invalid("B 站分 P 信息无效"));
    }
    let preferred = reference.page.min(view.pages.len() as i64);
    let AudioBindingResult::Decided(decision) = decide_audio_binding(&AudioBindingRequest {
        tolerance_seconds: 3,
        pages: view
            .pages
            .iter()
            .enumerate()
            .map(|(index, p)| AudioPageDescriptor {
                original_index: index,
                page: p.page,
                duration: p.duration,
                part: p.part.clone(),
            })
            .collect(),
    })
    .map_err(|_| NativeVideoError::invalid("分 P 绑定规则无法执行"))?
    else {
        return Err(NativeVideoError::invalid("视频没有可播放的分 P 信息"));
    };
    let manual = decision.mode == AudioBindingMode::ManualRequired;
    let raw_audio = request.selected_audio_pages.as_array();
    if manual && request.selected_video_page.is_none() && raw_audio.is_none_or(Vec::is_empty) {
        return Err(NativeVideoError {
            code: "manual_binding_required".into(),
            missing_bvid: None,
            official_url: None,
            message: "该视频包含多个分P，请先选择视频和音频绑定关系".into(),
            binding: Some(
                json!({"title":view.title,"preferred_page":preferred,"pages":view.pages}),
            ),
        });
    }
    let mut distinct = HashSet::new();
    let normalized: Vec<i64> = raw_audio
        .into_iter()
        .flatten()
        .filter_map(integer)
        .filter(|p| *p > 0 && distinct.insert(*p))
        .collect();
    let (video_page, selected) = if manual {
        let initial_video = request
            .selected_video_page
            .filter(|p| *p != 0)
            .unwrap_or(preferred);
        if !seen.contains(&initial_video) {
            return Err(NativeVideoError::invalid("选择的视频分P无效"));
        }
        let selected = if normalized.is_empty() {
            vec![initial_video]
        } else {
            normalized
        };
        if selected.iter().any(|p| !seen.contains(p)) {
            return Err(NativeVideoError::invalid("选择的音频分P无效"));
        }
        (
            request
                .selected_video_page
                .filter(|p| *p != 0)
                .unwrap_or(selected[0]),
            selected,
        )
    } else {
        if request.selected_video_page.is_some() || !normalized.is_empty() {
            return Err(NativeVideoError::invalid("当前视频不需要手动绑定分P"));
        }
        let selected: Vec<_> = decision
            .selected_indices
            .iter()
            .map(|&i| view.pages[i].page)
            .collect();
        if selected.is_empty() {
            return Err(NativeVideoError::invalid("至少需要选择一个音频分P"));
        }
        let video = decision
            .automatic_video_index
            .map(|i| view.pages[i].page)
            .unwrap_or_else(|| {
                if selected.contains(&preferred) {
                    preferred
                } else {
                    selected[0]
                }
            });
        (video, selected)
    };
    let selected: Vec<_> = selected
        .iter()
        .map(|n| {
            view.pages
                .iter()
                .find(|p| p.page == *n)
                .expect("validated audio page")
        })
        .collect();
    let video = view
        .pages
        .iter()
        .find(|p| p.page == video_page)
        .ok_or_else(|| NativeVideoError::invalid("选择的视频分P无效"))?;
    let audio_page = decision
        .preferred_audio_index(request.default_audio_track)
        .map(|index| view.pages[index].page)
        .unwrap_or(video_page);
    let default_index = selected
        .iter()
        .position(|p| p.page == audio_page)
        .unwrap_or(0);
    let default_audio = selected[default_index];
    // Replace only the query, as the desktop contract does. Url serialization
    // would also rewrite host casing, explicit ports and literal Unicode paths.
    let (before_fragment, fragment) = reference.resolved_url.split_once('#').map_or(
        (reference.resolved_url.as_str(), None),
        |(base, fragment)| (base, Some(fragment)),
    );
    let (base, query) = before_fragment
        .split_once('?')
        .unwrap_or((before_fragment, ""));
    let pairs = url::form_urlencoded::parse(query.as_bytes()).filter(|(key, _)| key != "p");
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .append_pair("p", &video_page.to_string())
        .finish()
        // Python's desktop urlencode uses RFC3986's unreserved tilde; HTML
        // form encoding instead leaves asterisk unescaped.
        .replace("%7E", "~")
        .replace('*', "%2A");
    let resolved = format!(
        "{base}?{query}{}",
        fragment
            .filter(|f| !f.is_empty())
            .map(|f| format!("#{f}"))
            .unwrap_or_default()
    );
    let embed_url = format!(
        "https://player.bilibili.com/player.html?{}",
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs([
                ("aid", view.aid.to_string()),
                ("bvid", view.bvid.clone()),
                ("cid", video.cid.to_string()),
                ("page", video_page.to_string()),
                ("high_quality", "1".into()),
                ("danmaku", "0".into()),
                ("autoplay", "1".into()),
                ("isOutside", "true".into())
            ])
            .finish()
    );
    Ok(PlaylistItem {
        content: None,
        media_source: Default::default(),
        id,
        original_url: reference.original_url.clone(),
        resolved_url: resolved,
        bvid: view.bvid,
        aid: view.aid,
        cid: video.cid,
        page: video_page,
        title: view.title.clone(),
        part_title: video.part.clone(),
        display_title: format!("{} - {}", view.title, video.part),
        cover_url: view.pic,
        embed_url,
        selected_pages: selected.iter().map(|p| p.page).collect(),
        selected_cids: selected.iter().map(|p| p.cid).collect(),
        selected_durations: selected.iter().map(|p| p.duration).collect(),
        selected_parts: selected.iter().map(|p| p.part.clone()).collect(),
        available_pages: view.pages.iter().map(|p| p.page).collect(),
        available_cids: view.pages.iter().map(|p| p.cid).collect(),
        available_durations: view.pages.iter().map(|p| p.duration).collect(),
        available_parts: view.pages.iter().map(|p| p.part.clone()).collect(),
        audio_variants: Vec::new(),
        selected_audio_variant_id: crate::cache_runtime::variant_id(
            default_audio.page as u32,
            &default_audio.part,
            default_index,
        ),
        video_page,
        manual_selection: manual,
        owner_mid: view.owner.mid,
        owner_name: view.owner.name,
        owner_url: owner_url(view.owner.mid),
        requester_name: String::new(),
        requester_user_id: None,
        queue_slot_type: "cycle".into(),
        cache_status: "pending".into(),
        cache_progress: 0.0,
        cache_activity_at: 0.0,
        cache_download_current_bytes: 0,
        cache_download_total_bytes: 0,
        cache_download_tracks: Vec::new(),
        cache_message: "等待缓存".into(),
        video_relative_path: String::new(),
        video_media_url: String::new(),
        item_incarnation_id: String::new(),
        artifact_set_id: String::new(),
        artifact_relative_directory: String::new(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn youtube_metadata_uses_real_source_identity_and_existing_single_track_contract() {
        let item = youtube_item(crate::youtube::Metadata {
            source: bilikara_rust::media_source::MediaSource::YouTube {
                video_id: "YE7VzlLtp-4".into(),
            },
            title: "A song".into(),
            author: "A channel".into(),
            duration: 123,
            cover_url: "https://i.ytimg.com/vi/YE7VzlLtp-4/hqdefault.jpg".into(),
        })
        .unwrap();
        assert_eq!(
            item.original_url,
            "https://www.youtube.com/watch?v=YE7VzlLtp-4"
        );
        assert_eq!(item.resolved_url, item.original_url);
        assert!(item.bvid.is_empty());
        assert_eq!((item.aid, item.cid, item.owner_mid), (0, 0, 0));
        assert!(item.embed_url.is_empty());
        assert!(item.owner_url.is_empty());
        assert_eq!(item.selected_pages, [1]);
        assert_eq!(item.available_durations, [123]);
        let mut app = crate::AppState::default();
        let initialized = app.execute(crate::AppStateRequest::Initialize {
            schema_version:1, state: serde_json::from_value(json!({"session_users":["Alice"],"session_started_at":1.0,"session_played_file":"test.json","updated_at":1.0})).unwrap(),
        });
        assert!(initialized.error().is_none());
        let result = app.execute(crate::AppStateRequest::AddItem {
            requester_user_id: None,

            schema_version: 1,
            item: item.clone(),
            position: "tail".into(),
            requester_name: "Alice".into(),
            reset_av_delay: true,
            allow_repeat: false,
            now: 2.0,
        });
        assert!(result.error().is_none(), "{:?}", result.error());
        let snapshot = result.snapshot().unwrap();
        assert_eq!(
            snapshot.current_item.as_ref().unwrap().media_source,
            item.media_source
        );
    }
    #[test]
    fn native_caller_uses_shared_network_parse_and_desktop_binding_contract() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/view", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut byte = [0];
            while !bytes.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).unwrap();
                bytes.push(byte[0]);
            }
            let request = String::from_utf8(bytes).unwrap().to_lowercase();
            assert!(request.contains("cookie: sessdata=synthetic"));
            let payload = json!({"code":0,"data":{
                "aid":123,"bvid":"BV1xx411c7mD","title":" 歌曲 ","pic":"http://example.invalid/pic",
                "owner":{"mid":42,"name":" UP "},
                "pages":[{"cid":1,"duration":3,"part":"intro"},{"cid":2,"duration":123,"part":" K İ "}]
            }}).to_string();
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            )
            .unwrap();
        });
        let request = NativeVideoRequest {
            url: "pasted BV1xx411c7mD-extra".into(),
            ..Default::default()
        };
        let item = fetch_native_video_with(&request, "SESSDATA=synthetic", |client, url| {
            assert_eq!(
                url,
                "https://api.bilibili.com/x/web-interface/wbi/view?bvid=BV1xx411c7mD"
            );
            client.get_video_json(&endpoint)
        })
        .unwrap();
        server.join().unwrap();
        assert_eq!(item.original_url, request.url);
        assert_eq!(item.available_pages, vec![2]);
        assert_eq!(item.video_page, 2);
        assert_eq!(item.selected_audio_variant_id, "p2_k_i");
        assert_eq!(item.owner_name, "UP");
        assert_eq!(item.cover_url, "https://example.invalid/pic");
        assert!(item.embed_url.contains("cid=2&page=2"));
        assert_eq!(item.id.len(), 12);
    }

    #[test]
    fn manual_durl_preview_keeps_urls_private_and_unknown_distinct() {
        for enabled in [true, false] {
            let mut binding = json!({"pages":[{"cid":1},{"cid":2},{"cid":3}]});
            annotate_audio_sources(
                &mut binding,
                || enabled,
                |cid| {
                    let data = match cid {
                        1 => json!({"dash":{"audio":[{"baseUrl":"https://private/dash"}]}}),
                        2 => json!({"durl":[{"url":"https://private/full.mp4"}]}),
                        _ => return None,
                    };
                    Some(
                        crate::bilibili_service::parse_playurl_payload(&json!({"data":data}))
                            .unwrap(),
                    )
                },
            );
            assert_eq!(binding["pages"][0]["audio_source"], "dash");
            assert_eq!(
                binding["pages"][1]["audio_source"],
                if enabled { "durl" } else { "unavailable" }
            );
            assert_eq!(binding["pages"][2]["audio_source"], "unknown");
            assert!(!binding.to_string().contains("private"));
        }
    }

    #[test]
    fn native_api_error_mapping_and_manual_payload_survive_shared_execution() {
        let request = NativeVideoRequest {
            url: "BV1xx411c7mD".into(),
            ..Default::default()
        };
        let error = fetch_native_video_with(&request, "", |_, _| {
            Err(crate::bilibili_service::BilibiliServiceError {
                kind: "authentication".into(),
                message: "sensitive upstream message".into(),
                api_code: Some(-101),
                status_code: None,
            })
        })
        .unwrap_err();
        assert_eq!(error.code, "authentication");
        assert!(error.message.contains("重新登录"));
        assert!(!error.message.contains("sensitive"));
        let error = fetch_native_video_with(&request, "", |_, _| {
            Ok(json!({"code":0,"data":{
                "aid":1,"bvid":"BV1xx411c7mD","title":"manual",
                "pages":[{"cid":1,"duration":100},{"cid":2,"duration":200}]
            }}))
        })
        .unwrap_err();
        assert_eq!(error.code, "manual_binding_required");
        assert_eq!(
            error.binding.unwrap(),
            json!({"title":"manual","preferred_page":1,"pages":[
                {"cid":1,"page":1,"duration":100,"part":"P1"}, {"cid":2,"page":2,"duration":200,"part":"P2"}
            ]})
        );
    }

    #[test]
    fn desktop_reference_keeps_forms_and_first_nonblank_page_without_network() {
        let client =
            BilibiliHttpClient::for_video("", USER_AGENT, "https://www.bilibili.com/", 15000)
                .unwrap();
        for (input, bvid, aid, page) in [
            ("BV1xx411c7mD", "BV1xx411c7mD", 0, 1),
            ("av123", "", 123, 1),
            (
                "www.bilibili.com/video/bv1xx411c7mD/?p=&p=3&p=4",
                "bv1xx411c7mD",
                0,
                3,
            ),
            ("http://www.bilibili.com/video/av123?p=-2#part", "", 123, 1),
            (
                "【歌曲】https://www.bilibili.com/video/BV1xx411c7mD?p=2。更多",
                "BV1xx411c7mD",
                0,
                2,
            ),
        ] {
            let r = desktop_reference(input, &client).unwrap();
            assert_eq!((r.bvid.as_str(), r.aid, r.page), (bvid, aid, page));
        }
        for (input, expected) in [
            (
                "https://www.bilibili.com/zh-Hans/video/BV17x411w7KC?p=2",
                "https://www.bilibili.com/video/BV17x411w7KC?p=2",
            ),
            (
                "www.bilibili.com/en/video/av123",
                "https://www.bilibili.com/video/av123",
            ),
            (
                "https://www.bilibili.com/video/BV17x411w7KC",
                "https://www.bilibili.com/video/BV17x411w7KC",
            ),
        ] {
            let r = desktop_reference(input, &client).unwrap();
            assert_eq!(
                (r.original_url.as_str(), r.resolved_url.as_str()),
                (expected, expected)
            );
        }
        assert!(desktop_reference("http://localhost/private", &client).is_err());
        assert!(
            desktop_reference("https://www.bilibili.com/video/av123?p=invalid", &client).is_err()
        );
    }

    #[test]
    fn share_links_keep_queries_and_ignore_unrelated_links() {
        for (input, expected) in [
            (
                "【【カラオケ】はじまりは恋 - カナデ (夏吉ゆうこ) -『KANADE』OP-哔哩哔哩】 https://b23.tv/zrTURCn",
                "https://b23.tv/zrTURCn",
            ),
            (
                "分享（https://bili2233.cn/abc?p=2）来听",
                "https://bili2233.cn/abc?p=2",
            ),
            (
                "https://example.com/info https://www.bilibili.com/video/av123?p=2&x=1#part",
                "https://www.bilibili.com/video/av123?p=2&x=1#part",
            ),
            ("【歌】https://b23.tv/abc。更多", "https://b23.tv/abc"),
            (
                " https://b23.tv.evil.invalid/abc ",
                "https://b23.tv.evil.invalid/abc",
            ),
            (" BV1xx411c7mD ", "BV1xx411c7mD"),
        ] {
            assert_eq!(video_share_reference(input), expected);
        }
    }

    #[test]
    fn pasted_share_text_keeps_page_and_only_missing_video_carries_deletion_identity() {
        for input in [
            "【Song】https://www.bilibili.com/video/BV1xx411c7mD?p=2",
            "分享https://www.bilibili.com/video/BV1xx411c7mD?p=2。更多",
            "Song https://www.bilibili.com/video/BV1xx411c7mD?p=2 https://www.bilibili.com/video/av123?p=3",
        ] {
            assert_eq!(reference(input).unwrap().1, 2, "{input}");
        }
        assert_eq!(
            reference("【Song】 https://www.bilibili.com/video/BV1xx411c7mD?p=2")
                .unwrap()
                .1,
            2
        );
        let request = NativeVideoRequest {
            url: "BV1xx411c7mD".into(),
            ..Default::default()
        };
        for code in [-404, -101, -412, 62002] {
            let failure = fetch_native_video_with(&request, "", |_, _| {
                Err(crate::bilibili_service::BilibiliServiceError {
                    kind: "api".into(),
                    message: "fixture".into(),
                    status_code: None,
                    api_code: Some(code),
                })
            })
            .unwrap_err();
            assert_eq!(
                failure.missing_bvid.as_deref(),
                (code == -404).then_some("BV1xx411c7mD")
            );
            assert!(
                !serde_json::to_string(&failure)
                    .unwrap()
                    .contains("missing_bvid")
            );
        }
    }
    #[test]
    fn uses_current_metadata_api_and_reports_only_safe_upstream_errors() {
        assert_eq!(
            VIEW_ENDPOINT,
            "https://api.bilibili.com/x/web-interface/wbi/view"
        );
        let error = network_error(crate::bilibili_service::BilibiliServiceError {
            kind: "http".into(),
            message: "private URL and cookie must not escape".into(),
            status_code: Some(412),
            api_code: None,
        });
        assert_eq!(error.code, "risk_control");
        assert!(error.message.contains("暂时限制"));
        assert!(!error.message.contains("private"));
    }
    fn assemble(
        request: &NativeVideoRequest,
        preferred: i64,
        view: View,
        id: String,
    ) -> Result<PlaylistItem, NativeVideoError> {
        let shared = VideoServiceRequest {
            default_audio_track: request.default_audio_track,
            operation: VideoOperation::Item,
            url: request.url.clone(),
            selected_video_page: request.selected_video_page,
            selected_audio_pages: json!(request.selected_audio_pages),
            cookie: String::new(),
            user_agent: USER_AGENT.into(),
            referer: String::new(),
            timeout_ms: 15000,
        };
        let reference = VideoReference {
            original_url: request.url.clone(),
            resolved_url: "https://www.bilibili.com/video/BV1z84y1p7oS".into(),
            bvid: String::new(),
            aid: 1,
            page: preferred,
        };
        super::assemble(&shared, &reference, view, id)
    }
    fn view(parts: &[(&str, i64)]) -> View {
        View {
            aid: 1,
            bvid: "BV1z84y1p7oS".into(),
            title: "Test".into(),
            pic: String::new(),
            owner: Owner::default(),
            pages: parts
                .iter()
                .enumerate()
                .map(|(i, (label, duration))| Page {
                    page: i as i64 + 1,
                    cid: i as i64 + 100,
                    duration: *duration,
                    part: (*label).into(),
                })
                .collect(),
        }
    }
    #[test]
    fn extracts_only_identifiers_never_a_client_network_target() {
        assert_eq!(
            reference("https://www.bilibili.com/video/BV1z84y1p7oS?p=2").unwrap(),
            ("bvid=BV1z84y1p7oS".into(), 2)
        );
        assert_eq!(reference("av12345").unwrap().0, "aid=12345");
        assert!(reference("http://127.0.0.1/private").is_err());
        assert!(reference("https://b23.tv/short").is_err());
        assert!(reference("BV1z84y1p7oS-extra").is_ok());
        assert!(reference("BV1z84y1p7oSx").is_err());
    }
    #[test]
    fn single_page_and_auto_pair_use_existing_domain_rules() {
        let request = NativeVideoRequest::default();
        let single = assemble(&request, 1, view(&[("Song", 123)]), "single".into()).unwrap();
        assert_eq!(single.selected_pages, vec![1]);
        assert!(!single.manual_selection);
        let pair = assemble(
            &request,
            1,
            view(&[("Off Vocal", 123), ("On Vocal", 123)]),
            "pair".into(),
        )
        .unwrap();
        assert_eq!(pair.video_page, 2);
        assert_eq!(pair.selected_pages, vec![1, 2]);
        assert_eq!(pair.selected_audio_variant_id, "p2_on_vocal");
    }
    #[test]
    fn default_audio_track_changes_only_automatic_audio_at_admission() {
        for (preference, expected) in [
            (DefaultAudioTrack::Default, "p2_on_vocal"),
            (DefaultAudioTrack::PreferOnVocal, "p2_on_vocal"),
            (DefaultAudioTrack::PreferOffVocal, "p1_off_vocal"),
        ] {
            let request = NativeVideoRequest {
                default_audio_track: preference,
                ..Default::default()
            };
            let pair = assemble(
                &request,
                1,
                view(&[("Off Vocal", 100), ("On Vocal", 100)]),
                "id".into(),
            )
            .unwrap();
            assert_eq!((pair.page, pair.video_page, pair.cid), (2, 2, 101));
            assert!(pair.resolved_url.ends_with("?p=2"));
            assert_eq!(pair.selected_pages, [1, 2]);
            assert_eq!(pair.selected_audio_variant_id, expected);
            let ambiguous = assemble(
                &request,
                2,
                view(&[("Off Vocal", 100), ("Other", 100)]),
                "id".into(),
            )
            .unwrap();
            assert_eq!(
                (
                    ambiguous.video_page,
                    ambiguous.selected_audio_variant_id.as_str()
                ),
                (2, "p2_other")
            );
            let manual = NativeVideoRequest {
                selected_video_page: Some(2),
                selected_audio_pages: Some(vec![1]),
                ..request
            };
            let item = assemble(
                &manual,
                2,
                view(&[("Off Vocal", 100), ("On Vocal", 200)]),
                "id".into(),
            )
            .unwrap();
            assert_eq!(
                (item.video_page, item.selected_audio_variant_id.as_str()),
                (2, "p1_off_vocal")
            );
        }
    }

    #[test]
    fn manual_binding_roundtrip_preserves_available_pages() {
        let request = NativeVideoRequest::default();
        let err = assemble(
            &request,
            2,
            view(&[("A", 100), ("B", 200), ("C", 300)]),
            "id".into(),
        )
        .unwrap_err();
        assert_eq!(err.code, "manual_binding_required");
        assert_eq!(err.binding.unwrap()["preferred_page"], 2);
        let request = NativeVideoRequest {
            selected_video_page: Some(2),
            selected_audio_pages: Some(vec![1, 3, 1]),
            ..request
        };
        let item = assemble(
            &request,
            1,
            view(&[("A", 100), ("B", 200), ("C", 300)]),
            "id".into(),
        )
        .unwrap();
        assert_eq!(item.selected_pages, vec![1, 3]);
        assert_eq!(item.available_pages, vec![1, 2, 3]);
        assert_eq!(item.cid, 101);
    }
    #[test]
    fn invalid_selection_and_metadata_fail_before_queueing() {
        let request = NativeVideoRequest {
            selected_video_page: Some(99),
            ..Default::default()
        };
        assert!(assemble(&request, 1, view(&[("A", 100), ("B", 200)]), "id".into()).is_err());
        assert!(assemble(&request, 1, view(&[("A", 100)]), "id".into()).is_err());
        let mut malformed = view(&[("A", 100), ("B", 100)]);
        malformed.pages[1].page = 1;
        assert!(assemble(&NativeVideoRequest::default(), 1, malformed, "id".into()).is_err());
    }
}

#[cfg(feature = "native-host")]
#[test]
fn content_gate_review_av_only_lookup_matches_identity() {
    let result = lookup_check_with("", 42, |url| {
        assert!(url.ends_with("?aid=42"), "{url}");
        Ok(json!({"code":0,"data":{"aid":42,"is_upower_exclusive":false,"rights":{"pay":0}}}))
    })
    .unwrap();
    assert!(result.checked && result.code.is_none());
    assert!(result.official_url.ends_with("/av42"));
    assert!(
        lookup_check_with("", 42, |_| Ok(
            json!({"code":0,"data":{"aid":43,"rights":{"pay":1}}})
        ))
        .is_err()
    );
    assert!(lookup_check_with("", 0, |_| panic!("no usable id")).is_err());
}

#[test]
fn content_gate_metadata() {
    let request = NativeVideoRequest {
        url: "BV1xx411c7mD".into(),
        ..Default::default()
    };
    let result = fetch_native_video_with(&request, "SESSDATA=fixture", |_, _| {
        Ok(json!({"code":0,"data":{
            "aid":123,"bvid":"BV1xx411c7mD","title":"歌曲","pages":[{"cid":1,"duration":90,"part":"歌曲"}],
            "redirect_url":"https://www.bilibili.com/bangumi/play/ep123"
        }}))
    });
    assert_eq!(result.unwrap_err().code, "content_series");
}

// Redacted view responses. The ordinary activity page has no redirect_url.
#[test]
fn content_gate_review_redacted_public_view_samples() {
    let base = json!({"code":0,"message":"OK","ttl":1,"data":{
        "bvid":"BV1xx411c7mD","aid":1,"cid":2,"title":"样本","duration":247,"videos":1,
        "is_chargeable_season":false,"is_story":false,"is_season_display":false,
        "is_upower_exclusive":false,"is_upower_play":false,"is_upower_preview":false,"is_upower_exclusive_with_qa":false,
        "rights":{"bp":0,"elec":0,"download":1,"movie":0,"pay":0,"hd5":1,"no_reprint":1,"autoplay":1,"ugc_pay":0,
                  "is_cooperation":0,"ugc_pay_preview":0,"no_background":0,"clean_mode":0,"is_stein_gate":0,"is_360":0,
                  "no_share":0,"arc_pay":0,"free_watch":0},
        "pages":[{"cid":2,"page":1,"part":"样本","duration":247}]}});
    let fetch = |payload: Value| {
        fetch_native_video_with(
            &NativeVideoRequest {
                url: "BV1xx411c7mD".into(),
                ..Default::default()
            },
            "",
            |_, _| Ok(payload),
        )
    };
    assert_eq!(fetch(base.clone()).unwrap().selected_durations, [247]);
    let mut multi = base.clone();
    multi["data"]["duration"] = json!(2069);
    multi["data"]["videos"] = json!(23);
    multi["data"]["pages"] = json!([
        {"cid":2,"page":1,"part":"P1","duration":91},
        {"cid":3,"page":2,"part":"P2","duration":98},
        {"cid":4,"page":3,"part":"P3","duration":98}
    ]);
    let binding = fetch(multi).unwrap_err();
    assert_eq!(binding.code, "manual_binding_required");
    let pages = binding.binding.unwrap();
    assert_eq!(
        [0usize, 1, 2].map(|i| pages["pages"][i]["duration"].as_i64().unwrap()),
        [91, 98, 98]
    );
    let mut interactive = base.clone();
    let data = &mut interactive["data"];
    data["duration"] = json!(1503);
    data["videos"] = json!(52);
    data["rights"]["is_stein_gate"] = json!(1);
    data["rights"]["hd5"] = json!(0);
    data["rights"]["autoplay"] = json!(0);
    data["pages"][0]["duration"] = json!(12);
    let item = fetch(interactive).unwrap();
    assert!(item.content.unwrap().interactive);
    assert_eq!(item.selected_durations, [12]);
    for (seconds, reason) in [(1185, "content_series"), (696, "content_supporters")] {
        let mut payload = base.clone();
        let data = &mut payload["data"];
        data["duration"] = json!(seconds);
        data["pages"][0]["duration"] = json!(seconds);
        data["rights"]["autoplay"] = json!(0);
        if reason == "content_series" {
            data["rights"]["download"] = json!(0);
            data["redirect_url"] = json!("https://www.bilibili.com/bangumi/play/ep1");
        } else {
            data["rights"]["hd5"] = json!(0);
            data["is_upower_exclusive"] = json!(true);
            data["is_upower_preview"] = json!(true);
        }
        assert_eq!(fetch(payload).unwrap_err().code, reason);
    }
    let unavailable = fetch(json!({"code":-404,"message":"啥都木有","ttl":1})).unwrap_err();
    assert!(Block::from_code(&unavailable.code).is_none());
}

#[test]
fn content_gate_hypothetical_metadata_shapes() {
    // Defensive parser tests only. No real samples for these field shapes.
    for (fact, code) in [
        (json!({"rights":{"ugc_pay":"1"}}), "content_paid"),
        (json!({"rights":{"arc_pay":true}}), "content_paid"),
        (json!({"is_preview":1}), "content_preview"),
    ] {
        assert_eq!(restriction(&fact).unwrap_err().code(), code);
    }
}

#[test]
fn content_gate_structured_facts_only() {
    let inputs = [
        ("paste", "【番剧】BV1xx411c7mD"),
        ("search", "BV1xx411c7mD"),
        ("favorites", "https://www.bilibili.com/video/av123"),
        ("uploader", "https://www.bilibili.com/video/BV1xx411c7mD"),
        ("draw", "https://www.bilibili.com/video/BV1xx411c7mD?p=1"),
        ("catalog", "https://www.bilibili.com/video/BV1xx411c7mD/"),
        (
            "history",
            "https://www.bilibili.com/video/BV1xx411c7mD?p=1#song",
        ),
        ("lan", "av123"),
        (
            "internet",
            "https://www.bilibili.com/video/BV1xx411c7mD?p=1",
        ),
    ];
    for (source, url) in inputs {
        let fetch = |facts: Value| {
            fetch_native_video_with(
                &NativeVideoRequest {
                    url: url.into(),
                    ..Default::default()
                },
                "SESSDATA=fixture",
                |_, _| {
                    let mut data = json!({"aid":123,"bvid":"BV1xx411c7mD","title":"番剧 付费课程 充电专属 大会员 试看 翻唱","duration":900,"pages":[{"cid":2,"duration":30,"part":"字幕伴奏"}]});
                    data.as_object_mut()
                        .unwrap()
                        .extend(facts.as_object().unwrap().clone());
                    Ok(json!({"code":0,"data":data}))
                },
            )
        };
        for fact in [
            json!({}),
            json!({"rights":{"no_reprint":1},"staff":[{}]}),
            json!({"title":"官方免费 MV","rights":{"pay":0}}),
            json!({"rights":"changed","is_upower_exclusive":{},"redirect_url":[]}),
            json!({"redirect_url":"https://example.invalid/bangumi/play/ep1"}),
            json!({"redirect_url":"https://www.bilibili.com.example.invalid/cheese/play/ep2"}),
            json!({"rights":{"is_stein_gate":1}}),
            json!({"is_upower_exclusive":false,"is_upower_preview":false,"rights":{"pay":0,"ugc_pay":0,"arc_pay":0,"is_stein_gate":0}}),
        ] {
            let item = fetch(fact).unwrap();
            assert_eq!(item.selected_durations, [30], "{source}");
            assert!(item.content.unwrap().checked);
        }
        for (fact, code) in [
            (
                json!({"redirect_url":"//www.bilibili.com/bangumi/play/ep1"}),
                "content_series",
            ),
            (
                json!({"redirect_url":"https://m.bilibili.com/bangumi/play/ep1"}),
                "content_series",
            ),
            (json!({"redirect_url":"/cheese/play/ep1"}), "content_course"),
            (
                json!({"is_upower_exclusive":true,"is_upower_preview":true,"is_upower_play":false,"rights":{"pay":0}}),
                "content_supporters",
            ),
            (
                json!({"redirect_url":"https://www.bilibili.com/bangumi/play/ep1","rights":{"pay":0,"download":0}}),
                "content_series",
            ),
            // These positive paid/VIP flags remain hypothetical until public samples are verified.
            (json!({"rights":{"pay":1}}), "content_paid"),
            (json!({"rights":{"ugc_pay":1}}), "content_paid"),
            (json!({"rights":{"arc_pay":1}}), "content_paid"),
            (json!({"rights":{"is_vip_only":1}}), "content_vip"),
        ] {
            let error = fetch(fact).unwrap_err();
            assert_eq!(error.code, code, "{source}");
            assert_eq!(
                error.official_url.as_deref(),
                Some("https://www.bilibili.com/video/BV1xx411c7mD")
            );
        }
    }
    let e = resolve_reference("分享 https://b23.tv/example", |_| {
        Ok("https://www.bilibili.com/bangumi/play/ep123?secret=abc".into())
    })
    .unwrap_err();
    assert_eq!(e.kind, "content_series");
    assert_eq!(e.message, "https://www.bilibili.com/bangumi/play/ep123");
}

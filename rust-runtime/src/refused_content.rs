// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Finds Bilibili's marks for licensed, taught and paid videos in its replies.
//! The rule itself is `bilikara_rust::refused_content`.
use crate::bilibili_service::{BilibiliHttpClient, BilibiliServiceError};
use bilikara_rust::refused_content::{
    ContentMarks, RefusedContent, refused_content, refused_page, sample_only,
};
use serde_json::{Map, Value};

/// Error kind of every refusal. Asking again changes nothing, so it is final.
pub(crate) const KIND: &str = "refused_content";

pub(crate) fn message(kind: RefusedContent) -> &'static str {
    match kind {
        RefusedContent::Licensed => "bilikara 不支持番剧、影视等正版内容",
        RefusedContent::Course => "bilikara 不支持 Bilibili 课程",
        RefusedContent::Paid => "bilikara 不支持充电专属和付费视频",
    }
}

/// Bilibili writes the same mark as a boolean in one reply and as a number in another.
fn set(value: &Value) -> bool {
    value.as_bool().unwrap_or(false)
        || value.as_i64().is_some_and(|n| n != 0)
        || matches!(value.as_str(), Some("1" | "true"))
}

/// The path of an address, which may leave out the scheme or the whole site.
fn page_path(address: &str) -> Option<String> {
    let site = url::Url::parse("https://www.bilibili.com/").ok()?;
    let page = site.join(address.trim()).ok()?;
    Some(page.path().to_owned())
}

pub(crate) fn of_link(url: &url::Url) -> Option<RefusedContent> {
    url.host_str()
        .is_some_and(|host| host == "bilibili.com" || host.ends_with(".bilibili.com"))
        .then(|| refused_page(url.path()))
        .flatten()
}

/// `data` of the video information. `is_upower_play` says that this account may
/// watch, and is left out on purpose.
pub(crate) fn of_view(data: &Value) -> Option<RefusedContent> {
    let page = data["redirect_url"].as_str().and_then(page_path);
    let rights = &data["rights"];
    refused_content(&ContentMarks {
        page_path: page.as_deref().unwrap_or(""),
        supporters_only: set(&data["is_upower_exclusive"]),
        sold: set(&data["is_chargeable_season"])
            || set(&data["ugc_season"]["is_pay_season"])
            || ["pay", "ugc_pay", "arc_pay"]
                .iter()
                .any(|name| set(&rights[*name])),
    })
}

/// An entry in the list of an uploader's videos. Favorites and search results have no marks.
pub(crate) fn marked_in_list(video: &Map<String, Value>) -> bool {
    ["is_charging_arc", "is_lesson_video", "is_pay"]
        .iter()
        .any(|name| video.get(*name).is_some_and(set))
}

/// `data` of the play addresses: a sample comes as whole files that are too short.
pub(crate) fn sample_reply(data: &Map<String, Value>) -> bool {
    if data.get("dash").is_some_and(Value::is_object) {
        return false;
    }
    let offered = data
        .get("durl")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|part| part["length"].as_u64().unwrap_or(0))
        .sum();
    let whole = data.get("timelength").and_then(Value::as_u64).unwrap_or(0);
    sample_only(offered, whole)
}

pub(crate) fn refusal(kind: RefusedContent) -> BilibiliServiceError {
    BilibiliServiceError {
        kind: KIND.into(),
        message: message(kind).into(),
        status_code: None,
        api_code: None,
    }
}

/// Asks again for a song that this run of the Host has not admitted itself: one from
/// an earlier session, a backup or an older version.
pub(crate) fn check(
    client: &BilibiliHttpClient,
    bvid: &str,
    aid: u64,
) -> Result<(), BilibiliServiceError> {
    let query = if bvid.is_empty() {
        format!("aid={aid}")
    } else {
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("bvid", bvid)
            .finish()
    };
    let payload =
        client.get_video_json(&format!("{}?{query}", crate::native_video::VIEW_ENDPOINT))?;
    of_view(&payload["data"]).map_or(Ok(()), |kind| Err(refusal(kind)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    // Field values of real replies, 2026-12-28.
    #[test]
    fn real_replies_are_told_apart() {
        for (data, kind) in [
            (
                json!({"redirect_url":"https://www.bilibili.com/bangumi/play/ep733316",
                    "is_upower_exclusive":false,"rights":{"hd5":1,"pay":0}}),
                Some(RefusedContent::Licensed),
            ),
            (
                json!({"redirect_url":"https://www.bilibili.com/bangumi/play/ep1786841",
                    "rights":{"hd5":1,"pay":1}}),
                Some(RefusedContent::Licensed),
            ),
            (
                json!({"is_upower_exclusive":true,"is_upower_play":false,
                    "is_upower_preview":true,"rights":{"download":1,"no_reprint":1}}),
                Some(RefusedContent::Paid),
            ),
            (
                json!({"is_upower_exclusive":false,"is_upower_play":false,"is_chargeable_season":false,
                    "rights":{"download":1,"autoplay":1,"hd5":1,"no_reprint":1,"is_cooperation":1,
                        "pay":0,"ugc_pay":0,"arc_pay":0},
                    "ugc_season":{"is_pay_season":false}}),
                None,
            ),
            (json!({}), None),
        ] {
            assert_eq!(of_view(&data), kind, "{data}");
        }
    }

    #[test]
    fn an_account_that_has_paid_is_refused_too() {
        let data = json!({"is_upower_exclusive":true,"is_upower_play":true});
        assert_eq!(of_view(&data), Some(RefusedContent::Paid));
        for data in [
            json!({"is_chargeable_season":true}),
            json!({"ugc_season":{"is_pay_season":true}}),
            json!({"rights":{"ugc_pay":1}}),
            json!({"rights":{"arc_pay":1}}),
        ] {
            assert_eq!(of_view(&data), Some(RefusedContent::Paid), "{data}");
        }
    }

    #[test]
    fn an_address_without_its_scheme_and_a_mark_in_quotes_count_as_well() {
        for (data, kind) in [
            (
                json!({"redirect_url":"//www.bilibili.com/bangumi/play/ep733316"}),
                Some(RefusedContent::Licensed),
            ),
            (
                json!({"redirect_url":"/cheese/play/ep556"}),
                Some(RefusedContent::Course),
            ),
            (
                json!({"is_upower_exclusive":"1"}),
                Some(RefusedContent::Paid),
            ),
            (json!({"redirect_url":"","is_upower_exclusive":"0"}), None),
            (
                json!({"redirect_url":"/video/BV1z84y1p7oS","rights":{"pay":"false"}}),
                None,
            ),
        ] {
            assert_eq!(of_view(&data), kind, "{data}");
        }
    }

    #[test]
    fn a_sample_is_no_song() {
        let durl = |lengths: &[u64], whole: u64| {
            map(json!({"timelength":whole,
                "durl":lengths.iter().map(|n| json!({"length":n})).collect::<Vec<_>>()}))
        };
        assert!(sample_reply(&durl(&[180_300], 623_642)));
        assert!(!sample_reply(&durl(&[300_000, 323_642], 623_642)));
        assert!(!sample_reply(&map(json!({"durl":[{"url":"x"}]}))));
        assert!(!sample_reply(&map(
            json!({"timelength":623_642,"dash":{},"durl":[{"length":180_300}]})
        )));
    }

    #[test]
    fn only_pages_of_bilibili_are_judged() {
        for (link, kind) in [
            (
                "https://www.bilibili.com/bangumi/play/ep1?from=x",
                Some(RefusedContent::Licensed),
            ),
            (
                "https://m.bilibili.com/cheese/play/ss5",
                Some(RefusedContent::Course),
            ),
            ("https://www.bilibili.com/video/BV1z84y1p7oS", None),
            ("https://example.com/bangumi/play/ep1", None),
        ] {
            assert_eq!(of_link(&url::Url::parse(link).unwrap()), kind, "{link}");
        }
    }

    #[test]
    fn the_list_of_an_uploader_names_its_paid_videos() {
        assert!(marked_in_list(&map(
            json!({"is_charging_arc":true,"is_pay":0})
        )));
        assert!(marked_in_list(&map(json!({"is_lesson_video":1}))));
        assert!(!marked_in_list(&map(
            json!({"is_charging_arc":false,"is_pay":0,"is_lesson_video":0})
        )));
        assert!(!marked_in_list(&Map::new()));
    }
}

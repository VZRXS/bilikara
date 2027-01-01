// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Native Host preferences live in AppState. Persist a validated replacement
//! before publishing it; cache jobs capture a snapshot, never a mutable setting.
use super::*;
use bilikara_rust::{QualityPolicyRequest, decide_quality_policy, local_video::Picture};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CachePolicy {
    pub max_cache_items: usize,
    pub download_source: String,
    #[serde(skip_serializing_if = "serde_json::Map::is_empty")]
    pub retained_settings: serde_json::Map<String, Value>,
    pub video_quality: String,
    pub audio_hires: bool,
    pub reset_offset_on_next: bool,
}

impl Default for CachePolicy {
    fn default() -> Self {
        Self {
            max_cache_items: 3,
            download_source: "native".into(),
            retained_settings: serde_json::Map::new(),
            video_quality: "1080P 高帧率".into(),
            audio_hires: true,
            reset_offset_on_next: true,
        }
    }
}

impl CachePolicy {
    fn qualities() -> Vec<String> {
        decide_quality_policy(&QualityPolicyRequest {
            raw_quality: "1080P 高帧率".into(),
            raw_cap: "1080P 高帧率".into(),
            choice_index: None,
        })
        .bbdown_quality_order
        .iter()
        .map(|quality| quality.label().to_owned())
        .collect()
    }

    fn validate(&self) -> Result<(), ApiError> {
        if !(1..=5).contains(&self.max_cache_items)
            || !Self::qualities().contains(&self.video_quality)
        {
            return Err(ApiError::invalid("请选择 1–5 首缓存及支持的视频清晰度"));
        }
        Ok(())
    }

    pub(crate) fn available(&self) -> bool {
        self.download_source == "native" && self.validate().is_ok()
    }

    pub(crate) fn available_with(&self, bbdown: bool, aria2: bool) -> bool {
        self.available()
            || ((bbdown && self.download_source == "bbdown"
                || aria2 && self.download_source == "downkyi")
                && self.validate().is_ok())
    }

    pub(crate) fn snapshot(&self) -> Value {
        self.snapshot_with(false, false)
    }

    pub(crate) fn snapshot_with(&self, bbdown: bool, aria2: bool) -> Value {
        let mut value = json!(self);
        value.as_object_mut().unwrap().remove("retained_settings");
        value["enabled"] = json!(self.available_with(bbdown, aria2));
        value["unavailable_reason"] = json!(if self.available_with(bbdown, aria2) {
            ""
        } else {
            "Imported download source or cache preference is unavailable in Desktop Rust; select supported Native settings explicitly"
        });
        value["download_source_choices"] = json!([{"value":"native","label":"Rust Native"}]);
        if bbdown {
            value["download_source_choices"]
                .as_array_mut()
                .unwrap()
                .push(json!({"value":"bbdown","label":"BBDown"}));
        }
        if aria2 {
            value["download_source_choices"]
                .as_array_mut()
                .unwrap()
                .push(json!({"value":"downkyi","label":"DownKyi (aria2c)"}));
        }
        if self.download_source != "native"
            && !(bbdown && self.download_source == "bbdown")
            && !(aria2 && self.download_source == "downkyi")
        {
            value["download_source_choices"].as_array_mut().unwrap().push(json!({"value":self.download_source,"label":format!("{} (unavailable in Desktop Rust)", self.download_source)}));
        }
        if self.download_source == "bbdown" && !bbdown {
            // DEPRECATED (v0.9): BBDown is no longer bundled or discovered.
            value["unavailable_reason"] = json!(
                "BBDown is deprecated and no longer available; select Rust Native or DownKyi"
            );
        }
        value["avc_quality_cap"] = json!(&self.video_quality);
        value["choices"] = json!([1, 2, 3, 4, 5]);
        value["video_quality_choices"] = json!(Self::qualities());
        value
    }

    pub(crate) fn localized_unavailable(
        &self,
        language: Option<UiLanguage>,
        bbdown: bool,
        no_avc: bool,
    ) -> &'static str {
        let messages = if no_avc {
            [
                "Host 播放器不支持 AVC 解码，当前下载器需要 AVC 支持",
                "Host player cannot decode AVC, which this downloader requires",
                "Host プレーヤーは、このダウンローダーに必要な AVC をデコードできません",
            ]
        } else if matches!(self.download_source.as_str(), "yt-dlp" | "ytdlp") {
            [
                "yt-dlp 接口保留，当前版本暂不启用",
                "The yt-dlp interface is retained but disabled in this version",
                "yt-dlp インターフェースは保持されていますが、このバージョンでは無効です",
            ]
        } else if self.download_source == "bbdown" && !bbdown {
            // DEPRECATED (v0.9): BBDown is no longer bundled or discovered.
            [
                "BBDown 已弃用，不再随应用提供：请选择 Rust Native 或 DownKyi",
                "BBDown is deprecated and no longer available; select Rust Native or DownKyi",
                "BBDown は非推奨となり、利用できなくなりました。Rust Native または DownKyi を選択してください",
            ]
        } else {
            [
                "导入的下载器或缓存设置不可用，请选择支持的设置",
                "Imported downloader or cache preferences are unavailable; select supported settings",
                "インポートしたダウンローダーまたはキャッシュ設定は利用できません。対応する設定を選択してください",
            ]
        };
        messages[match language.unwrap_or(UiLanguage::Zh) {
            UiLanguage::Zh => 0,
            UiLanguage::En => 1,
            UiLanguage::Ja => 2,
        }]
    }

    fn updated(&self, body: &Value) -> Result<Self, ApiError> {
        let fields = body
            .as_object()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| ApiError::invalid("没有可更新的缓存策略"))?;
        let mut next = json!(self);
        for (key, value) in fields {
            if key == "download_source" && (value == "yt-dlp" || value == "ytdlp") {
                return Err(ApiError::new(
                    501,
                    "cache_source_unavailable",
                    "yt-dlp 接口保留，当前版本暂不启用",
                ));
            }
            if key == "download_source"
                && (value == "native" || value == "bbdown" || value == "downkyi")
            {
                next[key] = value.clone();
                continue;
            }
            if !matches!(
                key.as_str(),
                "max_cache_items" | "video_quality" | "audio_hires" | "reset_offset_on_next"
            ) {
                return Err(ApiError::invalid(
                    "此 Host 仅支持原生下载器和列出的缓存设置",
                ));
            }
            next[key] = value.clone();
        }
        let next: Self =
            serde_json::from_value(next).map_err(|_| ApiError::invalid("缓存设置格式无效"))?;
        next.validate()?;
        Ok(next)
    }
}

/// Transient Host decoder facts; never serialized into preferences or imported.
/// Quality interpretation remains in the shared Rust quality service.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PlayerMedia {
    pub avc_supported: Option<bool>,
    pub avc_quality_cap: String,
    pub details: Value,
}

impl PlayerMedia {
    pub(crate) fn reported(body: &Value) -> Result<Self, ApiError> {
        let hevc = body["hevc_supported"]
            .as_bool()
            .ok_or_else(|| ApiError::invalid("hevc_supported must be a boolean"))?;
        let avc = body["avc_supported"].as_bool().unwrap_or(false);
        let quality = decide_quality_policy(&QualityPolicyRequest {
            raw_quality: body["max_avc_quality"].as_str().unwrap_or_default().into(),
            raw_cap: String::new(),
            choice_index: body["max_avc_quality_index"].as_i64(),
        });
        let cap = quality
            .indexed_quality
            .or(quality.optional_quality)
            .unwrap_or(bilikara_rust::VideoQuality::Q360)
            .label()
            .to_owned();
        let mut details = json!({"hevc_supported":hevc,"avc_supported":avc,
            "force_avc":!hevc,"max_avc_quality":cap,
            "max_avc_quality_index":CachePolicy::qualities().iter().position(|v| v==&cap)});
        // Diagnostics are bounded, do not influence the runtime's codec contract.
        for (key, limit) in [("user_agent", 500), ("platform", 100)] {
            details[key] = json!(
                body[key]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(limit)
                    .collect::<String>()
            );
        }
        let mut types = serde_json::Map::new();
        if let Some(values) = body["can_play_type"].as_object() {
            for (key, value) in values.iter().take(32) {
                types.insert(
                    key.chars().take(120).collect(),
                    json!(
                        value
                            .as_str()
                            .unwrap_or_default()
                            .chars()
                            .take(20)
                            .collect::<String>()
                    ),
                );
            }
        }
        details["can_play_type"] = json!(types);
        details["avc_levels"] = json!(body["avc_levels"].as_array().into_iter().flatten().take(20)
            .filter(|v|v.is_object()).map(|v|json!({
                "name":v["name"].as_str().unwrap_or_default().chars().take(50).collect::<String>(),
                "codec":v["codec"].as_str().unwrap_or_default().chars().take(120).collect::<String>(),
                "can_play_type":v["can_play_type"].as_str().unwrap_or_default().chars().take(20).collect::<String>(),
                "max_avc_quality_index":v["max_avc_quality_index"].as_i64()
            })).collect::<Vec<_>>());
        // Only for the cards of local videos; no choice of a download reads it.
        let unplayable: Vec<_> = Picture::ALL
            .into_iter()
            .map(Picture::code)
            .filter(|code| {
                body["unplayable_pictures"]
                    .as_array()
                    .is_some_and(|codes| codes.iter().any(|v| v == code))
            })
            .collect();
        if !unplayable.is_empty() {
            details["unplayable_pictures"] = json!(unplayable);
        }
        Ok(Self {
            avc_supported: Some(avc),
            avc_quality_cap: cap,
            details,
        })
    }

    /// The pictures that the player of the Host has ruled out.
    pub(crate) fn unplayable_pictures(&self) -> Vec<Picture> {
        self.details["unplayable_pictures"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|code| Picture::from_code(code.as_str()?))
            .collect()
    }

    pub(crate) fn usable(&self) -> bool {
        self.avc_supported != Some(false)
    }

    pub(crate) fn snapshot(&self) -> Value {
        if self.details.is_null() {
            json!({})
        } else {
            self.details.clone()
        }
    }
}

/// Effective media inputs, excluding count/reset/UI facts that cannot change an
/// artifact. The existing cache runtime remains AVC-only even on an HEVC player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MediaSelection {
    pub quality: String,
    pub avc_cap: String,
    pub audio_hires: bool,
    pub source: String,
    pub force_avc: bool,
}

impl MediaSelection {
    pub(crate) fn for_youtube(policy: &CachePolicy, player: &PlayerMedia, desktop: bool) -> Self {
        // A Bilibili tool's HEVC/Hi-Res capability must not change YouTube's
        // AVC/AAC contract or invalidate its cache when that tool is switched.
        Self::new(
            &CachePolicy {
                download_source: "native".into(),
                audio_hires: false,
                ..policy.clone()
            },
            player,
            desktop,
        )
    }

    pub(crate) fn new(policy: &CachePolicy, player: &PlayerMedia, desktop: bool) -> Self {
        Self::for_output(policy, player, desktop, false)
    }

    /// `cast_avc`: a connected DLNA/Pure K receiver is only qualified for
    /// H.264, so new downloads stay AVC even where DownKyi and the local
    /// player allow HEVC. Already cached HEVC songs are re-cached explicitly.
    pub(crate) fn for_output(
        policy: &CachePolicy,
        player: &PlayerMedia,
        desktop: bool,
        cast_avc: bool,
    ) -> Self {
        let force_avc = cast_avc
            || policy.download_source != "downkyi"
            || player.details["hevc_supported"] == false;
        let qualities = CachePolicy::qualities();
        let place = |quality: &str| qualities.iter().position(|q| q == quality);
        let cap = if !force_avc {
            ""
        } else if desktop
            || player.avc_supported == Some(true)
                && place(&player.avc_quality_cap) > place(&policy.video_quality)
        {
            &player.avc_quality_cap
        } else {
            // A phone always tries H.264, also before its page has reported.
            // A report that limits nothing must not restart its downloads.
            &policy.video_quality
        };
        let decision = decide_quality_policy(&QualityPolicyRequest {
            raw_quality: policy.video_quality.clone(),
            raw_cap: cap.to_owned(),
            choice_index: None,
        });
        Self {
            quality: decision.bbdown_quality_order[0].label().into(),
            avc_cap: cap.to_owned(),
            audio_hires: policy.audio_hires,
            source: policy.download_source.clone(),
            force_avc,
        }
    }

    /// User quality/HiRes preferences are captured by each download attempt.
    /// Only executor or decoder compatibility changes replace retained work.
    pub(crate) fn requires_replacement(&self, other: &Self) -> bool {
        self.force_avc != other.force_avc
            || self.source != other.source
            || (self.avc_cap != other.avc_cap && self.quality != other.quality)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum UiLanguage {
    Zh,
    En,
    Ja,
}

/// The service of every build, because test packages of the phones are debug builds. `user_sync/service.rs`
/// names it too. Tests of a whole Host turn it off with an empty `BILIKARA_USER_SYNC_URL`.
pub(super) const RELEASE_USER_SYNC_BASE_URL: &str = "https://sync.kevinx96.icu";
pub(super) const DEFAULT_USER_SYNC_BASE_URL: &str = if cfg!(test) {
    ""
} else {
    RELEASE_USER_SYNC_BASE_URL
};
fn initial_user_sync_base_url() -> String {
    DEFAULT_USER_SYNC_BASE_URL.into()
}
fn is_default_user_sync_base_url(value: &str) -> bool {
    value == DEFAULT_USER_SYNC_BASE_URL
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Saved {
    #[serde(
        default = "initial_user_sync_base_url",
        skip_serializing_if = "is_default_user_sync_base_url"
    )]
    pub user_sync_base_url: String,
    schema_version: u32,
    pub cache: CachePolicy,
    #[serde(default)]
    pub language: Option<UiLanguage>,
    #[serde(default)]
    pub purek_auto_discovery: bool,
    #[serde(default)]
    pub network_diagnostics: bool,
}

fn storage_error() -> ApiError {
    ApiError::new(503, "preferences_storage", "无法读写应用设置；原设置已保留")
}

fn regular(path: &Path) -> Result<(), ApiError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(storage_error()),
    }
}

pub(super) fn load(directory: &Path, desktop: bool) -> Result<Saved, ApiError> {
    let path = directory.join("native-preferences.json");
    regular(&path)?;
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Saved {
                schema_version: 1,
                user_sync_base_url: initial_user_sync_base_url(),
                cache: CachePolicy {
                    max_cache_items: if desktop {
                        super::environment::initial_cache_items()
                    } else {
                        3
                    },
                    ..CachePolicy::default()
                },
                ..Saved::default()
            });
        }
        Err(_) => return Err(storage_error()),
    };
    let mut bytes = Vec::new();
    file.take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| storage_error())?;
    if bytes.len() > 65536 {
        return Err(storage_error());
    }
    let saved: Saved = serde_json::from_slice(&bytes).map_err(|_| storage_error())?;
    if saved.schema_version != 1 {
        return Err(storage_error());
    }
    // Existing native/mobile preferences retain their strict contract. Only
    // explicit desktop imports carry preserved legacy settings for unavailable
    // values; loading them must not silently select a different downloader.
    // Validate the saved source's contract, not its current installation.
    // Desktop discovers/prepares tool availability after loading preferences.
    if saved.cache.retained_settings.is_empty() && !saved.cache.available_with(desktop, desktop) {
        return Err(storage_error());
    }
    if saved.cache.download_source.len() > 128 || saved.cache.video_quality.len() > 128 {
        return Err(storage_error());
    }
    Ok(saved)
}

pub(super) fn save(
    directory: &Path,
    cache: &CachePolicy,
    language: Option<UiLanguage>,
    purek_auto_discovery: bool,
    network_diagnostics: bool,
    user_sync_base_url: &str,
) -> Result<(), ApiError> {
    let destination = directory.join("native-preferences.json");
    let pending = directory.join("native-preferences.pending");
    regular(&destination)?;
    regular(&pending)?;
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(&pending).map_err(|_| storage_error())?;
    let bytes = serde_json::to_vec(&Saved {
        schema_version: 1,
        cache: cache.clone(),
        user_sync_base_url: user_sync_base_url.into(),
        language,
        purek_auto_discovery,
        network_diagnostics,
    })
    .map_err(|_| storage_error())?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|_| storage_error())?;
    drop(file);
    fs::rename(pending, destination).map_err(|_| storage_error())
}

pub(super) fn update(
    context: &HostContext,
    identity: &Identity,
    body: &Value,
) -> Result<Value, ApiError> {
    with_app(|app| {
        app.native_authorize(identity, true)?;
        app.native().cache_policy.updated(body).map(|_| ())
    })?;
    if body["download_source"] == "downkyi" {
        context.prepare_aria2(true)?;
    }
    with_app(|app| {
        app.native_authorize(identity, true)?;
        let next = app.native().cache_policy.updated(body)?;
        if body["download_source"] == "bbdown" && (!context.desktop || context.bbdown.is_none()) {
            return Err(ApiError::new(
                501,
                "bbdown_unavailable",
                // DEPRECATED (v0.9): BBDown is no longer bundled or discovered.
                "BBDown is deprecated and no longer available; select Rust Native or DownKyi",
            ));
        }
        if next != app.native().cache_policy {
            save(
                &context.directory,
                &next,
                app.native().ui_language,
                app.native().cast.auto_discovery,
                app.native().network_diagnostics,
                &app.native().user_sync_base_url,
            )?;
            app.native().cache_policy = next;
            app.native().revision += 1;
        }
        app.native_snapshot(true)
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LanguageChange {
    language: UiLanguage,
    #[serde(default)]
    initialize_only: bool,
}

pub(super) fn language(
    context: &HostContext,
    identity: &Identity,
    body: Option<&Value>,
) -> Result<Value, ApiError> {
    let change = body
        .map(|value| {
            serde_json::from_value::<LanguageChange>(value.clone())
                .map_err(|_| ApiError::invalid("请选择 zh、en 或 ja"))
        })
        .transpose()?;
    with_app(|app| {
        app.native_authorize(identity, true)?;
        let session = app.native();
        if let Some(change) = change {
            let next = if change.initialize_only {
                session.ui_language.or(Some(change.language))
            } else {
                Some(change.language)
            };
            if next != session.ui_language {
                // First-run selection and manual changes survive listener-port
                // changes. Serialize with cache writes so neither loses fields.
                save(
                    &context.directory,
                    &session.cache_policy,
                    next,
                    session.cast.auto_discovery,
                    session.network_diagnostics,
                    &session.user_sync_base_url,
                )?;
                session.ui_language = next;
                session.revision += 1;
            }
        }
        Ok(json!({"language":session.ui_language}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_that_the_player_rules_out_are_bounded_and_change_no_download() {
        let report = |codes: Value| {
            PlayerMedia::reported(
                &json!({"hevc_supported":true,"avc_supported":true,"unplayable_pictures":codes}),
            )
            .unwrap()
        };
        let plain =
            PlayerMedia::reported(&json!({"hevc_supported":true,"avc_supported":true})).unwrap();
        for nothing in [json!(null), json!([]), json!("hevc"), json!(["vp9", 1, {}])] {
            assert_eq!(report(nothing), plain);
        }
        assert!(plain.details.get("unplayable_pictures").is_none());
        let some = report(json!(["av1_10", "hevc", "hevc", "<b>"]));
        assert_eq!(some.unplayable_pictures(), [Picture::Hevc, Picture::Av110]);
        let policy = CachePolicy::default();
        assert_eq!(
            MediaSelection::new(&policy, &some, true),
            MediaSelection::new(&policy, &plain, true)
        );
        assert!(PlayerMedia::default().unplayable_pictures().is_empty());
    }

    #[test]
    fn youtube_selection_is_avc_capped_and_independent_of_bilibili_tools() {
        let mut policy = CachePolicy::default();
        let player = PlayerMedia::reported(
            &json!({"hevc_supported":true,"avc_supported":true,"max_avc_quality_index":2}),
        )
        .unwrap();
        let native = MediaSelection::for_youtube(&policy, &player, true);
        assert!(native.force_avc);
        assert!(!native.audio_hires);
        assert_eq!(native.quality, "720P 高清");
        for source in ["bbdown", "downkyi", "unavailable"] {
            policy.download_source = source.into();
            let changed = MediaSelection::for_youtube(&policy, &player, true);
            assert_eq!(changed, native);
            assert!(!changed.requires_replacement(&native));
        }
    }

    #[test]
    fn connected_cast_receiver_keeps_new_downkyi_downloads_avc() {
        let policy = CachePolicy::default()
            .updated(&json!({"download_source":"downkyi", "video_quality":"1080P 高清"}))
            .unwrap();
        let player = PlayerMedia::reported(
            &json!({"hevc_supported":true,"avc_supported":true,"max_avc_quality_index":3}),
        )
        .unwrap();
        let local = MediaSelection::for_output(&policy, &player, true, false);
        assert_eq!(local, MediaSelection::new(&policy, &player, true));
        assert!(!local.force_avc);
        let cast = MediaSelection::for_output(&policy, &player, true, true);
        assert!(cast.force_avc);
        // The HEVC-capable local player no longer lifts the AVC cap.
        assert_eq!(
            cast.avc_cap,
            MediaSelection::new(
                &policy,
                &PlayerMedia::reported(
                    &json!({"hevc_supported":false,"avc_supported":true,"max_avc_quality_index":3}),
                )
                .unwrap(),
                true
            )
            .avc_cap
        );
        // A decoder-compatibility change replaces retained work both ways.
        assert!(cast.requires_replacement(&local));
        assert!(local.requires_replacement(&cast));
        // Native downloads are already AVC: connecting changes nothing.
        let native = CachePolicy::default();
        assert_eq!(
            MediaSelection::for_output(&native, &player, true, true),
            MediaSelection::new(&native, &player, true)
        );
    }

    #[test]
    fn downkyi_requires_aria2_and_applies_avc_cap_only_when_needed() {
        let policy = CachePolicy::default()
            .updated(&json!({"download_source":"downkyi", "video_quality":"1080P 高清"}))
            .unwrap();
        assert!(!policy.available_with(true, false));
        assert!(policy.available_with(false, true));
        let player = PlayerMedia::reported(
            &json!({"hevc_supported":true,"avc_supported":true,"max_avc_quality_index":3}),
        )
        .unwrap();
        let selection = MediaSelection::new(&policy, &player, true);
        assert!(!selection.force_avc);
        assert_eq!(selection.quality, "1080P 高清");
        let player = PlayerMedia::reported(
            &json!({"hevc_supported":false,"avc_supported":true,"max_avc_quality_index":3}),
        )
        .unwrap();
        let capped = MediaSelection::new(&policy, &player, true);
        assert!(capped.force_avc);
        assert_eq!(capped.quality, "480P 清晰");
        assert!(selection.requires_replacement(&capped));
    }
    #[test]
    fn validates_entire_patch_and_defaults_to_native_choices() {
        let original = CachePolicy::default();
        assert!(original.reset_offset_on_next);
        assert!(
            serde_json::from_value::<CachePolicy>(json!({}))
                .unwrap()
                .reset_offset_on_next
        );
        // Explicit saved/imported choices remain authoritative.
        assert!(
            !serde_json::from_value::<CachePolicy>(json!({"reset_offset_on_next":false}))
                .unwrap()
                .reset_offset_on_next
        );
        for patch in [
            json!({"max_cache_items":0}),
            json!({"max_cache_items":6}),
            json!({"max_cache_items":true}),
            json!({"video_quality":"8K"}),
            json!({"audio_hires":"true"}),
            json!({"download_source":"arbitrary-executor"}),
            json!({"max_cache_items":5,"unknown":1}),
        ] {
            assert!(original.updated(&patch).is_err(), "{patch}");
        }
        let next = original.updated(&json!({"video_quality":"1080P 高清","max_cache_items":5,"audio_hires":true,"reset_offset_on_next":true})).unwrap();
        assert_eq!(next.max_cache_items, 5);
        assert_eq!(next.snapshot()["avc_quality_cap"], "1080P 高清");
        assert_eq!(
            next.snapshot()["download_source_choices"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(original.max_cache_items, 3);
    }
    #[test]
    fn bbdown_policy_requires_host_capability_and_changes_artifact_identity() {
        let native = CachePolicy::default();
        let bbdown = native
            .updated(&json!({"download_source":"bbdown"}))
            .unwrap();
        assert!(!bbdown.available());
        assert!(!bbdown.available_with(false, false));
        assert!(bbdown.available_with(true, false));
        assert_eq!(bbdown.snapshot()["enabled"], false);
        assert_eq!(bbdown.snapshot_with(true, false)["enabled"], true);
        assert_eq!(
            bbdown.snapshot_with(true, false)["download_source_choices"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(
            MediaSelection::new(&bbdown, &PlayerMedia::default(), true)
                .requires_replacement(&MediaSelection::new(&native, &PlayerMedia::default(), true))
        );
    }

    #[test]
    fn desktop_baseline_boundaries_and_effective_media_noops() {
        let original = CachePolicy::default();
        for count in 1..=5 {
            for quality in CachePolicy::qualities() {
                let next=original.updated(&json!({"max_cache_items":count,"video_quality":quality,"audio_hires":true,"reset_offset_on_next":true})).unwrap();
                assert!(next.available());
            }
        }
        let policy = original
            .updated(&json!({"video_quality":"1080P 高清","audio_hires":false}))
            .unwrap();
        let player = PlayerMedia::reported(
            &json!({"hevc_supported":true,"avc_supported":true,"max_avc_quality_index":3}),
        )
        .unwrap();
        let selected = MediaSelection::new(&policy, &player, true);
        assert_eq!(selected.quality, "480P 清晰");
        assert_eq!(selected.avc_cap, "480P 清晰");
        let next=policy.updated(&json!({"max_cache_items":1,"reset_offset_on_next":true,"video_quality":"720P 高清"})).unwrap();
        assert!(!selected.requires_replacement(&MediaSelection::new(&next, &player, true)));
        let next = next.updated(&json!({"audio_hires":true})).unwrap();
        assert!(!selected.requires_replacement(&MediaSelection::new(&next, &player, true)));
        let unknown = PlayerMedia::default();
        assert!(unknown.usable());
        assert!(
            MediaSelection::new(&policy, &unknown, true)
                .avc_cap
                .is_empty()
        );
        let incomplete =
            PlayerMedia::reported(&json!({"hevc_supported":false,"avc_supported":true})).unwrap();
        assert_eq!(incomplete.avc_quality_cap, "360P 流畅");
        // On a phone only a lower limit than the chosen quality counts.
        assert_eq!(MediaSelection::new(&policy, &player, false), selected);
        let before = MediaSelection::new(&policy, &unknown, false);
        assert_eq!(before.avc_cap, policy.video_quality);
        for index in [0, 1] {
            let capable = PlayerMedia::reported(
                &json!({"hevc_supported":false,"avc_supported":true,"max_avc_quality_index":index}),
            )
            .unwrap();
            assert_eq!(MediaSelection::new(&policy, &capable, false), before);
        }
    }

    #[test]
    fn quality_and_hires_wait_for_new_attempts_but_executor_and_decoder_changes_replace() {
        let policy = CachePolicy::default();
        let player = PlayerMedia::reported(
            &json!({"hevc_supported":false,"avc_supported":true,"max_avc_quality_index":0}),
        )
        .unwrap();
        let captured = MediaSelection::new(&policy, &player, true);
        for patch in [
            json!({"audio_hires":false}),
            json!({"video_quality":"360P 流畅"}),
            json!({"video_quality":"720P 高清","audio_hires":false}),
        ] {
            let next = MediaSelection::new(&policy.updated(&patch).unwrap(), &player, true);
            assert_ne!(next, captured);
            assert!(!next.requires_replacement(&captured));
        }
        let changed_source = MediaSelection::new(
            &policy
                .updated(&json!({"download_source":"bbdown"}))
                .unwrap(),
            &player,
            true,
        );
        assert!(changed_source.requires_replacement(&captured));
        let restricted_player = PlayerMedia::reported(
            &json!({"hevc_supported":false,"avc_supported":true,"max_avc_quality_index":4}),
        )
        .unwrap();
        let restricted = MediaSelection::new(&policy, &restricted_player, true);
        assert!(restricted.requires_replacement(&captured));
    }

    #[test]
    fn roundtrip_replacement_and_corrupt_preferences_fail_closed() {
        let directory = std::env::temp_dir().join(format!(
            "bilikara-preferences-{}-{}",
            std::process::id(),
            now()
        ));
        fs::create_dir_all(&directory).unwrap();
        let defaults = load(&directory, false).unwrap().cache;
        assert_eq!(defaults, CachePolicy::default());
        assert_eq!(defaults.video_quality, "1080P 高帧率");
        assert!(defaults.audio_hires);
        assert_eq!(load(&directory, false).unwrap().language, None);
        let next = CachePolicy::default()
            .updated(&json!({"max_cache_items":4,"video_quality":"720P 高清","audio_hires":false}))
            .unwrap();
        save(
            &directory,
            &CachePolicy::default(),
            Some(UiLanguage::Ja),
            false,
            false,
            "",
        )
        .unwrap();
        save(&directory, &next, Some(UiLanguage::Ja), true, true, "").unwrap();
        assert!(load(&directory, false).unwrap().network_diagnostics);
        assert!(load(&directory, false).unwrap().purek_auto_discovery);
        assert_eq!(load(&directory, false).unwrap().cache, next);
        assert_eq!(
            load(&directory, false).unwrap().language,
            Some(UiLanguage::Ja)
        );
        // Existing Alpha preferences have no language field; retain their cache.
        fs::write(
            directory.join("native-preferences.json"),
            json!({"schema_version":1,"cache":next}).to_string(),
        )
        .unwrap();
        assert_eq!(load(&directory, false).unwrap().language, None);
        assert_eq!(load(&directory, false).unwrap().cache, next);
        for source in ["bbdown", "downkyi"] {
            let selected = next.updated(&json!({"download_source":source})).unwrap();
            save(&directory, &selected, None, false, false, "").unwrap();
            assert_eq!(load(&directory, true).unwrap().cache, selected);
            assert!(load(&directory, false).is_err());
        }
        let mut invalid = next.clone();
        invalid.download_source = "unknown-executor".into();
        save(&directory, &invalid, None, false, false, "").unwrap();
        assert!(load(&directory, true).is_err());
        fs::write(directory.join("native-preferences.json"), b"invalid").unwrap();
        assert!(load(&directory, false).is_err());
        assert_eq!(
            fs::read(directory.join("native-preferences.json")).unwrap(),
            b"invalid"
        );
        fs::remove_dir_all(directory).unwrap();
    }
}

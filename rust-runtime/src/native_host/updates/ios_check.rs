// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! iOS release metadata only. The installed version comes from the native
//! shell; an HTTP request cannot choose it, a source URL or an installer.
use super::*;

pub(super) fn idle() -> Value {
    let mut status = base("", false);
    status["state"] = json!("idle");
    status["updated_at"] = json!(0);
    status
}

fn base(current: &str, preview: bool) -> Value {
    json!({
        "state":"checking", "supported":true, "operation":"check",
        "include_preview":preview, "current_version":current,
        "latest_version":"", "release_url":"https://github.com/VZRXS/bilikara/releases",
        "update_action":"no_action", "update_reason":"", "eligible_update":false,
        "update_available":false, "switch_to_release_available":false,
        "update_installable":false, "auto_update_supported":false,
        "platform_auto_update_supported":false, "manual_download_only":true,
        "requires_recheck":false, "message":"", "error":"", "updated_at":now()
    })
}

fn failure(current: &str, preview: bool, error: &ApiError) -> Value {
    let mut status = base(current, preview);
    status["state"] = json!("failed");
    status["update_reason"] = json!("check_failed");
    status["message"] = json!(error.message);
    status["error"] = json!(error.message);
    status
}

fn check_request(path: &str, body: &Value) -> Result<bool, ApiError> {
    if path != "/api/app/update/check" {
        return Err(ApiError::new(
            501,
            "ios_update_install_unavailable",
            "iOS 仅检查 GitHub 发布版本，请自行下载并安装更新",
        ));
    }
    body["include_preview"]
        .as_bool()
        .ok_or_else(|| ApiError::invalid("更新频道参数无效"))
}

fn decide(payload: &Value, current: &str, preview: bool) -> Result<Value, ApiError> {
    let entries: Vec<&Value> = match payload {
        Value::Array(items) => items.iter().take(30).collect(),
        Value::Object(_) => vec![payload],
        _ => return Err(desktop_failed(DESKTOP_SCHEMA_ERROR)),
    };
    let releases: Vec<(&Value, String)> = entries
        .into_iter()
        .filter_map(|release| release_tag(release).map(|tag| (release, tag)))
        .collect();
    let decision = decide_release_update(&ReleaseSelectionRequest {
        current_version: current.to_owned(),
        include_preview: preview,
        releases: releases
            .iter()
            .map(|(release, tag)| ReleaseCandidate {
                tag_name: tag.clone(),
                draft: release["draft"].as_bool().unwrap_or(true),
                prerelease: release["prerelease"].as_bool().unwrap_or(false),
            })
            .collect(),
    })
    .map_err(|_| desktop_failed(DESKTOP_SCHEMA_ERROR))?;
    let ReleaseSelection::Selected { selected_index } = decision.selection else {
        // No comparable published version is not evidence that this build is
        // current. In particular, malformed metadata must not report success.
        return Err(desktop_failed(
            "没有找到可比较的 GitHub 发布版本，请稍后重试",
        ));
    };
    let (_, tag) = &releases[selected_index];
    let eligible = decision.action != UpdateAction::NoAction;
    let mut status = base(current, preview);
    status["state"] = json!(if eligible { "available" } else { "up_to_date" });
    status["latest_version"] = json!(tag);
    status["release_url"] = json!(format!("{RELEASE_TAG_PREFIX}{tag}"));
    status["update_action"] = json!(decision.action);
    status["update_reason"] = json!(decision.reason);
    status["eligible_update"] = json!(eligible);
    status["update_available"] = json!(decision.action == UpdateAction::NormalUpgrade);
    status["switch_to_release_available"] = json!(matches!(
        decision.action,
        UpdateAction::PreviewToStable
            | UpdateAction::DevelopmentToStable
            | UpdateAction::DevelopmentToPreview
    ));
    status["message"] = json!(if eligible {
        format!(
            "GitHub 已发布 {tag}；可前往发布页面查看内容。若提供 unsigned IPA，需自行签名和安装。"
        )
    } else {
        format!("当前版本 {current} 已是所选频道的最新版本。")
    });
    Ok(status)
}

fn plan(
    current: &str,
    preview: bool,
    fetch_release: impl FnOnce(&str) -> Result<Value, ApiError>,
) -> Result<Value, ApiError> {
    // GitHub /latest omits drafts and prereleases. Preview uses the bounded
    // release list and the same shared channel/version policy as other Hosts.
    let source = if preview { GITHUB } else { DESKTOP_STABLE[0] };
    decide(&fetch_release(source)?, current, preview)
}

pub(super) fn route(
    context: &Arc<HostContext>,
    path: &str,
    body: &Value,
) -> Result<Value, ApiError> {
    let preview = check_request(path, body)?;
    let (operation, current) = with_app(|app| {
        let session = app.native();
        if session.updates.busy() {
            return Err(ApiError::new(409, "update_busy", "更新检查正在进行"));
        }
        let current = session.installed_app_version().unwrap_or_default();
        session.updates.operation += 1;
        session.updates.package = None;
        session.updates.status = base(&current, preview);
        session.revision += 1;
        Ok((session.updates.operation, current))
    })?;
    // Bounded network I/O runs outside the shared AppState lock.
    let result = plan(&current, preview, fetch_desktop);
    with_app(|app| {
        if context.stop.load(Ordering::Acquire) {
            return Err(ApiError::new(503, "stopped", "Host 已停止"));
        }
        let session = app.native();
        if session.updates.operation != operation {
            return Err(ApiError::new(409, "stale_update", "更新检查已失效"));
        }
        session.updates.status = result.unwrap_or_else(|error| failure(&current, preview, &error));
        session.revision += 1;
        Ok(session.updates.snapshot())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn release(tag: &str, preview: bool) -> Value {
        json!({"tag_name":tag,"html_url":format!("{RELEASE_TAG_PREFIX}{tag}"),"draft":false,"prerelease":preview,"assets":[]})
    }

    #[test]
    fn ios_checks_versions_without_requiring_ipa_assets_or_install_capability() {
        let newer = decide(&release("v0.9.1", false), "0.9.0", false).unwrap();
        assert_eq!(newer["state"], "available");
        assert_eq!(newer["eligible_update"], true);
        assert_eq!(newer["current_version"], "0.9.0");
        assert_eq!(
            newer["release_url"],
            "https://github.com/VZRXS/bilikara/releases/tag/v0.9.1"
        );
        for key in [
            "update_installable",
            "auto_update_supported",
            "platform_auto_update_supported",
        ] {
            assert_eq!(newer[key], false, "{key}");
        }
        assert_eq!(newer["manual_download_only"], true);
        assert_eq!(
            decide(&release("v0.9.0", false), "0.9.0", false).unwrap()["state"],
            "up_to_date"
        );
        assert_eq!(
            decide(&release("v0.8.0", false), "0.9.0", false).unwrap()["eligible_update"],
            false
        );
    }

    #[test]
    fn ios_uses_shared_preview_policy_and_fixed_github_sources() {
        let payload = json!([release("v0.9.1-preview.2", true), release("v0.9.0", false)]);
        let stable = plan("0.9.0", false, |url| {
            assert_eq!(
                url,
                "https://api.github.com/repos/VZRXS/bilikara/releases/latest"
            );
            Ok(payload.clone())
        })
        .unwrap();
        assert_eq!(stable["eligible_update"], false);
        let preview = plan("0.9.0", true, |url| {
            assert_eq!(url, GITHUB);
            Ok(payload)
        })
        .unwrap();
        assert_eq!(preview["latest_version"], "v0.9.1-preview.2");
        assert_eq!(preview["eligible_update"], true);
    }

    #[test]
    fn ios_rejects_installers_untrusted_links_and_unusable_metadata() {
        for path in [
            "/api/app/update/install",
            "/api/app/update/finish",
            "/api/app/update/cancel",
        ] {
            assert_eq!(
                check_request(path, &json!({"include_preview":false}))
                    .unwrap_err()
                    .code,
                "ios_update_install_unavailable"
            );
        }
        assert!(check_request("/api/app/update/check", &json!({})).is_err());
        assert!(check_request("/api/app/update/check", &json!({"include_preview":"yes"})).is_err());
        let mut other = release("v9.0.0", false);
        other["html_url"] = json!("https://example.org/release");
        let mut draft = release("v9.0.0", false);
        draft["draft"] = json!(true);
        for invalid in [json!(null), json!([]), other, draft] {
            assert!(decide(&invalid, "0.9.0", false).is_err());
        }
        let error = plan("0.9.0", false, |_| {
            Err(desktop_failed(DESKTOP_NETWORK_ERROR))
        })
        .unwrap_err();
        let failed = failure("0.9.0", false, &error);
        assert_eq!(failed["state"], "failed");
        assert_eq!(failed["eligible_update"], false);
        assert_eq!(failed["auto_update_supported"], false);
    }
}

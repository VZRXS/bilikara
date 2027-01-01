// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! One desktop update operation, owned by the existing Host and AppState.
use super::*;
use crate::native_host::local_video::protection::{self, Operation};
use crate::update_installer::native::{Installation, Prepared};
use std::sync::atomic::AtomicU8;

const MAX_PACKAGE: u64 = 1024 * 1024 * 1024;
const WORKING: u8 = 0;
const PREPARED: u8 = 1;
const ACTIVATING: u8 = 2;
const COMMITTED: u8 = 3;
const CANCELLED: u8 = 4;

#[derive(Clone)]
pub(super) struct Job {
    phase: Arc<AtomicU8>,
    prepared: Option<Prepared>,
    session_generation: u64,
}
impl Job {
    pub(super) fn cancel(&self) {
        self.phase.store(CANCELLED, Ordering::Release);
    }
}

#[cfg(test)]
pub(super) static DOWNLOAD_OVERRIDE: std::sync::Mutex<Option<Vec<String>>> =
    std::sync::Mutex::new(None);

/// Metadata is not an installability proof. Retain a bounded, digest-bound
/// candidate, then inspect its actual native layout before activation.
pub(super) fn package(payload: &Value, status: &Value) -> Option<Value> {
    if status["eligible_update"] != true {
        return None;
    }
    let releases: Vec<&Value> = if let Some(array) = payload.as_array() {
        array.iter().collect()
    } else {
        vec![payload]
    };
    let release = releases
        .into_iter()
        .find(|r| r["tag_name"] == status["latest_version"])?;
    let name = status["asset_name"].as_str()?;
    if name.len() > 200
        || !name.ends_with(".zip")
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return None;
    }
    let asset = release["assets"]
        .as_array()?
        .iter()
        .find(|a| a["name"] == name)?;
    let bytes = asset["size"]
        .as_u64()
        .filter(|n| (1..=MAX_PACKAGE).contains(n))?;
    let hash = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(
        json!({"name":name,"bytes":bytes,"sha256":hash.to_lowercase(),"tag":status["latest_version"]}),
    )
}

fn candidates(package: &Value) -> Vec<crate::DownloadCandidate> {
    #[cfg(test)]
    if let Some(urls) = DOWNLOAD_OVERRIDE.lock().unwrap().clone() {
        return urls
            .into_iter()
            .map(|url| crate::DownloadCandidate {
                url,
                headers: vec![],
            })
            .collect();
    }
    let tag = package["tag"].as_str().unwrap_or_default();
    let name = package["name"].as_str().unwrap_or_default();
    let planned =
        bilikara_rust::plan_update_download_candidates(&bilikara_rust::UpdateDownloadPlanRequest {
            candidates: vec![
                bilikara_rust::UpdateCandidateInput {
                    original_index: 0,
                    source: bilikara_rust::UpdateCandidateSource::Primary,
                    url: format!(
                        "https://github.com/VZRXS/bilikara/releases/download/{tag}/{name}"
                    ),
                },
                bilikara_rust::UpdateCandidateInput {
                    original_index: 1,
                    source: bilikara_rust::UpdateCandidateSource::DerivedMirror,
                    url: format!(
                        "https://api.kevinx96.icu/bilikara/releases/download/{tag}/{name}"
                    ),
                },
            ],
            proxy: crate::native_host::environment::download_proxy(),
        })
        .expect("fixed candidate identities");
    planned
        .candidates
        .into_iter()
        .map(|c| crate::DownloadCandidate {
            url: c.url,
            headers: vec![],
        })
        .collect()
}

/// A path as users know it: canonical Windows roots are verbatim `\\?\C:\...`.
pub(crate) fn display_path(path: &str) -> String {
    match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_owned(),
        Some(rest) => rest
            .strip_prefix(r"UNC\")
            .map_or_else(|| path.to_owned(), |share| format!(r"\\{share}")),
        None => path.to_owned(),
    }
}

/// Consume the outcome a previous helper kept under the data root, once, at
/// desktop Host start. Its log stays for diagnosis; malformed markers are
/// ignored rather than reported as an update result. Cleanup waits for the
/// updater's workspace lease; publishing a result does not mean it has exited.
pub(crate) fn take_last_result(
    data: &std::path::Path,
    workspaces: Option<&std::path::Path>,
) -> Option<Value> {
    let reports = crate::update_installer::native::reports(data);
    let marker = reports.join("last-result.txt");
    let mut text = String::new();
    std::fs::File::open(&marker)
        .ok()?
        .take(512)
        .read_to_string(&mut text)
        .ok()?;
    let field = |key: &str| {
        text.lines()
            .find_map(|line| line.trim_end_matches('\r').strip_prefix(key))
            .map(str::to_owned)
    };
    let cleanup = field("operation=")
        .filter(|name| {
            name.starts_with("update-")
                && name.len() <= 96
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        })
        .and_then(|operation| workspaces.map(|parent| parent.join(operation)));
    let mut targets = vec![reports.as_path(), marker.as_path()];
    targets.extend(cleanup.as_deref());
    if let Err(error) = protection::check_paths(data, &targets, Operation::Replace) {
        return Some(json!({"operation":"","result":"failed","error":error.code(),"log":null}));
    }
    let _ = std::fs::remove_file(&marker);
    let (operation, result) = (field("operation=")?, field("result=")?);
    if operation.is_empty()
        || operation.len() > 96
        || !operation
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        || !matches!(result.as_str(), "installed" | "failed" | "owners_running")
    {
        return None;
    }
    if let Some(workspace) = workspaces.map(|parent| parent.join(&operation))
        && operation.starts_with("update-")
        && workspace
            .join(crate::update_installer::apply::PLAN_FILE)
            .is_file()
    {
        let cleanup_reports = reports.clone();
        let data = data.to_owned();
        let _ = std::thread::Builder::new()
            .name("update-cleanup".into())
            .spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                loop {
                    if protection::check_path(&data, &workspace, Operation::Replace).is_err() {
                        break;
                    }
                    match crate::update_installer::apply::cleanup_workspace(
                        &workspace,
                        &cleanup_reports,
                    ) {
                        Err(error)
                            if (error.kind() == std::io::ErrorKind::WouldBlock
                                || error.raw_os_error()
                                    == fs2::lock_contended_error().raw_os_error())
                                && std::time::Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        _ => break,
                    }
                }
            });
    }
    let log = reports.join(format!("{operation}.log"));
    let mut result = json!({
        "operation": operation,
        "result": result,
        "log": log.is_file().then(|| display_path(&log.to_string_lossy())),
    });
    if field("relaunch=").as_deref() == Some("failed") {
        result["relaunch_failed"] = json!(true);
    }
    Some(result)
}

fn current(context: &HostContext, operation: u64, phase: &AtomicU8) -> bool {
    if context.stop.load(Ordering::Acquire) || phase.load(Ordering::Acquire) >= ACTIVATING {
        return false;
    }
    with_app(|app| {
        let generation = app.native_core_snapshot()?.session_generation;
        let update = &app.native().updates;
        Ok(update.operation == operation
            && update.install.as_ref().is_some_and(|job| {
                job.session_generation == generation && std::ptr::eq(job.phase.as_ref(), phase)
            }))
    })
    .unwrap_or(false)
}
fn failure(message: impl Into<String>) -> ApiError {
    ApiError::new(400, "update_install_failed", message)
}

pub(super) fn start(context: &Arc<HostContext>, body: &Value) -> Result<Value, ApiError> {
    if context.stop.load(Ordering::Acquire) {
        return Err(failure("Host 已停止"));
    }
    let installation = context
        .desktop_installation
        .clone()
        .ok_or_else(|| ApiError::new(409, "manual_update", "当前启动方式只支持检查和手动更新"))?;
    if !installation.permits_data_directory(&context.directory) {
        return Err(failure(
            "安装目录内仅支持 runtime/data（兼容旧 native）数据目录的自动更新；自定义目录请手动更新并保留数据",
        ));
    }
    if body.as_object().is_none_or(|m| m.len() != 1) || !body["include_preview"].is_boolean() {
        return Err(ApiError::invalid("安装只接受已检查的更新频道"));
    }
    protection::update(&context.directory, &installation.root, None)?;
    let phase = Arc::new(AtomicU8::new(WORKING));
    let (operation, package, status) = with_app(|app| {
        let session_generation = app.native_core_snapshot()?.session_generation;
        let session = app.native();
        let update = &mut session.updates;
        if update.busy() {
            return Err(ApiError::new(409, "update_busy", "更新操作正在进行"));
        }
        if body["include_preview"] != update.status["include_preview"] {
            return Err(ApiError::invalid("更新频道已更改，请重新检查"));
        }
        let package = update
            .package
            .clone()
            .ok_or_else(|| ApiError::invalid("请先检查包含完整性信息的原生更新包"))?;
        update.operation += 1;
        update.install = Some(Job {
            phase: phase.clone(),
            prepared: None,
            session_generation,
        });
        update.status["operation"] = json!(update.operation);
        update.status["state"] = json!("downloading");
        update.status["error"] = json!("");
        update.status["cancellable"] = json!(true);
        update.status["message"] = json!("正在下载更新；验证原生包后将关闭并重新启动应用");
        update.status["updated_at"] = json!(now());
        session.revision += 1;
        Ok((update.operation, package, update.snapshot()))
    })?;
    let worker = context.clone();
    let worker_phase = phase.clone();
    if context
        .spawn("desktop-update", move || {
            run(worker, installation, package, operation, worker_phase)
        })
        .is_err()
    {
        phase.store(CANCELLED, Ordering::Release);
        with_app(|app| {
            let session = app.native();
            if session.updates.operation == operation {
                session.updates.install = None;
                session.updates.status["state"] = json!("failed");
                session.updates.status["error"] = json!("Host 无法启动更新任务");
                session.revision += 1;
            }
            Ok(())
        })?;
        return Err(failure("Host 无法启动更新任务"));
    }
    Ok(status)
}

fn run(
    context: Arc<HostContext>,
    installation: Installation,
    package: Value,
    operation: u64,
    phase: Arc<AtomicU8>,
) {
    let workspace = installation
        .update_workspace_parent(&context.directory)
        .join(format!(
            "update-{}",
            token().unwrap_or_else(|_| format!("{operation}"))
        ));
    let mut created = false;
    let result = (|| {
        protection::update(&context.directory, &installation.root, Some(&workspace))?;
        std::fs::create_dir(&workspace).map_err(|_| failure("无法创建更新暂存目录"))?;
        created = true;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&workspace, std::fs::Permissions::from_mode(0o700))
                .map_err(|_| failure("无法保护更新暂存目录"))?;
        }
        let archive = workspace.join("update.zip");
        let expected = package["bytes"]
            .as_u64()
            .ok_or_else(|| failure("更新大小无效"))?;
        // Only a package with this size and digest comes back; other bytes from
        // one source leave the turn to the next.
        crate::http_downloader::download_release_to_path(
            &crate::DownloadRequest {
                schema_version: 1,
                candidates: candidates(&package),
                destination: archive.clone(),
                connect_timeout_ms: 10_000,
                request_timeout_ms: 30_000,
                attempts_per_candidate: 1,
            },
            (expected, package["sha256"].as_str().unwrap_or_default()),
            crate::native_host::environment::download_proxy().is_some(),
            // Cancel and a stopping Host end every wait, the sample included.
            &|| context.stop.load(Ordering::Acquire) || phase.load(Ordering::Acquire) >= ACTIVATING,
            |progress| {
                if !current(&context, operation, &phase) {
                    return false;
                }
                with_app(|app| {
                    let session = app.native();
                    if session.updates.operation != operation {
                        return Ok(false);
                    }
                    let status = &mut session.updates.status;
                    status["downloaded_bytes"] = json!(progress.downloaded_bytes);
                    status["total_bytes"] = json!(expected);
                    status["updated_at"] = json!(now());
                    session.revision += 1;
                    Ok(true)
                })
                .unwrap_or(false)
            },
        )
        .map_err(|error| {
            failure(match error.kind {
                crate::DownloadErrorKind::SizeLimit => "更新包超过声明的大小限制",
                crate::DownloadErrorKind::DigestMismatch => "更新包 SHA-256 校验失败",
                _ => "更新下载未完成或已取消，可重新检查后重试",
            })
        })?;
        with_app(|app| {
            let session = app.native();
            if session.updates.operation != operation {
                return Err(failure("更新已失效"));
            }
            session.updates.status["state"] = json!("installing");
            session.updates.status["message"] = json!("正在验证并准备原生桌面包");
            session.updates.status["updated_at"] = json!(now());
            session.revision += 1;
            Ok(())
        })?;
        protection::update(&context.directory, &installation.root, Some(&workspace))?;
        let prepared = crate::update_installer::native::prepare(
            &installation,
            &archive,
            &workspace,
            &context.directory,
            package["tag"].as_str().unwrap_or_default(),
            || current(&context, operation, &phase),
        )
        .map_err(|e| failure(e.message))?;
        with_app(|app| {
            let generation = app.native_core_snapshot()?.session_generation;
            let session = app.native();
            if context.stop.load(Ordering::Acquire)
                || session
                    .updates
                    .install
                    .as_ref()
                    .is_none_or(|job| job.session_generation != generation)
                || session.updates.operation != operation
                || phase.load(Ordering::Acquire) != WORKING
            {
                return Err(failure("更新已失效"));
            }
            session
                .updates
                .install
                .as_mut()
                .ok_or_else(|| failure("更新已失效"))?
                .prepared = Some(prepared);
            phase.store(PREPARED, Ordering::Release);
            session.updates.status["state"] = json!("prepared");
            session.updates.status["update_installable"] = json!(true);
            session.updates.status["message"] = json!("原生更新包已验证，等待桌面重启");
            session.updates.status["updated_at"] = json!(now());
            session.revision += 1;
            Ok(())
        })?;
        while phase.load(Ordering::Acquire) < COMMITTED {
            if context.stop.load(Ordering::Acquire) && phase.load(Ordering::Acquire) != ACTIVATING {
                phase.store(CANCELLED, Ordering::Release);
                return Err(failure("会话已更换或 Host 已停止，更新未激活"));
            }
            thread::park_timeout(Duration::from_millis(50));
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = with_app(|app| {
            let session = app.native();
            if !context.stop.load(Ordering::Acquire) && session.updates.operation == operation {
                session.updates.status["state"] = json!("failed");
                session.updates.status["error"] = json!(error.message);
                session.updates.status["message"] = session.updates.status["error"].clone();
                session.updates.status["cancellable"] = json!(false);
                session.updates.status["updated_at"] = json!(now());
                session.updates.install = None;
                session.revision += 1;
            }
            Ok(())
        });
    }
    // Cleanup and archive I/O are never performed while holding AppState.
    if created
        && phase.load(Ordering::Acquire) != COMMITTED
        && protection::check_path(&context.directory, &workspace, Operation::Replace).is_ok()
    {
        let _ = std::fs::remove_dir_all(workspace);
    }
    #[cfg(test)]
    if let Some(sender) = COMPLETIONS.lock().unwrap().as_ref() {
        let _ = sender.send(operation);
    }
}

pub(super) fn cancel() -> Result<Value, ApiError> {
    with_app(|app| {
        let session = app.native();
        let update = &mut session.updates;
        if let Some(job) = &update.install {
            if matches!(job.phase.load(Ordering::Acquire), ACTIVATING | COMMITTED) {
                return Err(ApiError::new(
                    409,
                    "update_committed",
                    "更新替换已提交，无法安全取消",
                ));
            }
            job.cancel();
        }
        update.install = None;
        update.operation += 1;
        update.status["state"] = json!("idle");
        update.status["cancellable"] = json!(false);
        update.status["auto_update_supported"] = json!(false);
        update.status["update_installable"] = json!(false);
        update.status["requires_recheck"] = json!(true);
        update.status["message"] = json!("更新已取消，原安装未修改");
        update.status["updated_at"] = json!(now());
        update.package = None;
        session.revision += 1;
        Ok(update.snapshot())
    })
}

/// Only the shell's private bootstrap token can enter this transition. Neither
/// browser paths/commands nor a forged native capability can launch a helper.
#[cfg(test)]
pub(super) static COMPLETIONS: std::sync::Mutex<Option<std::sync::mpsc::Sender<u64>>> =
    std::sync::Mutex::new(None);
#[cfg(test)]
pub(super) static LAUNCH_INTENTS: std::sync::Mutex<Option<Vec<Vec<String>>>> =
    std::sync::Mutex::new(None);

fn launch(command: Vec<String>) -> Result<(), crate::UpdateInstallerError> {
    #[cfg(test)]
    if let Some(intents) = LAUNCH_INTENTS.lock().unwrap().as_mut() {
        intents.push(command);
        return Ok(());
    }
    crate::update_installer::launch_update_helper(&crate::LaunchUpdateHelperRequest { command })
}
pub(super) fn activate(context: &HostContext, operation: u64) -> Result<(), ApiError> {
    // Read the immutable prepared command first. Do filesystem work outside
    // the application lock, then revalidate the operation and generation.
    let workspace = with_app(|app| {
        let update = &app.native().updates;
        Ok(update
            .install
            .as_ref()
            .filter(|job| {
                update.operation == operation && job.phase.load(Ordering::Acquire) == PREPARED
            })
            .and_then(|job| job.prepared.as_ref()?.command.first())
            .and_then(|cmd| std::path::Path::new(cmd).parent())
            .map(std::path::Path::to_owned))
    })?;
    if let (Some(installation), Some(work)) = (&context.desktop_installation, workspace.as_deref())
    {
        protection::update(&context.directory, &installation.root, Some(work))?;
    }
    let prepared = with_app(|app| {
        if context.stop.load(Ordering::Acquire) {
            return Err(failure("Host 已停止"));
        }
        let generation = app.native_core_snapshot()?.session_generation;
        let session = app.native();
        let update = &mut session.updates;
        if update.operation != operation {
            return Err(ApiError::new(409, "stale_update", "更新已失效"));
        }
        let job = update
            .install
            .as_ref()
            .ok_or_else(|| failure("没有已准备的更新"))?;
        if job.session_generation != generation {
            return Err(failure("本场会话已更换，更新已失效"));
        }
        if job.phase.load(Ordering::Acquire) == COMMITTED {
            return Ok(None);
        }
        if job.phase.load(Ordering::Acquire) != PREPARED {
            return Err(ApiError::new(409, "update_busy", "更新未准备或已提交"));
        }
        let prepared = job.prepared.clone().ok_or_else(|| failure("更新未准备"))?;
        if workspace.is_none()
            || workspace.as_deref()
                != prepared
                    .command
                    .first()
                    .and_then(|cmd| std::path::Path::new(cmd).parent())
        {
            // Preparing can finish between the two state reads. Never launch
            // a command for a workspace the preflight did not cover.
            return Err(ApiError::new(409, "update_busy", "更新未准备或已提交"));
        }
        job.phase.store(ACTIVATING, Ordering::Release);
        update.status["state"] = json!("restarting");
        update.status["cancellable"] = json!(false);
        update.status["message"] = json!("正在等待独立更新程序就绪");
        session.revision += 1;
        Ok(Some((prepared, job.phase.clone())))
    })?;
    let Some((prepared, phase)) = prepared else {
        return Ok(());
    };
    let result = launch(prepared.command);
    if let Err(error) = result {
        let message = format!(
            "无法启动独立更新程序，应用继续运行，原安装未修改：{}",
            error.message
        );
        let _ = with_app(|app| {
            let session = app.native();
            if session.updates.operation == operation {
                session.updates.status["state"] = json!("failed");
                session.updates.status["error"] = json!(message);
                session.updates.status["message"] = json!(message);
                session.updates.status["update_installable"] = json!(false);
                session.updates.status["requires_recheck"] = json!(true);
                session.updates.status["updated_at"] = json!(now());
                session.updates.install = None;
                session.updates.package = None;
                session.revision += 1;
            }
            Ok(())
        });
        phase.store(CANCELLED, Ordering::Release);
        return Err(failure(message));
    }
    phase.store(COMMITTED, Ordering::Release);
    Ok(())
}

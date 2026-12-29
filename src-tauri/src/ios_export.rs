// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! UIKit Files/share adapter. Rust owns selection/rendering; UIKit owns the
//! destination. No caller path, URL, cookie or record crosses the WK bridge.
use crate::{
    ios_bridge_policy::{
        DiagnosticFormat, ExportOptions, HostFramePolicy, ShareAnchor, export_failure_message,
    },
    ios_platform::{HostWebView, reply_data},
};
use bilikara_runtime::native_host::{NativeJsonClient, NativeJsonRequest, NativePlaylistExporter};
use block2::RcBlock;
use objc2::{
    DefinedClass, MainThreadOnly, Message, define_class, msg_send,
    rc::{Retained, Weak},
    runtime::{AnyObject, Bool, NSObject, ProtocolObject},
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSError, NSObjectProtocol, NSOperationQueue, NSPoint as CGPoint,
    NSRect as CGRect, NSSize as CGSize, NSURL,
};
use objc2_ui_kit::{
    UIActivityType, UIActivityViewController, UIDocumentPickerDelegate,
    UIDocumentPickerViewController, UIPopoverArrowDirection, UIViewController,
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::Mutex,
};

struct Output {
    directory: PathBuf,
    file: PathBuf,
}
impl Drop for Output {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
struct Job {
    document: String,
    id: u32,
    view: Weak<HostWebView>,
    policy: HostFramePolicy,
    delivery: Delivery,
    sheet: Option<Sheet>,
    output: Option<Output>,
}
#[derive(Clone, Copy)]
pub(crate) enum Delivery {
    Save,
    Share(Option<ShareAnchor>),
}
#[derive(Clone)]
enum Sheet {
    Files {
        picker: Retained<UIDocumentPickerViewController>,
        _delegate: Retained<SaveDelegate>,
    },
    Share(Retained<UIActivityViewController>),
}
impl Sheet {
    fn controller(&self) -> &UIViewController {
        match self {
            Self::Files { picker, .. } => picker,
            Self::Share(sheet) => sheet,
        }
    }
    fn detach(&self) {
        match self {
            Self::Files { picker, .. } => picker.setDelegate(None),
            Self::Share(sheet) => unsafe {
                sheet.setCompletionWithItemsHandler(std::ptr::null_mut());
            },
        }
    }
}
thread_local! { static JOB: RefCell<Option<Job>> = const { RefCell::new(None) }; }
struct DelegateIvars {
    document: String,
    id: u32,
}
define_class!(
    #[unsafe(super(NSObject))]
    #[name = "BilikaraExportSaveDelegate"]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    struct SaveDelegate;
    unsafe impl NSObjectProtocol for SaveDelegate {}
    unsafe impl UIDocumentPickerDelegate for SaveDelegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn picked(&self, _picker: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            let _keep_alive = self.retain();
            finish(
                &self.ivars().document,
                self.ivars().id,
                if urls.count() > 0 { "saved" } else { "failed" },
                (urls.count() == 0).then_some("系统保存没有返回文件位置，请重试"),
            );
        }
        #[unsafe(method(documentPickerWasCancelled:))]
        fn cancelled(&self, _picker: &UIDocumentPickerViewController) {
            let _keep_alive = self.retain();
            finish(&self.ivars().document, self.ivars().id, "cancelled", None);
        }
    }
);

fn notify(job: &Job, status: &str, error: Option<&str>) {
    let Some(view) = job.view.load() else {
        return;
    };
    let Some(url) = (unsafe { view.url() }).and_then(|v| v.absoluteString()) else {
        return;
    };
    if job
        .policy
        .allows(true, true, &url.to_string(), &url.to_string())
    {
        reply_data(
            &view,
            &job.document,
            job.id,
            Some(serde_json::json!({
                "status": status, "errorCode": error.map(|_| "ios_export_failed"), "errorMessage": error
            })),
        );
    }
}
fn finish(document: &str, id: u32, status: &str, error: Option<&str>) {
    let job = JOB.with(|cell| {
        let mut slot = cell.borrow_mut();
        if !slot
            .as_ref()
            .is_some_and(|j| j.document == document && j.id == id)
        {
            return None;
        }
        slot.take()
    });
    if let Some(job) = job {
        notify(&job, status, error);
    }
}
pub(crate) fn busy() -> bool {
    JOB.with(|cell| cell.borrow().is_some())
}

fn owned_directory(name: &str) -> bool {
    name.strip_prefix("export-")
        .and_then(|n| n.split_once('-'))
        .is_some_and(|(doc, id)| {
            doc.len() == 32
                && doc.bytes().all(|b| b.is_ascii_hexdigit())
                && id.parse::<u32>().is_ok()
        })
}
/// Marks a directory, and with it everything inside, as not part of iCloud and computer backups.
pub(crate) fn keep_out_of_backups(directory: &Path) {
    let Some(path) = directory.to_str() else {
        return;
    };
    let url = NSURL::fileURLWithPath(&objc2_foundation::NSString::from_str(path));
    // SAFETY: the value of this key is a boolean number.
    if let Err(error) = unsafe {
        url.setResourceValue_forKey_error(
            Some(&objc2_foundation::NSNumber::numberWithBool(true)),
            objc2_foundation::NSURLIsExcludedFromBackupKey,
        )
    } {
        eprintln!("ios_media_backup_exclusion_failed {}", error.code());
    }
}

pub(crate) fn clean_stale(cache: &Path) {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return;
    };
    for entry in entries.flatten() {
        if owned_directory(&entry.file_name().to_string_lossy())
            && entry
                .file_type()
                .is_ok_and(|t| t.is_dir() && !t.is_symlink())
        {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}
pub(crate) enum Source {
    History(ExportOptions, NativePlaylistExporter),
    CastReport(NativeJsonClient),
    Diagnostics(NativeJsonClient, String, DiagnosticFormat),
}

fn prepare(source: Source, cache: PathBuf, document: &str, id: u32) -> Result<Output, String> {
    std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let directory = cache.join(format!("export-{document}-{id}"));
    std::fs::create_dir(&directory).map_err(|e| e.to_string())?;
    let mut output = Output {
        file: PathBuf::new(),
        directory,
    };
    match source {
        Source::History(options, exporter) => {
            let prepared = exporter.prepare(&options.format, &options.source, options.page_size)?;
            output.file = output.directory.join(&prepared.filename);
            std::fs::copy(prepared.path(), &output.file).map_err(|e| e.to_string())?;
        }
        Source::CastReport(client) => {
            let response = client.execute(NativeJsonRequest {
                method: "GET".into(),
                path: "/api/cast/self-test/download".into(),
                client_id: "ios-cast-report".into(),
                body: None,
            })?;
            if response.status != 200
                || !response.body["diagnostics"].is_object()
                || !response.body["summary"].is_string()
            {
                return Err("cast_report_unavailable".into());
            }
            output.file = output.directory.join("bilikara-cast-self-test.json");
            let bytes = serde_json::to_vec_pretty(&response.body).map_err(|e| e.to_string())?;
            std::fs::write(&output.file, bytes).map_err(|e| e.to_string())?;
        }
        Source::Diagnostics(client, token, format) => {
            output.file = output
                .directory
                .join(format!("bilikara-diagnostics.{}", format.extension()));
            let mut file = std::fs::File::create(&output.file).map_err(|e| e.to_string())?;
            client.download_diagnostic(&token, format.extension(), &mut file)?;
        }
    }
    Ok(output)
}

pub(crate) fn start(
    view: &HostWebView,
    policy: HostFramePolicy,
    document: String,
    id: u32,
    delivery: Delivery,
    source: Option<Source>,
    cache: Option<PathBuf>,
) {
    let (Some(source), Some(cache)) = (source, cache) else {
        reply_data(view, &document, id, None);
        return;
    };
    if busy() {
        reply_data(view, &document, id, None);
        return;
    }
    JOB.with(|cell| {
        *cell.borrow_mut() = Some(Job {
            document: document.clone(),
            id,
            view: Weak::new(view),
            policy,
            delivery,
            sheet: None,
            output: None,
        })
    });
    // No UIKit/ObjC objects leave the main thread. The result is handed back
    // through Foundation's main queue, then checked against the active document.
    let worker_document = document.clone();
    let spawned = std::thread::Builder::new()
        .name("bilikara-ios-export".into())
        .spawn(move || {
            let document = worker_document;
            let result = Mutex::new(Some(prepare(source, cache, &document, id)));
            let callback = RcBlock::new(move || {
                let result = result.lock().unwrap().take();
                if let Some(result) = result {
                    prepared(&document, id, result);
                }
            });
            unsafe {
                NSOperationQueue::mainQueue().addOperationWithBlock(&callback);
            }
        });
    if let Err(error) = spawned {
        eprintln!("[ios-export] stage=ios_worker status=failed error={error}");
        finish(&document, id, "failed", Some("无法准备导出文件，请重试"));
    }
}

fn prepared(document: &str, id: u32, result: Result<Output, String>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let output = match result {
        Ok(output) => output,
        Err(error) => {
            eprintln!("[ios-export] stage=ios_prepare status=failed error={error}");
            let reason = export_failure_message(&error).unwrap_or("无法准备导出文件，请重试");
            finish(document, id, "failed", Some(reason));
            return;
        }
    };
    let presenting = JOB.with(|cell| {
        let mut slot = cell.borrow_mut();
        let job = slot
            .as_mut()
            .filter(|j| j.document == document && j.id == id)?;
        let view = job.view.load()?;
        let url = unsafe { view.url() }?.absoluteString()?;
        if !job
            .policy
            .allows(true, true, &url.to_string(), &url.to_string())
        {
            return None;
        }
        let controller = view.window()?.rootViewController()?;
        if controller.presentedViewController().is_some() {
            return None;
        }
        let url =
            NSURL::fileURLWithPath(&objc2_foundation::NSString::from_str(output.file.to_str()?));
        let sheet = match job.delivery {
            Delivery::Save => {
                let picker = UIDocumentPickerViewController::initForExportingURLs_asCopy(
                    UIDocumentPickerViewController::alloc(mtm),
                    &NSArray::from_retained_slice(&[url]),
                    true,
                );
                let delegate = mtm.alloc::<SaveDelegate>().set_ivars(DelegateIvars {
                    document: document.into(),
                    id,
                });
                let delegate: Retained<SaveDelegate> = unsafe { msg_send![super(delegate), init] };
                picker.setModalInPresentation(true);
                picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                Sheet::Files {
                    picker,
                    _delegate: delegate,
                }
            }
            Delivery::Share(anchor) => {
                // NSURL is an Apple-supported activity item. It references only
                // the completed, redacted artifact in our owned cache directory.
                let items = NSArray::<AnyObject>::from_slice(&[&url]);
                let share = unsafe {
                    UIActivityViewController::initWithActivityItems_applicationActivities(
                        UIActivityViewController::alloc(mtm),
                        &items,
                        None,
                    )
                };
                let doc = document.to_owned();
                let completed = RcBlock::new(
                    move |_activity: *mut UIActivityType,
                          done: Bool,
                          _items: *mut NSArray,
                          error: *mut NSError| {
                        let status = if !error.is_null() {
                            "failed"
                        } else if done.as_bool() {
                            "shared"
                        } else {
                            "cancelled"
                        };
                        let doc = doc.clone();
                        let callback = RcBlock::new(move || {
                            finish(
                                &doc,
                                id,
                                status,
                                (status == "failed").then_some("ios_share_failed"),
                            )
                        });
                        // Retain the file through the terminal system callback;
                        // presentation alone is never reported as a completed share.
                        unsafe {
                            NSOperationQueue::mainQueue().addOperationWithBlock(&callback);
                        }
                    },
                );
                unsafe {
                    share.setCompletionWithItemsHandler(RcBlock::as_ptr(&completed));
                }
                if let Some(popover) = share.popoverPresentationController() {
                    let bounds = view.bounds();
                    if bounds.size.width < 1.0 || bounds.size.height < 1.0 {
                        return None;
                    }
                    let (rect, arrows) = if let Some(anchor) = anchor {
                        let x = (anchor.x * bounds.size.width).clamp(0.0, bounds.size.width - 1.0);
                        let y =
                            (anchor.y * bounds.size.height).clamp(0.0, bounds.size.height - 1.0);
                        (
                            CGRect::new(
                                CGPoint::new(bounds.origin.x + x, bounds.origin.y + y),
                                CGSize::new(
                                    (anchor.width * bounds.size.width)
                                        .clamp(1.0, bounds.size.width - x),
                                    (anchor.height * bounds.size.height)
                                        .clamp(1.0, bounds.size.height - y),
                                ),
                            ),
                            UIPopoverArrowDirection::Any,
                        )
                    } else {
                        (
                            CGRect::new(
                                CGPoint::new(
                                    bounds.origin.x + bounds.size.width / 2.0,
                                    bounds.origin.y + bounds.size.height / 2.0,
                                ),
                                CGSize::new(1.0, 1.0),
                            ),
                            UIPopoverArrowDirection::empty(),
                        )
                    };
                    popover.setSourceView(Some(&view));
                    popover.setSourceRect(rect);
                    popover.setPermittedArrowDirections(arrows);
                }
                Sheet::Share(share)
            }
        };
        job.sheet = Some(sheet.clone());
        job.output = Some(output);
        Some((controller, sheet))
    });
    let Some((controller, sheet)) = presenting else {
        finish(
            document,
            id,
            "failed",
            Some("ios_export_presentation_unavailable"),
        );
        return;
    };
    let doc = document.to_owned();
    let ready = RcBlock::new(move || {
        JOB.with(|cell| {
            if let Some(job) = cell
                .borrow()
                .as_ref()
                .filter(|j| j.document == doc && j.id == id)
            {
                notify(job, "choosing", None);
            }
        })
    });
    controller.presentViewController_animated_completion(sheet.controller(), true, Some(&ready));
}

pub(crate) fn cancel(document: &str, id: Option<u32>, retire: bool) {
    let job = JOB.with(|cell| {
        let mut slot = cell.borrow_mut();
        let matches = slot.as_ref().is_some_and(|j| {
            if let Some(id) = id {
                j.document == document && j.id == id
            } else {
                (j.document == document) == retire
            }
        });
        if matches { slot.take() } else { None }
    });
    if let Some(mut job) = job
        && let Some(sheet) = job.sheet.take()
    {
        sheet.detach();
        // Keep the temporary file until dismissal completes; a late worker's
        // result is dropped independently and cannot present in another page.
        let output = RefCell::new(job.output.take());
        let done = RcBlock::new(move || {
            output.borrow_mut().take();
        });
        sheet
            .controller()
            .dismissViewControllerAnimated_completion(false, Some(&done));
    }
}

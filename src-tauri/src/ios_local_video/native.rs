// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Ownership at the Objective-C boundary. See files.h for the +1 returns.
use super::{
    activity::Read,
    files::{Grant, Lease, Resolved, Result, SUCCESS, System, Target, failure},
    policy::Choice,
    unix::{self, Resource},
};
use bilikara_runtime::native_host::{
    Selection,
    local_source::{Document, Failure},
};
use objc2::rc::{Retained, autoreleasepool};
use objc2_foundation::{MainThreadMarker, NSString, NSURL};
use objc2_ui_kit::UIDocumentPickerViewController;
use std::{
    ffi::c_void,
    fs::File,
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::OnceLock,
};

#[path = "../../../rust/src/local_library/extensions.rs"]
mod extensions;

unsafe extern "C" {
    fn BKLVPicker(folder: bool, extensions: *const c_void) -> *mut c_void;
    fn BKLVDocuments() -> *mut c_void;
    fn BKLVToken(
        picked: *const c_void,
        cancelled: extern "C" fn(*const c_void) -> bool,
        context: *const c_void,
        failure: *mut i32,
    ) -> *mut c_void;
    fn BKLVResolve(
        token: *const c_void,
        stale: *mut bool,
        cancelled: extern "C" fn(*const c_void) -> bool,
        context: *const c_void,
        failure: *mut i32,
    ) -> *mut c_void;
    fn BKLVBookmark(scoped: *const c_void, failure: *mut i32) -> *mut c_void;
    fn BKLVStop(scoped: *const c_void);
    fn BKLVResource(path: *const c_void, placeholder: *mut bool, failure: *mut i32) -> *mut c_void;
    fn BKLVExclude(path: *const c_void) -> bool;
    fn BKLVInspect(
        path: *const c_void,
        visit: extern "C" fn(*mut c_void),
        context: *mut c_void,
    ) -> i32;
    fn BKLVCoordinate(
        path: *const c_void,
        content: bool,
        cancelled: extern "C" fn(*const c_void) -> bool,
        context: *const c_void,
        failure: *mut i32,
    ) -> *mut c_void;
    fn BKLVEnd(handle: *mut c_void);
}

pub(super) fn picker(
    _: MainThreadMarker,
    choice: &Choice,
) -> Option<Retained<UIDocumentPickerViewController>> {
    let types = NSString::from_str(&extensions::VIDEO_EXTENSIONS.join(","));
    // SAFETY: UIKit runs on the main thread, the extension string is borrowed.
    unsafe {
        Retained::from_raw(
            BKLVPicker(
                choice.kind == Selection::Tree,
                Retained::as_ptr(&types).cast(),
            )
            .cast(),
        )
    }
}

struct Scope(Retained<NSURL>);

impl Drop for Scope {
    fn drop(&mut self) {
        // SAFETY: only BKLVResolve with a successful start creates this owner.
        unsafe { BKLVStop(Retained::as_ptr(&self.0).cast()) }
    }
}

struct Coordination(NonNull<c_void>);
// SAFETY: an opaque, uniquely owned completion block. It signals the accessor
// on its original queue and can be consumed once from any reader thread.
unsafe impl Send for Coordination {}

impl Drop for Coordination {
    fn drop(&mut self) {
        // SAFETY: consumes the matching +1 block. No file outlives it.
        unsafe { BKLVEnd(self.0.as_ptr()) }
    }
}

extern "C" fn cancelled(context: *const c_void) -> bool {
    // SAFETY: only the synchronous token, resolution and coordination calls
    // borrow this read. Their deferred work never references the pointer.
    unsafe { &*context.cast::<Read>() }.check().is_err()
}

fn string(path: &Path) -> Result<Retained<NSString>> {
    path.to_str().map(NSString::from_str).ok_or(Failure::Read)
}

fn resource(path: &Path) -> Result<Resource> {
    let path = string(path)?;
    let mut not_downloaded = false;
    let mut error = 0;
    // SAFETY: pointers borrowed for this call. Volume UUID is optional.
    let volume = unsafe {
        Retained::<NSString>::from_raw(
            BKLVResource(
                Retained::as_ptr(&path).cast(),
                &mut not_downloaded,
                &mut error,
            )
            .cast(),
        )
    };
    if error != SUCCESS {
        return Err(failure(error));
    }
    Ok(Resource {
        volume: volume.map(|s| s.to_string()),
        not_downloaded,
    })
}

fn exclude(path: &Path) -> bool {
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir() || m.is_file())
    {
        return false;
    }
    // SAFETY: only Runtime-created private objects, never a picked URL.
    string(path).is_ok_and(|s| unsafe { BKLVExclude(Retained::as_ptr(&s).cast()) })
}

pub(super) struct Apple {
    media: PathBuf,
    excluded: OnceLock<()>,
}

impl Apple {
    pub fn new(directory: &Path) -> Self {
        Self {
            media: directory.join("media"),
            excluded: OnceLock::new(),
        }
    }

    pub fn exclude_cache(&self) -> bool {
        if self.excluded.get().is_none() && exclude(&self.media) {
            let _ = self.excluded.set(());
        }
        self.excluded.get().is_some()
    }
}

impl System for Apple {
    type Url = Retained<NSURL>;

    fn token(&self, url: &Self::Url, read: &Read) -> Result<String> {
        let mut error = 0;
        // SAFETY: the immutable picker URL stays retained through this call.
        unsafe {
            Retained::<NSString>::from_raw(
                BKLVToken(
                    Retained::as_ptr(url).cast(),
                    cancelled,
                    std::ptr::from_ref(read).cast(),
                    &mut error,
                )
                .cast(),
            )
        }
        .map(|s| s.to_string())
        .ok_or_else(|| failure(error))
    }

    fn resolve(&self, grant: Grant<'_>, renew: bool, read: &Read) -> Result<Resolved> {
        autoreleasepool(|_| {
            let token = match grant {
                Grant::Documents(prefix) => {
                    // SAFETY: retained absolute path owned by Foundation.
                    let base = unsafe { Retained::<NSString>::from_raw(BKLVDocuments().cast()) }
                        .ok_or(Failure::Offline)?;
                    return Ok(Resolved::documents(base.to_string().into(), prefix));
                }
                Grant::Bookmark(token) => NSString::from_str(token),
            };
            let mut stale = false;
            let mut error = 0;
            // SAFETY: on success the +1 URL already has exactly one scope.
            let url = unsafe {
                Retained::<NSURL>::from_raw(
                    BKLVResolve(
                        Retained::as_ptr(&token).cast(),
                        &mut stale,
                        cancelled,
                        std::ptr::from_ref(read).cast(),
                        &mut error,
                    )
                    .cast(),
                )
            }
            .ok_or_else(|| failure(error))?;
            let scope = Scope(url);
            read.check()?;
            let base = scope
                .0
                .path()
                .ok_or(Failure::PermissionLost)?
                .to_string()
                .into();
            Resolved::external(base, scope, stale, renew, |scope| {
                read.check()?;
                // SAFETY: create the replacement while this same scope is live.
                let replacement = unsafe {
                    Retained::<NSString>::from_raw(
                        BKLVBookmark(Retained::as_ptr(&scope.0).cast(), &mut error).cast(),
                    )
                }
                .ok_or_else(|| failure(error))?;
                Ok(replacement.to_string())
            })
        })
    }

    fn preflight_info(&self, target: &Target<'_>, read: &Read) -> Result<Document> {
        struct Visit<'a> {
            target: &'a Target<'a>,
            read: &'a Read,
            result: Result<Document>,
        }
        extern "C" fn metadata(context: *mut c_void) {
            // SAFETY: BKLVInspect borrows the stack value synchronously and
            // calls the accessor at most once, before returning to its caller.
            let visit = unsafe { &mut *context.cast::<Visit<'_>>() };
            visit.result = visit
                .read
                .check()
                .and_then(|_| unix::info(visit.target, resource));
        }
        let path = string(&unix::checked_path(target)?)?;
        read.check()?;
        let mut visit = Visit {
            target,
            read,
            result: Err(Failure::Read),
        };
        // SAFETY: both inputs stay live throughout the synchronous access.
        let status = unsafe {
            BKLVInspect(
                Retained::as_ptr(&path).cast(),
                metadata,
                std::ptr::from_mut(&mut visit).cast(),
            )
        };
        if status != SUCCESS {
            return Err(failure(status));
        }
        visit.result
    }

    fn coordinate(&self, target: &Target<'_>, content: bool, read: &Read) -> Result<Lease> {
        let path = string(&unix::checked_path(target)?)?;
        let mut error = 0;
        // SAFETY: only this synchronous call can borrow read. The returned
        // coordination holds no pointer to a Rust stack frame.
        let handle = unsafe {
            BKLVCoordinate(
                Retained::as_ptr(&path).cast(),
                content,
                cancelled,
                std::ptr::from_ref(read).cast(),
                &mut error,
            )
        };
        Ok(Box::new(Coordination(
            NonNull::new(handle).ok_or_else(|| failure(error))?,
        )))
    }

    fn info(&self, target: &Target<'_>) -> Result<Document> {
        unix::info(target, resource)
    }

    fn list(&self, target: &Target<'_>, read: &Read) -> Result<Vec<Document>> {
        unix::list(target, read, resource)
    }

    fn open(&self, target: &Target<'_>) -> Result<File> {
        if !self.exclude_cache() {
            return Err(Failure::Read);
        }
        unix::open(target)
    }

    fn exclude(&self, path: &Path) -> bool {
        self.exclude_cache() && exclude(path)
    }
}

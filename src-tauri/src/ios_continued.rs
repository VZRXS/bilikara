// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The system's task that lets a cast go on while the phone is locked or shows
//! another app (iOS 26 and later).
//!
//! The Host decides when it is wanted (`cast_session/continued.rs`). A request
//! counts only from an app on the screen. The system then shows a card with the
//! progress and may end the task at any time, as may the person; the App is then
//! suspended as on older systems. Without one of these parts nothing changes.
use bilikara_runtime::native_host::continued::{Card, Task};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::{
    AnyThread, exception,
    rc::Retained,
    runtime::{AnyClass, AnyObject},
};
use objc2_background_tasks::{
    BGContinuedProcessingTask, BGContinuedProcessingTaskRequest, BGTask, BGTaskScheduler,
};
use objc2_foundation::{MainThreadMarker, NSBundle, NSProgressReporting, NSString};
use objc2_ui_kit::{UIApplication, UIApplicationState};
use std::{
    cell::RefCell,
    panic::AssertUnwindSafe,
    ptr::NonNull,
    sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
};

/// Follows the App's own identifier, also where a signing tool changed it.
/// `Info.ios.plist` permits it for both.
const NAME: &str = "cast";

static REGISTERED: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
static ASKED: AtomicU64 = AtomicU64::new(0);
static BEGUN: AtomicU64 = AtomicU64::new(0);
static EXPIRED: AtomicU64 = AtomicU64::new(0);
/// The system's code of the last refusal; -1 stands for an exception.
static REFUSED: AtomicI64 = AtomicI64::new(0);

#[derive(Default)]
struct Kept {
    task: Option<Retained<BGContinuedProcessingTask>>,
    /// The system has the request and has not begun yet.
    pending: bool,
    card: Option<Card>,
}
thread_local! {
    static KEPT: RefCell<Kept> = RefCell::default();
}

struct Shell(tauri::AppHandle);
impl Task for Shell {
    fn show(&self, card: Option<Card>, begin: bool) {
        let _ = self.0.run_on_main_thread(move || show(card, begin));
    }
    fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "supported": supported(),
            "registered": REGISTERED.load(Ordering::Acquire),
            "running": RUNNING.load(Ordering::Acquire),
            "asked": ASKED.load(Ordering::Acquire),
            "begun": BEGUN.load(Ordering::Acquire),
            "expired": EXPIRED.load(Ordering::Acquire),
            "refused": REFUSED.load(Ordering::Acquire),
        })
    }
}
pub(crate) fn task(app: tauri::AppHandle) -> Box<dyn Task> {
    Box::new(Shell(app))
}

/// The class came with iOS 26.
fn supported() -> bool {
    AnyClass::get(c"BGContinuedProcessingTaskRequest").is_some()
}

fn identifier() -> Option<Retained<NSString>> {
    let bundle = NSBundle::mainBundle().bundleIdentifier()?;
    Some(NSString::from_str(&format!("{bundle}.{NAME}")))
}

/// An exception of the system must not end the App: casting goes on without.
fn guarded<T>(call: impl FnOnce() -> T) -> Option<T> {
    exception::catch(AssertUnwindSafe(call))
        .inspect_err(|_| {
            REFUSED.store(-1, Ordering::Release);
            eprintln!("[cast] the system's task for the background failed");
        })
        .ok()
}

fn show(card: Option<Card>, begin: bool) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(card) = card else {
        end(true);
        return;
    };
    let (task, changed) = KEPT.with_borrow_mut(|kept| {
        let named = |card: &Card| (card.title.clone(), card.detail.clone());
        let changed = kept.card.as_ref().map(named) != Some(named(&card));
        kept.card = Some(card.clone());
        (kept.task.clone(), changed)
    });
    match task {
        Some(task) => tell(&task, &card, changed),
        None if begin
            && supported()
            && UIApplication::sharedApplication(mtm).applicationState()
                == UIApplicationState::Active =>
        {
            ask(&card)
        }
        None => {}
    }
}

fn tell(task: &BGContinuedProcessingTask, card: &Card, changed: bool) {
    guarded(|| {
        let progress = task.progress();
        progress.setTotalUnitCount(card.total as i64);
        progress.setCompletedUnitCount(card.done as i64);
        if changed {
            let (title, detail) = (words(&card.title), words(&card.detail));
            unsafe { task.updateTitle_subtitle(&title, &detail) };
        }
    });
}
/// The card has two lines, and neither may be empty.
fn words(text: &str) -> Retained<NSString> {
    NSString::from_str(if text.is_empty() { "bilikara" } else { text })
}

fn ask(card: &Card) {
    if KEPT.with_borrow(|kept| kept.pending) {
        return;
    }
    let Some(identifier) = identifier() else {
        return;
    };
    let scheduler = unsafe { BGTaskScheduler::sharedScheduler() };
    // The system ends an app that registers the same name twice.
    if !REGISTERED.load(Ordering::Acquire) {
        let launched = RcBlock::new(|task: NonNull<BGTask>| {
            // SAFETY: the system passes a valid task for the length of this call.
            begun(unsafe { task.as_ref() });
        });
        let known = guarded(|| unsafe {
            scheduler.registerForTaskWithIdentifier_usingQueue_launchHandler(
                &identifier,
                Some(DispatchQueue::main()),
                &launched,
            )
        });
        if known != Some(true) {
            return;
        }
        REGISTERED.store(true, Ordering::Release);
    }
    let asked = guarded(|| unsafe {
        let request = BGContinuedProcessingTaskRequest::initWithIdentifier_title_subtitle(
            BGContinuedProcessingTaskRequest::alloc(),
            &identifier,
            &words(&card.title),
            &words(&card.detail),
        );
        scheduler.submitTaskRequest_error(&request)
    });
    ASKED.fetch_add(1, Ordering::AcqRel);
    match asked {
        Some(Ok(())) => KEPT.with_borrow_mut(|kept| kept.pending = true),
        Some(Err(error)) => {
            REFUSED.store(error.code() as i64, Ordering::Release);
            eprintln!("[cast] no task for the background: {}", error.code());
        }
        None => {}
    }
}

/// On the main queue, where it was registered.
fn begun(task: &BGTask) {
    let object: &AnyObject = task.as_ref();
    let Some(task) = object.downcast_ref::<BGContinuedProcessingTask>() else {
        unsafe { task.setTaskCompletedWithSuccess(false) };
        return;
    };
    // Whoever turned the output off meanwhile needs no task.
    let Some(card) = KEPT.with_borrow_mut(|kept| {
        kept.pending = false;
        kept.card.clone()
    }) else {
        unsafe { task.setTaskCompletedWithSuccess(true) };
        return;
    };
    BEGUN.fetch_add(1, Ordering::AcqRel);
    RUNNING.store(true, Ordering::Release);
    // The system does not say on which thread it calls this.
    let over = RcBlock::new(|| {
        DispatchQueue::main().exec_async(|| {
            if RUNNING.load(Ordering::Acquire) {
                EXPIRED.fetch_add(1, Ordering::AcqRel);
            }
            end(false);
        });
    });
    unsafe { task.setExpirationHandler(Some(&over)) };
    tell(task, &card, true);
    use objc2::Message;
    KEPT.with_borrow_mut(|kept| kept.task = Some(task.retain()));
}

/// `done`: the output was turned off. Otherwise the system or the person ended the
/// task, and a cast that goes on may ask for another one from the screen.
fn end(done: bool) {
    let (task, pending) = KEPT.with_borrow_mut(|kept| {
        if done {
            kept.card = None;
        }
        (kept.task.take(), std::mem::take(&mut kept.pending))
    });
    RUNNING.store(false, Ordering::Release);
    if let Some(task) = task {
        guarded(|| unsafe { task.setTaskCompletedWithSuccess(done) });
    }
    if pending && let Some(identifier) = identifier() {
        guarded(|| unsafe {
            BGTaskScheduler::sharedScheduler().cancelTaskRequestWithIdentifier(&identifier);
        });
    }
}

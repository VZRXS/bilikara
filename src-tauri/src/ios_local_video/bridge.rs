// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Main-thread state for the Host's Files channel. WK admission lives in
//! ios_platform. Only immutable picker URLs and Rust values leave this thread.
use super::{
    FILES, VIDEOS, native,
    policy::{self, Action, Answer, Choice, Requests},
};
use crate::{ios_bridge_policy::HostFramePolicy, ios_platform::HostWebView};
use bilikara_runtime::native_host::{LocalVideos, local_source::Cancel};
use block2::RcBlock;
use objc2::{
    DefinedClass, MainThreadOnly, Message, define_class, msg_send,
    rc::{Retained, Weak},
    runtime::{NSObject, ProtocolObject},
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSObjectProtocol, NSOperationQueue, NSString, NSURL,
};
use objc2_ui_kit::{
    UIDocumentPickerDelegate, UIDocumentPickerViewController, UISceneActivationState,
};
use serde_json::Value;
use std::{
    cell::RefCell,
    sync::{Mutex, OnceLock, atomic::Ordering},
};

struct Sheet {
    ticket: u64,
    choice: Choice,
    retired: Cancel,
    picker: Retained<UIDocumentPickerViewController>,
    _delegate: Retained<Delegate>,
}

#[derive(Default)]
struct Channel {
    view: Weak<HostWebView>,
    policy: Option<HostFramePolicy>,
    requests: Requests,
    sheet: Option<Sheet>,
}

thread_local! { static CHANNEL: RefCell<Channel> = RefCell::default(); }

impl Channel {
    fn owns(&self, view: &HostWebView) -> bool {
        self.view.load().is_some_and(|v| std::ptr::eq(&*v, view))
    }

    fn current(&self) -> Option<Retained<HostWebView>> {
        self.requests.document()?;
        let view = self.view.load()?;
        let url = unsafe { view.url() }?.absoluteString()?.to_string();
        self.policy
            .as_ref()?
            .allows(true, true, &url, &url)
            .then_some(view)
    }
}

pub(crate) fn busy() -> bool {
    reconcile_picker();
    CHANNEL.with_borrow(|channel| channel.sheet.is_some())
}

/// UIKit can remove a picker without a delegate callback when a scene goes
/// away. Inspect it outside the channel borrow. The normal cancellation
/// path checks both the ticket and the picker again before taking the sheet.
pub(crate) fn reconcile_picker() {
    let current = CHANNEL.with_borrow(|channel| {
        let sheet = channel.sheet.as_ref()?;
        Some((sheet.ticket, sheet.picker.clone()))
    });
    if let Some((ticket, picker)) = current
        && !picker.isBeingPresented()
        && !picker.isBeingDismissed()
        && picker.presentingViewController().is_none()
    {
        selected(ticket, &picker, None);
    }
}

fn reset(update: impl FnOnce(&mut Requests)) {
    let sheet = CHANNEL.with_borrow_mut(|channel| {
        update(&mut channel.requests);
        channel.sheet.take()
    });
    if let Some(videos) = VIDEOS.get() {
        videos.retire_offers();
    }
    if let Some(sheet) = sheet {
        sheet.picker.setDelegate(None);
        sheet
            .picker
            .dismissViewControllerAnimated_completion(false, None);
        cancel(sheet.ticket);
    }
}

pub(crate) fn replace_view(view: &HostWebView, policy: HostFramePolicy) {
    reset(|requests| requests.platform(None));
    CHANNEL.with_borrow_mut(|channel| {
        channel.view = Weak::new(view);
        channel.policy = Some(policy);
    });
}

/// Called only after the platform bridge accepted a new or retiring document.
pub(crate) fn document(view: &HostWebView, document: &str, retire: bool) {
    if CHANNEL.with_borrow(|channel| channel.owns(view)) {
        reset(|requests| requests.platform((!retire).then_some(document)));
    }
}

fn reply(id: &str, answer: Answer) {
    let page = CHANNEL
        .with_borrow(|channel| Some((channel.current()?, channel.requests.document()?.to_owned())));
    if let Some((view, document)) = page {
        let script = policy::script(&document, id, answer);
        // SAFETY: on the main thread, to this still-admitted Host. The script
        // rechecks its document ID and passes one JSON-encoded string.
        unsafe { view.evaluate_script(&NSString::from_str(&script), None) };
    }
}

fn finish(ticket: u64, answer: Answer) {
    let result = CHANNEL.with_borrow_mut(|channel| channel.requests.finish(ticket, answer));
    if let Some((id, answer)) = result {
        reply(&id, answer);
    }
}

fn enqueue(work: impl FnOnce() + Send + 'static) {
    static QUEUE: OnceLock<Retained<NSOperationQueue>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let queue = NSOperationQueue::new();
        queue.setMaxConcurrentOperationCount(2);
        queue
    });
    let work = Mutex::new(Some(work));
    let task = RcBlock::new(move || {
        let Some(work) = work.lock().unwrap_or_else(|p| p.into_inner()).take() else {
            return;
        };
        work();
    });
    // SAFETY: the copied operation holds only Send values. No WK or UIKit.
    unsafe { queue.addOperationWithBlock(&task) };
}

fn run(ticket: u64, work: impl FnOnce(&LocalVideos) -> Answer + Send + 'static) {
    enqueue(move || {
        let answer = VIDEOS.get().ok_or("backend_failure").and_then(|videos| {
            let answer = work(videos);
            videos.settle();
            answer
        });
        let answer = Mutex::new(Some(answer));
        let done = RcBlock::new(move || {
            if let Some(answer) = answer.lock().unwrap_or_else(|p| p.into_inner()).take() {
                finish(ticket, answer);
            }
        });
        // SAFETY: WK and all CHANNEL state are main-thread only.
        unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&done) };
    });
}

fn cancel(ticket: u64) {
    // No URLs were handed off. Release this ticket now so the very tap
    // that found a missing picker can present its replacement. Settlement
    // may wait on the Runtime and must never complete a newer request.
    finish(ticket, Ok(Value::Null));
    enqueue(|| {
        if let Some(videos) = VIDEOS.get() {
            videos.settle();
        }
    });
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "BilikaraLocalVideoPickerDelegate"]
    #[thread_kind = MainThreadOnly]
    #[ivars = u64]
    struct Delegate;
    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl UIDocumentPickerDelegate for Delegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn picked(&self, picker: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            let _alive = self.retain();
            selected(*self.ivars(), picker, Some(urls));
        }
        #[unsafe(method(documentPickerWasCancelled:))]
        fn cancelled(&self, picker: &UIDocumentPickerViewController) {
            let _alive = self.retain();
            selected(*self.ivars(), picker, None);
        }
    }
);

fn selected(ticket: u64, picker: &UIDocumentPickerViewController, urls: Option<&NSArray<NSURL>>) {
    let sheet = CHANNEL.with_borrow_mut(|channel| {
        let sheet = channel.sheet.as_ref()?;
        if ticket != sheet.ticket || !std::ptr::eq(picker, &*sheet.picker) {
            return None;
        }
        channel.sheet.take()
    });
    let Some(Sheet {
        choice, retired, ..
    }) = sheet
    else {
        return;
    };
    picker.setDelegate(None);
    let Some(urls) =
        urls.filter(|u| u.count() > 0 && CHANNEL.with_borrow(|c| c.current().is_some()))
    else {
        cancel(ticket);
        return;
    };
    if urls.count() != 1 {
        finish(ticket, Err("invalid_file"));
        return;
    }
    let preflight = FILES
        .get()
        .ok_or("backend_failure")
        .and_then(|files| files.activity.preflight());
    let urls = vec![urls.objectAtIndex(0)];
    run(ticket, move |videos| {
        let files = FILES.get().ok_or("backend_failure")?;
        files.pick(preflight?, &choice, urls, &retired, |picked| {
            if retired.load(Ordering::Acquire) {
                return Err("permission");
            }
            videos.offer(choice.kind, picked)
        })
    });
}

fn present(view: &HostWebView, ticket: u64, retired: Cancel, choice: Choice) -> Option<()> {
    let mtm = MainThreadMarker::new()?;
    let window = view.window()?;
    if window.windowScene()?.activationState() != UISceneActivationState::ForegroundActive {
        return None;
    }
    let controller = window.rootViewController()?;
    if controller.presentedViewController().is_some() {
        return None;
    }
    let picker = native::picker(mtm, &choice)?;
    let delegate = mtm.alloc::<Delegate>().set_ivars(ticket);
    let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
    picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    CHANNEL.with_borrow_mut(|channel| {
        channel.sheet = Some(Sheet {
            ticket,
            choice,
            retired,
            picker: picker.clone(),
            _delegate: delegate,
        });
    });
    controller.presentViewController_animated_completion(&picker, true, None);
    Some(())
}

pub(crate) fn receive(view: &HostWebView, body: &NSString, modal: bool) {
    if body.length() > 16 * 1024 || !CHANNEL.with_borrow(|c| c.owns(view)) {
        return;
    }
    let Some((id, action)) = policy::parse(&body.to_string()) else {
        return;
    };
    if matches!(action, Action::Document) {
        reset(Requests::announce);
        return;
    }
    let (admitted, has_sheet) =
        CHANNEL.with_borrow(|c| (c.requests.document().is_some(), c.sheet.is_some()));
    if !admitted {
        return;
    }
    let Action::Pick(choice) = action else {
        reply(&id, Err("invalid_file"));
        return;
    };
    if has_sheet {
        reconcile_picker();
    }
    let admission = CHANNEL.with_borrow_mut(|channel| {
        if crate::ios_remote::busy() || modal || crate::ios_export::busy() {
            return Err("busy");
        }
        channel.requests.admit(&id)
    });
    let (ticket, retired) = match admission {
        Ok(request) => request,
        Err(code) => return reply(&id, Err(code)),
    };
    if FILES.get().is_some_and(|files| files.activity.full()) {
        run(ticket, |_| Err("read_timeout"));
    } else if present(view, ticket, retired, choice).is_none() {
        run(ticket, |_| Err("busy"));
    }
}

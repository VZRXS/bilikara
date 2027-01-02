// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! An unprivileged peer Remote, presented above (never navigated into) Host.
//! A new ephemeral WKWebView owns no Host user scripts, message handlers,
//! bootstrap token, native HTTP client, Tauri IPC, or persistent cookie store.
use crate::{
    ios_bridge_policy::{HostFramePolicy, RemoteOptions, RemoteTheme, qr_web_url},
    ios_platform::{HostWebView, hide_top_edge_effect, reply_data},
    ios_remote_policy::RemoteTarget,
};
use bilikara_runtime::native_host::{NativeJsonClient, NativeJsonRequest};
use block2::{DynBlock, RcBlock};
use objc2::{
    DefinedClass, MainThreadOnly, Message, define_class, msg_send,
    rc::{Retained, Weak},
    runtime::{AnyObject, Bool, NSObject, ProtocolObject},
    sel,
};
use objc2_foundation::{
    MainThreadMarker, NSDictionary, NSError, NSHTTPURLResponse, NSNotificationCenter,
    NSObjectProtocol, NSOperationQueue, NSPoint, NSRect, NSSize, NSString, NSTimer, NSURL,
    NSURLRequest,
};
use objc2_ui_kit::{
    UIAlertAction, UIAlertActionStyle, UIAlertController, UIAlertControllerStyle, UIApplication,
    UIBlurEffect, UIBlurEffectStyle, UIButton, UIButtonType, UIColor,
    UIContentSizeCategoryAdjusting, UIControlEvents, UIControlState, UIEdgeInsets, UIFont,
    UIFontTextStyleBody, UIFontTextStyleSubheadline, UIImage, UILabel, UIModalPresentationStyle,
    UIResponder, UISceneActivationState, UIScrollView, UIScrollViewContentInsetAdjustmentBehavior,
    UIScrollViewDelegate, UIStatusBarStyle, UIView, UIViewController, UIVisualEffectView,
};
use objc2_web_kit::{
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKNavigationType, WKUIDelegate, WKUserContentController,
    WKWebViewConfiguration, WKWebsiteDataStore,
};
use std::{
    cell::{Cell, RefCell},
    sync::Mutex,
};

#[derive(Clone, Copy)]
pub(crate) enum Language {
    Chinese,
    English,
    Japanese,
}
impl Language {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "zh" | "zh-CN" => Some(Self::Chinese),
            "en" => Some(Self::English),
            "ja" => Some(Self::Japanese),
            _ => None,
        }
    }
    fn text(self, key: &str) -> &'static str {
        match (self, key) {
            (Self::English, "close") => "Return to Host",
            (Self::Japanese, "close") => "Host に戻る",
            (_, "close") => "返回 Host",
            (Self::English, "retry") => "Reload",
            (Self::Japanese, "retry") => "再読み込み",
            (_, "retry") => "重新加载",
            (Self::English, "loading") => "Connecting to Remote…",
            (Self::Japanese, "loading") => "Remote に接続中…",
            (_, "loading") => "正在连接 Remote…",
            (Self::English, "expired") => {
                "This invitation has expired. Return to Host and scan a new code."
            }
            (Self::Japanese, "expired") => {
                "招待の有効期限が切れました。Host に戻り、新しいコードを読み取ってください。"
            }
            (_, "expired") => "邀请已过期，请返回 Host 扫描新二维码。",
            (Self::Chinese, "ok") => "确定",
            (_, "ok") => "OK",
            (Self::English, "cancel") => "Cancel",
            (Self::Japanese, "cancel") => "キャンセル",
            (_, "cancel") => "取消",
            (Self::English, "blocked") => "This link cannot open inside Remote.",
            (Self::Japanese, "blocked") => "このリンクは Remote 内では開けません。",
            (_, "blocked") => "此链接不能在 Remote 内打开。",
            (Self::English, _) => {
                "Remote could not load. Check the Host and local network access, then reload or return."
            }
            (Self::Japanese, _) => {
                "Remote を読み込めません。Host とローカルネットワーク権限を確認して再読み込みするか、Host に戻ってください。"
            }
            _ => "Remote 加载失败。请检查对端 Host 和局域网权限，重新加载或返回。",
        }
    }
}

struct Session {
    host: Weak<HostWebView>,
    policy: HostFramePolicy,
    document: String,
    id: u32,
    controller: Option<Retained<RemoteController>>,
    client: NativeJsonClient,
    options: RemoteOptions,
    closing: bool,
    cancelled: bool,
    failure: Option<&'static str>,
    scene_observer: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Some(observer) = self.scene_observer.take() {
            unsafe {
                NSNotificationCenter::defaultCenter()
                    .removeObserver(AsRef::<AnyObject>::as_ref(&*observer));
            }
        }
    }
}
struct CloseWaiter {
    host: Weak<HostWebView>,
    policy: HostFramePolicy,
    document: String,
    id: u32,
}
thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static CLOSE_WAITER: RefCell<Option<CloseWaiter>> = const { RefCell::new(None) };
}

/// A new Host document may observe the old Rust lease already ended while its
/// UIKit controller is still dismissing. This is a presentation-only fence;
/// it cannot cancel an active Remote owned by this document or mutate Runtime.
pub(crate) fn wait_closed(host: &HostWebView, policy: HostFramePolicy, document: String, id: u32) {
    let old_closing = SESSION.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|session| session.document != document && session.closing)
    });
    match old_closing {
        None => reply_data(
            host,
            &document,
            id,
            Some(serde_json::json!({"native_closed":true})),
        ),
        Some(true) => CLOSE_WAITER.with(|slot| {
            *slot.borrow_mut() = Some(CloseWaiter {
                host: Weak::new(host),
                policy,
                document,
                id,
            })
        }),
        Some(false) => reply_data(host, &document, id, None),
    }
}

fn notify_closed_waiter() {
    let waiter = CLOSE_WAITER.with(|slot| slot.borrow_mut().take());
    let Some(waiter) = waiter else {
        return;
    };
    let Some(host) = waiter.host.load() else {
        return;
    };
    let current = unsafe { host.url() }.and_then(|url| url.absoluteString());
    if current.is_some_and(|url| {
        waiter
            .policy
            .allows(true, true, &url.to_string(), &url.to_string())
    }) {
        reply_data(
            &host,
            &waiter.document,
            waiter.id,
            Some(serde_json::json!({"native_closed":true})),
        );
    }
}

/// A question of the page. WebKit needs exactly one answer to each.
struct Question {
    panel: Retained<UIAlertController>,
    answer: RcBlock<dyn Fn(Bool)>,
}

struct RemoteIvars {
    question: RefCell<Option<Question>>,
    page: Retained<HostWebView>,
    close: Retained<UIButton>,
    reload: Retained<UIButton>,
    status: Retained<UILabel>,
    notice: Retained<UIScrollView>,
    // Behind the buttons and the status bar once the page scrolls under them.
    bar: Retained<UIVisualEffectView>,
    scrolled: Cell<bool>,
    theme: Cell<RemoteTheme>,
    sampler: RefCell<Option<Retained<NSTimer>>>,
    visible: Cell<bool>,
    ready: Cell<bool>,
    epoch: Cell<u64>,
    sampling: Cell<bool>,
    target: RemoteTarget,
    language: Language,
    document: String,
    id: u32,
    failed: Cell<bool>,
    closing: Cell<bool>,
}

define_class!(
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[name = "BilikaraIsolatedRemoteController"]
    #[thread_kind = MainThreadOnly]
    #[ivars = RemoteIvars]
    struct RemoteController;
    unsafe impl NSObjectProtocol for RemoteController {}
    unsafe impl WKNavigationDelegate for RemoteController {}
    unsafe impl WKUIDelegate for RemoteController {}
    unsafe impl UIScrollViewDelegate for RemoteController {
        #[unsafe(method(scrollViewDidScroll:))]
        fn page_scrolled(&self, scroll: &UIScrollView) {
            let ui = self.ivars();
            let scrolled = scroll.contentOffset().y + scroll.adjustedContentInset().top > 1.0;
            if ui.scrolled.replace(scrolled) == scrolled { return; }
            let weak = Weak::new(self);
            let change = RcBlock::new(move || if let Some(controller) = weak.load() { controller.paint_bar(); });
            UIView::animateWithDuration_animations(0.15, &change, self.mtm());
        }
    }
    impl RemoteController {
        #[unsafe(method(viewDidLayoutSubviews))]
        fn layout(&self) {
            unsafe { let _: () = msg_send![super(self), viewDidLayoutSubviews]; }
            let Some(root) = self.view() else { return; };
            let bounds = root.bounds();
            // The page has the whole screen. What the shell covers reaches it as part
            // of the safe area, which UIKit counts into the insets of this view too.
            let safe = root.safeAreaInsets();
            let own = self.additionalSafeAreaInsets().top;
            let device_top = (safe.top - own).max(0.0);
            let left = safe.left.max(8.0);
            let right = safe.right.max(8.0);
            let width = (bounds.size.width - left - right).max(0.0);
            let top = device_top.max(8.0);
            let ui = self.ivars();
            let gap = 8.0;
            let room = (width - 44.0 - gap).max(44.0);
            let natural = ui.close.sizeThatFits(NSSize::new(room, f64::MAX));
            let height = (natural.height + 8.0).max(44.0);
            ui.close.setFrame(rect(left, top, (natural.width + 24.0).clamp(44.0, room), height));
            ui.reload.setFrame(rect(bounds.size.width - right - 44.0, top, 44.0, height));
            let content_top = top + height + gap;
            let available = (bounds.size.height - safe.bottom - content_top).max(0.0);
            let text_width = (width - 12.0).max(1.0);
            let text = ui.status.sizeThatFits(NSSize::new(text_width, f64::MAX));
            let notice = if ui.notice.isHidden() { 0.0 } else {
                (text.height.ceil() + gap).min(if ui.failed.get() {available} else { available / 2.0 })
            };
            ui.notice.setFrame(rect(left, content_top, width, notice));
            ui.status.setFrame(rect(6.0, 0.0, text_width, text.height.ceil()));
            ui.notice.setContentSize(NSSize::new(width, text.height.ceil() + gap));
            let covered = content_top + notice;
            ui.bar.setFrame(rect(0.0, 0.0, bounds.size.width, covered));
            ui.page.setFrame(rect(0.0, 0.0, bounds.size.width, bounds.size.height));
            if (own - (covered - device_top)).abs() > 0.5 {
                self.setAdditionalSafeAreaInsets(UIEdgeInsets {
                    top: covered - device_top, left: 0.0, bottom: 0.0, right: 0.0,
                });
            }
        }
        #[unsafe(method(preferredStatusBarStyle))]
        fn status_style(&self) -> UIStatusBarStyle {
            match self.ivars().theme.get() {
                RemoteTheme::Light => UIStatusBarStyle::DarkContent,
                _ => UIStatusBarStyle::LightContent,
            }
        }
        #[unsafe(method(viewDidAppear:))]
        fn appeared(&self, animated: bool) {
            unsafe { let _: () = msg_send![super(self), viewDidAppear: animated]; }
            self.ivars().visible.set(true);
            self.start_sampling();
        }
        #[unsafe(method(viewWillDisappear:))]
        fn disappearing(&self, animated: bool) {
            unsafe { let _: () = msg_send![super(self), viewWillDisappear: animated]; }
            self.ivars().visible.set(false);
            self.stop_sampling();
        }
        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn navigating(&self, page: &HostWebView, _navigation: Option<&AnyObject>) {
            if std::ptr::eq(page, &*self.ivars().page) {
                self.ivars().ready.set(false);
                self.stop_sampling();
            }
        }
        #[unsafe(method(viewDidDisappear:))]
        fn disappeared(&self, animated: bool) {
            unsafe { let _: () = msg_send![super(self), viewDidDisappear: animated]; }
            // A file picker or fullscreen peer media may temporarily cover us.
            // Only an actual dismissal loses the presentation relationship.
            if !self.ivars().closing.get()
                && (self.isBeingDismissed() || self.presentingViewController().is_none()) {
                fail_and_close(&self.ivars().document, self.ivars().id, "ios_remote_dismissed");
            }
        }
        #[unsafe(method(closeRemote:))]
        fn close_remote(&self, _sender: &AnyObject) {
            let _keep_alive = self.retain();
            close(&self.ivars().document, self.ivars().id, true);
        }
        #[unsafe(method(reloadRemote:))]
        fn reload_remote(&self, _sender: &AnyObject) { self.load(); }
        // objc2-web-kit 0.3.2 gates WKWebView arguments to AppKit. The public
        // UIKit selectors use our wrapper with WKWebView's actual superclass.
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn navigation(&self, page: &HostWebView, action: &WKNavigationAction,
            decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            let current = std::ptr::eq(page, &*self.ivars().page) && !self.ivars().closing.get();
            let main = unsafe { action.targetFrame().is_some_and(|frame| frame.isMainFrame()) };
            let allowed = current && unsafe { action.request().URL().and_then(|url| url.absoluteString()) }
                .is_some_and(|url| self.ivars().target.allows_document(&url.to_string(), main));
            decide.call((if allowed { WKNavigationActionPolicy::Allow } else { WKNavigationActionPolicy::Cancel },));
            if current && !allowed && self.open_link(action) { return; }
            if current && !allowed && unsafe {action.sourceFrame().is_some_and(|frame|frame.isMainFrame())} {
                self.ivars().status.setText(Some(&NSString::from_str(self.ivars().language.text("blocked"))));
                self.ivars().notice.setHidden(false);
                if let Some(root)=self.view(){root.setNeedsLayout();}
            }
        }
        // Without this delegate WebKit answers every confirm() with Cancel.
        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(&self, page: &HostWebView, message: &NSString, _frame: &AnyObject,
            answer: &DynBlock<dyn Fn(Bool)>) {
            if std::ptr::eq(page, &*self.ivars().page) { self.ask(message, answer.copy()); }
            else { answer.call((Bool::NO,)); }
        }
        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn response(&self, page: &HostWebView, response: &WKNavigationResponse,
            decide: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>) {
            let current = std::ptr::eq(page, &*self.ivars().page) && !self.ivars().closing.get();
            let allowed = current && unsafe {
                let raw = response.response();
                response.isForMainFrame() && response.canShowMIMEType()
                    && raw.URL().and_then(|url| url.absoluteString()).is_some_and(|url| self.ivars().target.allows_document(&url.to_string(), true))
                    && raw.downcast::<NSHTTPURLResponse>().is_ok_and(|http| (200..300).contains(&http.statusCode()))
            };
            decide.call((if allowed { WKNavigationResponsePolicy::Allow } else { WKNavigationResponsePolicy::Cancel },));
            if current && !allowed && unsafe {response.isForMainFrame()} { self.failure("failed"); }
        }
        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, page: &HostWebView, _navigation: Option<&AnyObject>) {
            if !std::ptr::eq(page, &*self.ivars().page) || self.ivars().closing.get() || self.ivars().failed.get() { return; }
            self.ivars().ready.set(true);
            self.start_sampling();
            self.ivars().reload.setEnabled(true);
            self.ivars().notice.setHidden(true);
            if let Some(root) = self.view() { root.setNeedsLayout(); }
        }
        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn provisional_failed(&self, page: &HostWebView, _navigation: Option<&AnyObject>, error: &NSError) { self.navigation_error(page, error); }
        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn navigation_failed(&self, page: &HostWebView, _navigation: Option<&AnyObject>, error: &NSError) { self.navigation_error(page, error); }
        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, page: &HostWebView) {
            if std::ptr::eq(page, &*self.ivars().page) { self.failure("failed"); }
        }
    }
);

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |value| value.as_millis().min(u64::MAX as u128) as u64)
}

// Mirror Remote's effective --bg-top, --bg-bottom, --ink, --muted, --chip-bg
// and shared --top-control-border. Never interpret CSS supplied by a peer.
struct Palette {
    top: u32,
    bottom: u32,
    ink: u32,
    muted: u32,
    chip: u32,
    border: u32,
    opacity: f64,
}
fn palette(theme: RemoteTheme) -> Palette {
    match theme {
        RemoteTheme::Light => Palette {
            top: 0xf7f2ea,
            bottom: 0xead8c4,
            ink: 0x1d1a18,
            muted: 0x6d6258,
            chip: 0xffffff,
            border: 0x573f2b,
            opacity: 0.12,
        },
        RemoteTheme::Dark => Palette {
            top: 0x1c1815,
            bottom: 0x13110f,
            ink: 0xf6f1eb,
            muted: 0xb5a89e,
            chip: 0x1e1a17,
            border: 0xf6f1eb,
            opacity: 0.15,
        },
        RemoteTheme::Blue => Palette {
            top: 0x0b1120,
            bottom: 0x050810,
            ink: 0xf0f4f8,
            muted: 0x8b9bb4,
            chip: 0x111928,
            border: 0xffffff,
            opacity: 0.10,
        },
    }
}
fn color(rgb: u32, alpha: f64) -> Retained<UIColor> {
    let channel = |n: u32| f64::from((rgb >> n) & 255) / 255.0;
    UIColor::colorWithRed_green_blue_alpha(channel(16), channel(8), channel(0), alpha)
}

// evaluateJavaScript on the main document returns only a literal. No injected
// script, inbound handler, preference write or navigation is needed.
const READ_THEME: &str = "(()=>{switch(document.documentElement.dataset.theme){case 'light':return 'light';case 'dark':return 'dark';case 'blue':return 'blue';default:return ''}})()";

impl RemoteController {
    fn paint(&self, theme: RemoteTheme) {
        let ui = self.ivars();
        ui.theme.set(theme);
        let p = palette(theme);
        let top = color(p.top, 1.0);
        let bottom = color(p.bottom, 1.0);
        let ink = color(p.ink, 1.0);
        let muted = color(p.muted, 1.0);
        if let Some(root) = self.view() {
            root.setBackgroundColor(Some(&top));
        }
        unsafe {
            ui.status.setTextColor(Some(&ink));
        }
        ui.page.setBackgroundColor(Some(&top));
        unsafe {
            // WKWebView.underPageBackgroundColor is available from iOS 15.
            let _: () = msg_send![&ui.page,setUnderPageBackgroundColor:&*bottom];
            let scroll: Retained<UIScrollView> = msg_send![&ui.page, scrollView];
            scroll.setBackgroundColor(Some(&top));
        }
        for button in [&ui.close, &ui.reload] {
            button.setBackgroundColor(Some(&color(p.chip, 0.56)));
            unsafe {
                button.setTintColor(Some(&ink));
            }
            button.setTitleColor_forState(Some(&ink), UIControlState::Normal);
            button.setTitleColor_forState(Some(&muted), UIControlState::Disabled);
            let border = unsafe { color(p.border, p.opacity).CGColor() };
            button.layer().setBorderColor(Some(&border));
        }
        self.paint_bar();
        self.setNeedsStatusBarAppearanceUpdate();
    }
    /// Nothing at the top of the page, so that no edge shows there.
    fn paint_bar(&self) {
        let ui = self.ivars();
        let theme = ui.theme.get();
        let style = match theme {
            RemoteTheme::Light => UIBlurEffectStyle::SystemUltraThinMaterialLight,
            _ => UIBlurEffectStyle::SystemUltraThinMaterialDark,
        };
        let (effect, tint) = if ui.scrolled.get() {
            (Some(UIBlurEffect::effectWithStyle(style, self.mtm())), 0.5)
        } else {
            (None, 0.0)
        };
        ui.bar.setEffect(effect.as_deref().map(|effect| &**effect));
        ui.bar
            .contentView()
            .setBackgroundColor(Some(&color(palette(theme).top, tint)));
    }
    fn stop_sampling(&self) {
        let ui = self.ivars();
        ui.epoch.set(ui.epoch.get().wrapping_add(1));
        ui.sampling.set(false);
        if let Some(timer) = ui.sampler.borrow_mut().take() {
            timer.invalidate();
        }
    }
    fn start_sampling(&self) {
        let ui = self.ivars();
        if !ui.visible.get() || !ui.ready.get() || ui.closing.get() || ui.sampler.borrow().is_some()
        {
            return;
        }
        let weak = Weak::new(self);
        let tick = RcBlock::new(move |timer: std::ptr::NonNull<NSTimer>| {
            if let Some(controller) = weak.load() {
                controller.sample_theme();
            } else {
                unsafe { timer.as_ref() }.invalidate();
            }
        });
        // Created, fired and invalidated only on the main run loop.
        let timer =
            unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, true, &tick) };
        *ui.sampler.borrow_mut() = Some(timer);
        self.sample_theme();
    }
    fn can_sample(&self) -> bool {
        let ui = self.ivars();
        ui.visible.get()
            && ui.ready.get()
            && !ui.closing.get()
            && !ui.failed.get()
            && ui
                .page
                .window()
                .and_then(|w| w.windowScene())
                .is_some_and(|s| s.activationState() == UISceneActivationState::ForegroundActive)
            && unsafe { ui.page.url() }
                .and_then(|u| u.absoluteString())
                .is_some_and(|u| ui.target.allows_document(&u.to_string(), true))
    }
    fn sample_theme(&self) {
        let ui = self.ivars();
        if !self.can_sample() || ui.sampling.replace(true) {
            return;
        }
        let weak = Weak::new(self);
        let epoch = ui.epoch.get();
        let done = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
            let Some(controller) = weak.load() else {
                return;
            };
            let ui = controller.ivars();
            if epoch != ui.epoch.get() {
                return;
            }
            ui.sampling.set(false);
            if !error.is_null() || !controller.can_sample() {
                return;
            }
            let Some(name) = unsafe { value.as_ref() }.and_then(|v| v.downcast_ref::<NSString>())
            else {
                return;
            };
            let theme = match name.to_string().as_str() {
                "light" => RemoteTheme::Light,
                "dark" => RemoteTheme::Dark,
                "blue" => RemoteTheme::Blue,
                _ => return,
            };
            if theme != ui.theme.get() {
                controller.paint(theme);
            }
        });
        unsafe {
            ui.page
                .evaluate_script(&NSString::from_str(READ_THEME), Some(&done));
        }
    }
}

impl RemoteController {
    fn new(
        target: RemoteTarget,
        language: Language,
        theme: RemoteTheme,
        document: String,
        id: u32,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        unsafe {
            let configuration = WKWebViewConfiguration::new(mtm);
            configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            // Explicitly start empty. In particular, never reuse Host's user
            // content controller, process configuration, scripts or handlers.
            configuration.setUserContentController(&WKUserContentController::new(mtm));
            configuration
                .preferences()
                .setJavaScriptCanOpenWindowsAutomatically(false);
            let _: () = msg_send![&configuration, setAllowsInlineMediaPlayback: true];
            let _: () = msg_send![&configuration, setAllowsPictureInPictureMediaPlayback: false];
            // The same mark as the Android App's Remote: this view cannot save
            // files, so the page leaves out its export button.
            configuration
                .setApplicationNameForUserAgent(Some(&NSString::from_str("bilikaraRemoteMode/1")));
            let page: Retained<HostWebView> = msg_send![HostWebView::alloc(mtm), initWithFrame: rect(0.0,0.0,1.0,1.0), configuration: &*configuration];
            let _: () = msg_send![&page, setAllowsBackForwardNavigationGestures: false];
            let close = UIButton::buttonWithType(UIButtonType::System, mtm);
            close.setImage_forState(
                UIImage::systemImageNamed(&NSString::from_str("chevron.backward")).as_deref(),
                UIControlState::Normal,
            );
            close.setTitle_forState(
                Some(&NSString::from_str(&format!(
                    "  {}",
                    language.text("close")
                ))),
                UIControlState::Normal,
            );
            if let Some(label) = close.titleLabel() {
                label.setFont(Some(&UIFont::preferredFontForTextStyle(
                    UIFontTextStyleSubheadline,
                )));
                label.setAdjustsFontForContentSizeCategory(true);
                label.setAdjustsFontSizeToFitWidth(true);
                label.setMinimumScaleFactor(0.5);
            }
            let reload = UIButton::buttonWithType(UIButtonType::System, mtm);
            reload.setImage_forState(
                UIImage::systemImageNamed(&NSString::from_str("arrow.clockwise")).as_deref(),
                UIControlState::Normal,
            );
            for (button, key) in [(&close, "close"), (&reload, "retry")] {
                let _: () = msg_send![button, setAccessibilityLabel: &*NSString::from_str(language.text(key))];
                button.layer().setCornerRadius(14.0);
                button.layer().setBorderWidth(1.0);
            }
            let status = UILabel::new(mtm);
            status.setFont(Some(&UIFont::preferredFontForTextStyle(
                UIFontTextStyleBody,
            )));
            status.setAdjustsFontForContentSizeCategory(true);
            status.setNumberOfLines(0);
            let notice = UIScrollView::new(mtm);
            notice.setContentInsetAdjustmentBehavior(
                UIScrollViewContentInsetAdjustmentBehavior::Never,
            );
            notice.addSubview(&status);
            let bar = UIVisualEffectView::new(mtm);
            bar.setUserInteractionEnabled(false);
            page.setOpaque(false);
            let value = Self::alloc(mtm).set_ivars(RemoteIvars {
                question: RefCell::new(None),
                page,
                close,
                reload,
                status,
                notice,
                bar,
                scrolled: Cell::new(false),
                theme: Cell::new(theme),
                visible: Cell::new(false),
                ready: Cell::new(false),
                epoch: Cell::new(0),
                sampler: RefCell::new(None),
                sampling: Cell::new(false),
                target,
                language,
                document,
                id,
                failed: Cell::new(false),
                closing: Cell::new(false),
            });
            let controller: Retained<Self> = msg_send![super(value), init];
            let root = UIView::new(mtm);
            root.addSubview(&controller.ivars().page);
            root.addSubview(&controller.ivars().bar);
            root.addSubview(&controller.ivars().close);
            root.addSubview(&controller.ivars().reload);
            root.addSubview(&controller.ivars().notice);
            controller.setView(Some(&root));
            controller.paint(theme);
            controller.setModalPresentationStyle(UIModalPresentationStyle::FullScreen);
            controller.setModalInPresentation(true);
            controller.ivars().close.addTarget_action_forControlEvents(
                Some(&controller),
                sel!(closeRemote:),
                UIControlEvents::TouchUpInside,
            );
            controller.ivars().reload.addTarget_action_forControlEvents(
                Some(&controller),
                sel!(reloadRemote:),
                UIControlEvents::TouchUpInside,
            );
            let delegate = ProtocolObject::<dyn WKNavigationDelegate>::from_ref(&*controller);
            let _: () = msg_send![&controller.ivars().page, setNavigationDelegate: delegate];
            let delegate = ProtocolObject::<dyn WKUIDelegate>::from_ref(&*controller);
            let _: () = msg_send![&controller.ivars().page, setUIDelegate: delegate];
            let scroll: Retained<UIScrollView> = msg_send![&controller.ivars().page, scrollView];
            hide_top_edge_effect(&scroll);
            scroll.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
            controller
        }
    }
    /// Web links leave for the system browser; the peer's page never navigates
    /// this view, and only a tapped link of its main frame counts.
    fn open_link(&self, action: &WKNavigationAction) -> bool {
        if !self.ivars().visible.get() || self.ivars().question.borrow().is_some() {
            return false;
        }
        let url = unsafe {
            if action.navigationType() != WKNavigationType::LinkActivated
                || action.shouldPerformDownload()
                || !action
                    .sourceFrame()
                    .is_some_and(|frame| frame.isMainFrame())
            {
                return false;
            }
            action.request().URL().and_then(|url| url.absoluteString())
        };
        let Some(url) = url
            .and_then(|url| qr_web_url(&url.to_string()))
            .filter(|url| url.scheme() == "https")
            .and_then(|url| NSURL::URLWithString(&NSString::from_str(url.as_str())))
        else {
            return false;
        };
        unsafe {
            UIApplication::sharedApplication(MainThreadMarker::from(self))
                .openURL_options_completionHandler(&url, &NSDictionary::new(), None);
        }
        true
    }
    fn ask(&self, message: &NSString, answer: RcBlock<dyn Fn(Bool)>) {
        if self.ivars().closing.get()
            || !self.ivars().visible.get()
            || self.presentedViewController().is_some()
            || self.ivars().question.borrow().is_some()
        {
            answer.call((Bool::NO,));
            return;
        }
        let mtm = MainThreadMarker::from(self);
        let language = self.ivars().language;
        let panel = UIAlertController::alertControllerWithTitle_message_preferredStyle(
            None,
            Some(message),
            UIAlertControllerStyle::Alert,
            mtm,
        );
        for (key, style, value) in [
            ("cancel", UIAlertActionStyle::Cancel, false),
            ("ok", UIAlertActionStyle::Default, true),
        ] {
            let controller = Weak::new(self);
            let chosen = RcBlock::new(move |_: std::ptr::NonNull<UIAlertAction>| {
                if let Some(controller) = controller.load() {
                    controller.answer(value, false);
                }
            });
            panel.addAction(&UIAlertAction::actionWithTitle_style_handler(
                Some(&NSString::from_str(language.text(key))),
                style,
                Some(&chosen),
                mtm,
            ));
        }
        *self.ivars().question.borrow_mut() = Some(Question {
            panel: panel.clone(),
            answer,
        });
        self.presentViewController_animated_completion(&panel, true, None);
    }
    /// Gives the one answer. A panel still on screen would make the dismissal
    /// of this controller close only that panel, so it goes first.
    fn answer(&self, value: bool, dismiss: bool) {
        let question = self.ivars().question.borrow_mut().take();
        let Some(question) = question else {
            return;
        };
        if dismiss {
            question
                .panel
                .dismissViewControllerAnimated_completion(false, None);
        }
        question.answer.call((Bool::new(value),));
    }
    fn load(&self) {
        if self.ivars().closing.get() {
            return;
        }
        if !self.ivars().target.live(now_ms()) {
            self.failure("expired");
            return;
        }
        self.answer(false, true);
        self.stop_sampling();
        self.ivars().ready.set(false);
        self.ivars().failed.set(false);
        self.ivars().page.setHidden(false);
        self.ivars().status.setText(Some(&NSString::from_str(
            self.ivars().language.text("loading"),
        )));
        self.ivars().notice.setHidden(false);
        self.ivars().reload.setEnabled(false);
        if let Some(root) = self.view() {
            root.setNeedsLayout();
        }
        unsafe {
            let done: Option<&DynBlock<dyn Fn()>> = None;
            let _: () = msg_send![&self.ivars().page, setAllMediaPlaybackSuspended: false, completionHandler: done];
            let url = NSURL::URLWithString(&NSString::from_str(self.ivars().target.entry()))
                .expect("validated Remote URL");
            let request = NSURLRequest::requestWithURL(&url);
            let _: Option<Retained<AnyObject>> =
                msg_send![&self.ivars().page, loadRequest: &*request];
        }
    }
    fn failure(&self, key: &str) {
        if self.ivars().closing.get() {
            return;
        }
        self.answer(false, true);
        self.stop_sampling();
        self.ivars().ready.set(false);
        self.ivars().failed.set(true);
        self.ivars()
            .status
            .setText(Some(&NSString::from_str(self.ivars().language.text(key))));
        self.ivars().notice.setHidden(false);
        self.ivars().reload.setEnabled(key != "expired");
        // Stop any page audio as well as covering a failed document. Neither
        // NSError text nor a QR invitation is interpolated into a web page.
        unsafe {
            let _: () = msg_send![&self.ivars().page, stopLoading];
            let done: Option<&DynBlock<dyn Fn()>> = None;
            let _: () = msg_send![&self.ivars().page, setAllMediaPlaybackSuspended: true, completionHandler: done];
        }
        self.ivars().page.setHidden(true);
        if let Some(root) = self.view() {
            root.setNeedsLayout();
        }
    }
    fn navigation_error(&self, page: &HostWebView, error: &NSError) {
        // Cancellation is expected after our own denied navigation or close.
        if std::ptr::eq(page, &*self.ivars().page) && error.code() != -999 {
            self.failure("failed");
        }
    }
}

pub(crate) fn busy() -> bool {
    SESSION.with(|slot| slot.borrow().is_some())
}

fn request(
    client: &NativeJsonClient,
    document: &str,
    options: &RemoteOptions,
    action: &str,
) -> Result<serde_json::Value, &'static str> {
    let reply = client.execute(NativeJsonRequest {
        method: "POST".into(),
        path: "/api/host/remote-mode".into(),
        client_id: options.client_id.clone(),
        body: Some(
            serde_json::json!({"action":action,"document_id":document,"lease_id":options.lease_id}),
        ),
    })?;
    if reply.status != 200 || reply.body["ok"] != true {
        return Err("ios_remote_lease");
    }
    Ok(reply.body["data"].clone())
}

/// Admission repeats the target and actual Host lease checks natively. Only
/// value objects cross the worker boundary; UIKit stays on the main thread.
pub(crate) fn start(
    host: &HostWebView,
    policy: HostFramePolicy,
    document: String,
    id: u32,
    raw: String,
    options: RemoteOptions,
    client: Option<NativeJsonClient>,
) {
    let Some(client) = client else {
        reply_data(host, &document, id, None);
        return;
    };
    if busy() || crate::ios_export::busy() || crate::ios_local_video::busy() {
        reply_data(host, &document, id, None);
        return;
    }
    SESSION.with(|slot| {
        *slot.borrow_mut() = Some(Session {
            host: Weak::new(host),
            policy,
            document: document.clone(),
            id,
            controller: None,
            client: client.clone(),
            options: options.clone(),
            closing: false,
            cancelled: false,
            failure: None,
            scene_observer: None,
        })
    });
    // Keep the Host and its suspension lease. Only original-file reads stop.
    crate::ios_local_video::remote(true);
    let worker_document = document.clone();
    let worker = std::thread::Builder::new()
        .name("bilikara-ios-remote-check".into())
        .spawn(move || {
            let result = (|| {
                let own = bilikara_runtime::local_transport_addresses()
                    .into_iter()
                    .map(|address| address.to_string())
                    .collect::<Vec<_>>();
                // Enumeration failure/absence cannot prove another LAN endpoint.
                let target =
                    RemoteTarget::parse(&raw, &own, now_ms()).ok_or("ios_remote_target")?;
                if own.is_empty() && !target.is_public() {
                    return Err("ios_remote_network");
                }
                if request(&client, &worker_document, &options, "check")?["active"] != true {
                    return Err("ios_remote_lease");
                }
                Ok(target)
            })();
            let result = Mutex::new(Some(result));
            let done = RcBlock::new(move || {
                if let Some(result) = result.lock().unwrap_or_else(|p| p.into_inner()).take() {
                    prepared(&worker_document, id, result);
                }
            });
            unsafe {
                NSOperationQueue::mainQueue().addOperationWithBlock(&done);
            }
        });
    if worker.is_err() {
        prepared(&document, id, Err("ios_remote_worker"));
    }
}

fn prepared(document: &str, id: u32, result: Result<RemoteTarget, &'static str>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let target = match result {
        Ok(target) => target,
        Err(code) => {
            SESSION.with(|slot| {
                if let Some(session) = slot
                    .borrow_mut()
                    .as_mut()
                    .filter(|s| s.document == document && s.id == id)
                {
                    session.failure = Some(code);
                }
            });
            close(document, id, true);
            return;
        }
    };
    let ready = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let session = slot.as_mut().filter(|session| {
            session.document == document && session.id == id && !session.closing
        })?;
        let host = session.host.load()?;
        let current = unsafe { host.url() }?.absoluteString()?;
        if !session
            .policy
            .allows(true, true, &current.to_string(), &current.to_string())
            || !target.live(now_ms())
        {
            return None;
        }
        let window = host.window()?;
        let scene = window.windowScene()?;
        if scene.activationState() != UISceneActivationState::ForegroundActive {
            return None;
        }
        let presenter = window.rootViewController()?;
        if presenter.presentedViewController().is_some() {
            return None;
        }
        let controller = RemoteController::new(
            target,
            Language::parse(&session.options.language)?,
            session.options.theme,
            document.into(),
            id,
            mtm,
        );
        session.controller = Some(controller.clone());
        Some((host, presenter, controller, scene))
    });
    let Some((host, presenter, controller, scene)) = ready else {
        SESSION.with(|slot| {
            if let Some(session) = slot
                .borrow_mut()
                .as_mut()
                .filter(|s| s.document == document && s.id == id)
            {
                session.failure = Some("ios_remote_present");
            }
        });
        close(document, id, true);
        return;
    };
    let disconnected_document = document.to_owned();
    let disconnected = RcBlock::new(move |_| {
        fail_and_close(&disconnected_document, id, "ios_remote_scene");
    });
    let observer = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(&NSString::from_str("UISceneDidDisconnectNotification")),
            Some(AsRef::<AnyObject>::as_ref(&*scene)),
            Some(&NSOperationQueue::mainQueue()),
            &disconnected,
        )
    };
    SESSION.with(|slot| {
        if let Some(session) = slot
            .borrow_mut()
            .as_mut()
            .filter(|s| s.document == document && s.id == id)
        {
            session.scene_observer = Some(observer);
        }
    });
    let ready_document = document.to_owned();
    let page = controller.clone();
    let completion = RcBlock::new(move || {
        // UIKit calls this after the presented controller's viewDidAppear.
        // Until then JS retains its admission/cancellation deadline.
        let host = SESSION.with(|slot| {
            let slot = slot.borrow();
            let session = slot
                .as_ref()
                .filter(|s| s.document == ready_document && s.id == id && !s.closing)?;
            let host = session.host.load()?;
            let url = unsafe { host.url() }?.absoluteString()?;
            if !session
                .policy
                .allows(true, true, &url.to_string(), &url.to_string())
            {
                return None;
            }
            let scene = page.view()?.window()?.windowScene()?;
            if scene.activationState() != UISceneActivationState::ForegroundActive
                || page.presentingViewController().is_none()
            {
                return None;
            }
            Some(host)
        });
        if let Some(host) = host {
            reply_data(
                &host,
                &ready_document,
                id,
                Some(serde_json::json!({"status":"presented"})),
            );
            crate::ios_platform::keep_awake(false);
            page.load();
        } else {
            fail_and_close(&ready_document, id, "ios_remote_present");
            // A cancellation may have released the Session before UIKit
            // completed presenting. Never leave that orphaned controller up.
            if !SESSION.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .is_some_and(|s| s.document == ready_document && s.id == id)
            }) {
                page.dismissViewControllerAnimated_completion(false, None);
            }
        }
    });
    // Renderer retirement was awaited by the trusted Host workflow. Suspend
    // residual Web media as an additional native fence, including late tasks.
    unsafe {
        let done: Option<&DynBlock<dyn Fn()>> = None;
        let _: () = msg_send![&host,setAllMediaPlaybackSuspended:true,completionHandler:done];
    }
    presenter.presentViewController_animated_completion(&controller, true, Some(&completion));
}

fn fail_and_close(document: &str, id: u32, code: &'static str) {
    SESSION.with(|slot| {
        if let Some(session) = slot
            .borrow_mut()
            .as_mut()
            .filter(|s| s.document == document && s.id == id)
        {
            session.failure = Some(code);
        }
    });
    close(document, id, true);
}

fn close(document: &str, id: u32, notify: bool) {
    let work=SESSION.with(|slot| {
        let mut slot=slot.borrow_mut();
        let session=slot.as_mut().filter(|session|session.document==document && session.id==id && !session.closing)?;
        session.closing=true; session.cancelled|=!notify;
        if let Some(controller)=&session.controller {
            controller.ivars().closing.set(true);
            controller.stop_sampling();
            controller.ivars().close.setEnabled(false);
            controller.ivars().reload.setEnabled(false);
            unsafe {
                let _:()=msg_send![&controller.ivars().page,stopLoading];
                let done:Option<&DynBlock<dyn Fn()>>=None;
                let _:()=msg_send![&controller.ivars().page,setAllMediaPlaybackSuspended:true,completionHandler:done];
            }
        }
        Some((session.client.clone(),session.options.clone(),session.controller.clone()))
    });
    let Some((client, options, controller)) = work else {
        return;
    };
    if let Some(controller) = controller {
        controller.answer(false, true);
    }
    let worker_document = document.to_owned();
    let worker = std::thread::Builder::new()
        .name("bilikara-ios-remote-return".into())
        .spawn(move || {
            let result = Mutex::new(Some(request(&client, &worker_document, &options, "end")));
            let done = RcBlock::new(move || {
                if let Some(result) = result.lock().unwrap_or_else(|p| p.into_inner()).take() {
                    released(&worker_document, id, result);
                }
            });
            unsafe {
                NSOperationQueue::mainQueue().addOperationWithBlock(&done);
            }
        });
    if worker.is_err() {
        released(document, id, Err("ios_remote_worker"));
    }
}

fn released(document: &str, id: u32, result: Result<serde_json::Value, &'static str>) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let retry = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(session) = slot
            .as_mut()
            .filter(|s| s.document == document && s.id == id)
        else {
            return false;
        };
        if result.is_err() && !session.cancelled && session.failure.is_none() {
            // Keep the known lease and native Close action. A transport timeout
            // never pretends that Rust released the playback suspension.
            if let Some(controller) = &session.controller {
                session.closing = false;
                controller.ivars().closing.set(false);
                controller.ivars().close.setEnabled(true);
                controller.failure("failed");
                return true;
            }
        }
        false
    });
    if retry {
        return;
    }
    let controller = SESSION.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|s| s.document == document && s.id == id)
            .and_then(|s| s.controller.clone())
    });
    let result = result.ok();
    let document = document.to_owned();
    let done = RcBlock::new(move || {
        finish(&document, id, result.clone());
    });
    if let Some(controller) = controller {
        unsafe {
            let delegate: Option<&ProtocolObject<dyn WKNavigationDelegate>> = None;
            let _: () = msg_send![&controller.ivars().page,setNavigationDelegate:delegate];
            let delegate: Option<&ProtocolObject<dyn WKUIDelegate>> = None;
            let _: () = msg_send![&controller.ivars().page,setUIDelegate:delegate];
        }
        if controller.presentingViewController().is_some()
            && controller
                .view()
                .is_some_and(|view| view.window().is_some())
        {
            controller.dismissViewControllerAnimated_completion(true, Some(&done));
        } else {
            done.call(());
        }
    } else {
        done.call(());
    }
}

fn finish(document: &str, id: u32, result: Option<serde_json::Value>) {
    let session = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot
            .as_ref()
            .is_some_and(|s| s.document == document && s.id == id)
        {
            slot.take()
        } else {
            None
        }
    });
    let Some(session) = session else {
        return;
    };
    crate::ios_local_video::remote(false);
    crate::ios_platform::keep_awake(true);
    let Some(host) = session.host.load() else {
        notify_closed_waiter();
        return;
    };
    unsafe {
        let done: Option<&DynBlock<dyn Fn()>> = None;
        let _: () = msg_send![&host,setAllMediaPlaybackSuspended:false,completionHandler:done];
    }
    notify_closed_waiter();
    let current = unsafe { host.url() }.and_then(|url| url.absoluteString());
    if !session.cancelled
        && current.is_some_and(|url| {
            session
                .policy
                .allows(true, true, &url.to_string(), &url.to_string())
        })
    {
        let mut data = result.unwrap_or_else(|| serde_json::json!({}));
        data["native_closed"] = serde_json::json!(true);
        data["status"] = serde_json::json!(if session.failure.is_some() {
            "failed"
        } else {
            "returned"
        });
        if let Some(code) = session.failure {
            data["errorCode"] = serde_json::json!(code);
        }
        reply_data(&host, &session.document, session.id, Some(data));
    }
    // Controller, navigation delegate and ephemeral cookie/cache storage die
    // only after UIKit has completed dismissal, with no surviving web bridge.
}

pub(crate) fn cancel(document: &str, id: Option<u32>, retire: bool) -> bool {
    CLOSE_WAITER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|waiter| {
            if let Some(id) = id {
                waiter.document == document && waiter.id == id
            } else if retire {
                waiter.document == document
            } else {
                waiter.document != document
            }
        }) {
            slot.take();
        }
    });
    let key = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let session = slot.as_mut().filter(|session| {
            if let Some(id) = id {
                session.document == document && session.id == id
            } else if retire {
                session.document == document
            } else {
                session.document != document
            }
        })?;
        // A same-document Cancel (including an admission deadline) keeps the
        // pending bridge promise until end + dismissal completes. Retiring or
        // replacing the whole Host document has no caller left to notify.
        let notify = id.is_some() && !retire;
        if notify {
            session.failure = Some("ios_remote_cancelled");
        } else {
            session.cancelled = true;
        }
        Some((session.document.clone(), session.id, notify))
    });
    if let Some((document, id, notify)) = key {
        close(&document, id, notify);
        true
    } else {
        false
    }
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Shared Apple AVFoundation/AudioQueue execution; only the stage and
// mobile audio session are platform-specific.
// No cache lookup, queue mutation, pitch processing or program policy here.
// UIKit is main-thread-only. Decoder and audio queue are worker-owned.
#import <AVFoundation/AVFoundation.h>
#import <TargetConditionals.h>
#if TARGET_OS_IPHONE
#import <AVFAudio/AVFAudio.h>
#endif
#import <AudioToolbox/AudioToolbox.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <QuartzCore/QuartzCore.h>
#if TARGET_OS_IPHONE
#import <UIKit/UIKit.h>
typedef UIView BKStageView;
typedef UIColor BKStageColor;
#else
#import <AppKit/AppKit.h>
typedef NSView BKStageView;
typedef NSColor BKStageColor;
#endif
#import <WebKit/WebKit.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>
#include <fcntl.h>
#include <sys/param.h>

// Twelve buffers keep about 250 ms ahead of the device, so a slow decode or
// command on the shared worker cannot starve the queue.
enum { BK_RATE = 48000, BK_CHUNK = 1024, BK_BUFFERS = 12 };

@interface BKNativeStage : NSObject {
@public
    __weak WKWebView *web;
    BKStageView *matte;
    AVSampleBufferDisplayLayer *display;
    BKStageColor *underBackground;
#if TARGET_OS_IPHONE
    UIColor *background, *scrollBackground;
#else
    BOOL drawsBackground;
#endif
    BOOL originalOpaque, transparent, visible, enabled;
    CGRect hostRect;
    // Dual-screen Audience (main thread). While its stage is visible the one
    // matte and display layer sit beneath that view; the decoder, clock and
    // audio stay with the Host. Never part of availability or failure.
    __weak WKWebView *audience;
    CGRect audienceRect;
    BKStageColor *audienceUnder;
#if TARGET_OS_IPHONE
    UIColor *audienceBackground, *audienceScrollBackground;
    BOOL audienceOpaque;
#else
    BOOL audienceDrawsBackground;
#endif
    BOOL audienceVisible, audienceTransparent;
    // The last enqueued picture (main thread), repainted after a move.
    CMSampleBufferRef lastSample;
    atomic_uint_fast64_t generation, deliveredGeneration, delivered;
    atomic_bool queued, foreground, interrupted, failed, pauseRequested, audioReset, windowClosed;
    id inactiveObserver, activeObserver, interruptionObserver, routeObserver, servicesObserver, windowCloseObserver;
    id audienceCloseObserver;
}
@end

@implementation BKNativeStage
- (void)dealloc {
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    if (inactiveObserver) [center removeObserver:inactiveObserver];
    if (activeObserver) [center removeObserver:activeObserver];
    if (interruptionObserver) [center removeObserver:interruptionObserver];
    if (routeObserver) [center removeObserver:routeObserver];
    if (servicesObserver) [center removeObserver:servicesObserver];
    if (windowCloseObserver) [center removeObserver:windowCloseObserver];
    if (audienceCloseObserver) [center removeObserver:audienceCloseObserver];
    if (lastSample) CFRelease(lastSample);
}
@end

static BKNativeStage *stage_ref(void *raw) { return (__bridge BKNativeStage *)raw; }

static void audience_visibility(BKNativeStage *s, BOOL show) {
    WKWebView *a = s->audience;
    if (show && !s->audienceTransparent) {
#if TARGET_OS_IPHONE
        s->audienceOpaque = a.opaque;
        s->audienceBackground = a.backgroundColor;
        s->audienceScrollBackground = a.scrollView.backgroundColor;
        s->audienceUnder = a.underPageBackgroundColor;
        a.opaque = NO;
        a.backgroundColor = UIColor.clearColor;
        a.scrollView.backgroundColor = UIColor.clearColor;
        a.underPageBackgroundColor = UIColor.clearColor;
#else
        @try {
            s->audienceDrawsBackground = [[a valueForKey:@"drawsBackground"] boolValue];
            s->audienceUnder = a.underPageBackgroundColor;
            [a setValue:@NO forKey:@"drawsBackground"];
            a.underPageBackgroundColor = NSColor.clearColor;
        } @catch (NSException *exception) {
            s->matte.hidden = YES;
            return;
        }
#endif
        s->audienceTransparent = YES;
    } else if (!show && s->audienceTransparent) {
        if (a) {
#if TARGET_OS_IPHONE
            a.opaque = s->audienceOpaque;
            a.backgroundColor = s->audienceBackground;
            a.scrollView.backgroundColor = s->audienceScrollBackground;
            a.underPageBackgroundColor = s->audienceUnder;
#else
            @try {
                [a setValue:@(s->audienceDrawsBackground) forKey:@"drawsBackground"];
                a.underPageBackgroundColor = s->audienceUnder;
            } @catch (NSException *exception) {}
#endif
        }
        s->audienceTransparent = NO;
    }
}

static void stage_visibility(BKNativeStage *s) {
    WKWebView *w = s->web, *a = s->audience;
    BOOL elsewhere = s->audienceVisible && a && a.superview && s->matte.superview == a.superview;
    BOOL show = s->enabled && !elsewhere && s->visible && w.superview && s->matte.superview == w.superview;
    s->matte.hidden = !(show || (s->enabled && elsewhere));
    audience_visibility(s, s->enabled && elsewhere);
    if (show && !s->transparent) {
#if TARGET_OS_IPHONE
        s->originalOpaque = w.opaque;
        s->background = w.backgroundColor;
        s->scrollBackground = w.scrollView.backgroundColor;
        s->underBackground = w.underPageBackgroundColor;
        w.opaque = NO;
        w.backgroundColor = UIColor.clearColor;
        w.scrollView.backgroundColor = UIColor.clearColor;
        w.underPageBackgroundColor = UIColor.clearColor;
#else
        // Tauri enables macOS WebKit private API for transparent webviews.
        // Do not let a missing selector leave an opaque native stage admitted.
        @try {
            s->drawsBackground = [[w valueForKey:@"drawsBackground"] boolValue];
            s->underBackground = w.underPageBackgroundColor;
            [w setValue:@NO forKey:@"drawsBackground"];
            w.underPageBackgroundColor = NSColor.clearColor;
        } @catch (NSException *exception) {
            s->matte.hidden = YES;
            atomic_store(&s->failed, true);
            return;
        }
#endif
        s->transparent = YES;
    } else if (!show && s->transparent) {
#if TARGET_OS_IPHONE
        w.opaque = s->originalOpaque;
        w.backgroundColor = s->background;
        w.scrollView.backgroundColor = s->scrollBackground;
        w.underPageBackgroundColor = s->underBackground;
#else
        @try {
            [w setValue:@(s->drawsBackground) forKey:@"drawsBackground"];
            w.underPageBackgroundColor = s->underBackground;
        } @catch (NSException *exception) {
            atomic_store(&s->failed, true);
        }
#endif
        s->transparent = NO;
    }
}

void *bk_apple_stage_create(void *raw) {
    if (!NSThread.isMainThread || !raw) return NULL;
    WKWebView *w = (__bridge WKWebView *)raw;
    BKNativeStage *s = [BKNativeStage new];
    s->web = w;
    atomic_init(&s->generation, 0);
    atomic_init(&s->deliveredGeneration, UINT64_MAX);
    atomic_init(&s->delivered, 0);
    atomic_init(&s->queued, false);
    atomic_init(&s->failed, false);
    atomic_init(&s->pauseRequested, false);
    atomic_init(&s->audioReset, false);
    atomic_init(&s->windowClosed, false);
#if TARGET_OS_IPHONE
    atomic_init(&s->foreground, UIApplication.sharedApplication.applicationState == UIApplicationStateActive);
#else
    // Desktop playback continues when the user switches applications.
    atomic_init(&s->foreground, true);
    if (@available(macOS 12.0, *)) {
        @try { (void)[w valueForKey:@"drawsBackground"]; }
        @catch (NSException *exception) { return NULL; }
    } else { return NULL; }
#endif
    atomic_init(&s->interrupted, false);
    s->matte = [[BKStageView alloc] initWithFrame:CGRectZero];
#if TARGET_OS_IPHONE
    s->matte.backgroundColor = UIColor.blackColor;
    s->matte.userInteractionEnabled = NO;
    s->matte.clipsToBounds = YES;
#else
    s->matte.wantsLayer = YES;
    s->matte.layer.backgroundColor = NSColor.blackColor.CGColor;
    s->matte.layer.masksToBounds = YES;
#endif
    s->matte.hidden = YES;
    s->display = [AVSampleBufferDisplayLayer layer];
    s->display.videoGravity = AVLayerVideoGravityResizeAspect;
    [s->matte.layer addSublayer:s->display];
#if TARGET_OS_IPHONE
    __weak BKNativeStage *weak = s;
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    s->inactiveObserver = [center addObserverForName:UIApplicationWillResignActiveNotification object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) {
        BKNativeStage *state = weak;
        if (state) atomic_store(&state->foreground, false);
    }];
    s->activeObserver = [center addObserverForName:UIApplicationDidBecomeActiveNotification object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) {
        BKNativeStage *state = weak;
        if (state) atomic_store(&state->foreground, true);
    }];
    s->interruptionObserver = [center addObserverForName:AVAudioSessionInterruptionNotification object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) {
        BKNativeStage *state = weak;
        if (!state) return;
        NSNumber *kind = note.userInfo[AVAudioSessionInterruptionTypeKey];
        if (kind.unsignedIntegerValue == AVAudioSessionInterruptionTypeBegan)
            atomic_store(&state->interrupted, true);
        else {
            NSNumber *options = note.userInfo[AVAudioSessionInterruptionOptionKey];
            if (!(options.unsignedIntegerValue & AVAudioSessionInterruptionOptionShouldResume))
                atomic_store(&state->pauseRequested, true);
            atomic_store(&state->interrupted, false);
        }
    }];
    s->routeObserver = [center addObserverForName:AVAudioSessionRouteChangeNotification object:nil
        queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) {
        BKNativeStage *state = weak;
        if (!state) return;
        NSNumber *reason = note.userInfo[AVAudioSessionRouteChangeReasonKey];
        if (reason.unsignedIntegerValue == AVAudioSessionRouteChangeReasonNewDeviceAvailable ||
            reason.unsignedIntegerValue == AVAudioSessionRouteChangeReasonOldDeviceUnavailable)
            atomic_store(&state->audioReset, true);
    }];
    s->servicesObserver = [center addObserverForName:AVAudioSessionMediaServicesWereResetNotification object:nil
        queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) {
        (void)note;
        BKNativeStage *state = weak;
        if (state) {
            // Apple's media-service restart invalidates the existing queue and
            // requires a new explicit user start.
            atomic_store(&state->pauseRequested, true);
            atomic_store(&state->audioReset, true);
            atomic_store(&state->interrupted, false);
        }
    }];
#else
    if (w.window) {
        __weak BKNativeStage *weak = s;
        s->windowCloseObserver = [NSNotificationCenter.defaultCenter
            addObserverForName:NSWindowWillCloseNotification object:w.window queue:NSOperationQueue.mainQueue
            usingBlock:^(NSNotification *note) {
                (void)note;
                BKNativeStage *state = weak;
                if (state) atomic_store(&state->windowClosed, true);
            }];
    }
#endif
    return (__bridge_retained void *)s;
}

bool bk_apple_stage_available(void *raw) {
    return NSThread.isMainThread && raw && stage_ref(raw)->web.superview != nil;
}

bool bk_apple_stage_preference(void) {
    return [NSUserDefaults.standardUserDefaults boolForKey:@"bilikaraNativePlaybackEnabled"];
}
void bk_apple_stage_set_preference(bool value) {
    [NSUserDefaults.standardUserDefaults setBool:value forKey:@"bilikaraNativePlaybackEnabled"];
}

// Geometry is in a trusted page's CSS viewport points (the existing iOS
// bridges fix page zoom to 1). Returns an empty rectangle when nothing shows.
static CGRect stage_rect(WKWebView *w, double x, double y, double width, double height) {
#if TARGET_OS_IPHONE
    return CGRectIntersection(w.bounds, CGRectMake(x, y, width, height));
#else
    CGFloat zoom = w.pageZoom;
    if (!isfinite(zoom) || zoom <= 0) zoom = 1;
    CGFloat top = y * zoom;
    CGFloat h = height * zoom;
    CGRect bounds = w.bounds;
    return CGRectIntersection(bounds, CGRectMake(bounds.origin.x + x * zoom,
        w.isFlipped ? bounds.origin.y + top : CGRectGetMaxY(bounds) - top - h,
        width * zoom, h));
#endif
}

// Re-shows the retained picture after the layer moved to another view tree;
// a paused worker sends no new frame.
static void stage_repaint(BKNativeStage *s) {
    if (!s->lastSample || s->display.status == AVQueuedSampleBufferRenderingStatusFailed) return;
    [s->display flush];
    [s->display enqueueSampleBuffer:s->lastSample];
}

// Main thread. The Audience owns the picture while it reports a visible
// stage; otherwise the Host does. Only the paint target changes.
static void stage_place(BKNativeStage *s) {
    WKWebView *host = s->web, *aud = s->audience;
    BOOL elsewhere = s->audienceVisible && aud && aud.superview;
    WKWebView *target = elsewhere ? aud : host;
    if ((elsewhere || s->visible) && target && target.superview) {
        BOOL moved = s->matte.superview != target.superview;
        if (moved) {
            [s->matte removeFromSuperview];
#if TARGET_OS_IPHONE
            [target.superview insertSubview:s->matte belowSubview:target];
#else
            [target.superview addSubview:s->matte positioned:NSWindowBelow relativeTo:target];
#endif
        }
        [CATransaction begin];
        [CATransaction setDisableActions:YES];
        s->matte.frame = [target convertRect:(elsewhere ? s->audienceRect : s->hostRect) toView:target.superview];
        s->display.frame = s->matte.bounds;
        [CATransaction commit];
        if (moved && s->enabled) stage_repaint(s);
    }
    stage_visibility(s);
}

// Native pixels remain behind DOM overlays.
bool bk_apple_stage_surface(void *raw, bool visible, double x, double y, double width, double height) {
    if (!NSThread.isMainThread || !raw) return false;
    BKNativeStage *s = stage_ref(raw);
    WKWebView *w = s->web;
    if (!w || !w.superview) return false;
    s->visible = NO;
    if (visible) {
        CGRect rect = stage_rect(w, x, y, width, height);
        if (!CGRectIsNull(rect) && !CGRectIsEmpty(rect)) {
            s->hostRect = rect;
            s->visible = YES;
        }
    }
    stage_place(s);
    return true;
}

// Main thread. Switching or detaching the Audience restores its background
// and takes the matte out of its view tree before that window can go away.
static void stage_set_audience(BKNativeStage *s, WKWebView *next) {
    WKWebView *old = s->audience;
    if (old == next) return;
    s->audienceVisible = NO;
    stage_visibility(s);
    if (old && s->matte.superview && s->matte.superview == old.superview) [s->matte removeFromSuperview];
    s->audienceTransparent = NO;
    if (s->audienceCloseObserver) {
        [NSNotificationCenter.defaultCenter removeObserver:s->audienceCloseObserver];
        s->audienceCloseObserver = nil;
    }
    s->audience = next;
#if !TARGET_OS_IPHONE
    if (next.window) {
        __weak BKNativeStage *weak = s;
        // Synchronous on the closing (main) thread, before the window's views go.
        s->audienceCloseObserver = [NSNotificationCenter.defaultCenter
            addObserverForName:NSWindowWillCloseNotification object:next.window queue:nil
            usingBlock:^(NSNotification *note) {
                (void)note;
                BKNativeStage *state = weak;
                if (!state || !NSThread.isMainThread) return;
                stage_set_audience(state, nil);
                stage_place(state);
            }];
    }
#endif
}

// The dual-screen Audience WKWebView (NULL detaches), main thread only. Its
// rectangle uses the same conversion as the Host's; a closed or hidden
// Audience returns the picture to the Host stage.
bool bk_apple_stage_target(void *raw, void *view, bool visible, double x, double y, double width, double height) {
    if (!NSThread.isMainThread || !raw) return false;
    BKNativeStage *s = stage_ref(raw);
    WKWebView *next = (__bridge WKWebView *)view;
    stage_set_audience(s, next);
    s->audienceVisible = NO;
    if (next && visible && next.superview) {
        CGRect rect = stage_rect(next, x, y, width, height);
        if (!CGRectIsNull(rect) && !CGRectIsEmpty(rect)) {
            s->audienceRect = rect;
            s->audienceVisible = YES;
        }
    }
    stage_place(s);
    return true;
}

uint64_t bk_apple_stage_reset(void *raw, bool enabled) {
    BKNativeStage *s = stage_ref(raw);
    uint64_t token = atomic_fetch_add(&s->generation, 1) + 1;
    atomic_store(&s->failed, false);
    if (!enabled) {
        atomic_store(&s->pauseRequested, false);
        atomic_store(&s->audioReset, false);
    }
    dispatch_async(dispatch_get_main_queue(), ^{
        if (atomic_load(&s->generation) != token) return;
        [s->display flushAndRemoveImage];
        if (s->lastSample) CFRelease(s->lastSample);
        s->lastSample = NULL;
        s->enabled = enabled;
        stage_visibility(s);
    });
    return token;
}
bool bk_apple_stage_active(void *raw) {
    BKNativeStage *s = stage_ref(raw);
    return atomic_load(&s->foreground) && !atomic_load(&s->interrupted);
}
bool bk_apple_stage_take_pause(void *raw) { return atomic_exchange(&stage_ref(raw)->pauseRequested, false); }
bool bk_apple_stage_take_audio_reset(void *raw) { return atomic_exchange(&stage_ref(raw)->audioReset, false); }
bool bk_apple_stage_failed(void *raw) {
    BKNativeStage *s = stage_ref(raw);
    // A weak reference can be read on the worker without calling a UIKit or
    // AppKit view method. The notification covers a retained but closed window.
    return !s->web || atomic_load(&s->windowClosed) || atomic_load(&s->failed);
}
static uint64_t stage_delivered(BKNativeStage *s) {
    uint64_t token = atomic_load(&s->generation);
    if (atomic_load(&s->deliveredGeneration) != token) return 0;
    uint64_t count = atomic_load(&s->delivered);
    return atomic_load(&s->generation) == token &&
        atomic_load(&s->deliveredGeneration) == token ? count : 0;
}
uint64_t bk_apple_stage_delivered(void *raw) { return stage_delivered(stage_ref(raw)); }

static bool stage_present(BKNativeStage *s, uint64_t token, CMSampleBufferRef sample) {
    if (atomic_load(&s->generation) != token || atomic_exchange(&s->queued, true)) return false;
    CFRetain(sample);
    dispatch_async(dispatch_get_main_queue(), ^{
        if (atomic_load(&s->generation) == token) {
            if (s->display.status == AVQueuedSampleBufferRenderingStatusFailed)
                atomic_store(&s->failed, true);
            else if (s->display.readyForMoreMediaData) {
                CFArrayRef attachments = CMSampleBufferGetSampleAttachmentsArray(sample, true);
                if (attachments && CFArrayGetCount(attachments)) {
                    CFMutableDictionaryRef entry = (CFMutableDictionaryRef)CFArrayGetValueAtIndex(attachments, 0);
                    CFDictionarySetValue(entry, kCMSampleAttachmentKey_DisplayImmediately, kCFBooleanTrue);
                }
                [s->display enqueueSampleBuffer:sample];
                if (s->lastSample) CFRelease(s->lastSample);
                s->lastSample = (CMSampleBufferRef)CFRetain(sample);
                if (atomic_load(&s->deliveredGeneration) == token) {
                    atomic_fetch_add(&s->delivered, 1);
                } else {
                    atomic_store(&s->delivered, 1);
                    atomic_store(&s->deliveredGeneration, token);
                }
            }
        }
        CFRelease(sample);
        atomic_store(&s->queued, false);
    });
    return true;
}

void bk_apple_stage_release(void *raw) {
    if (!raw) return;
    // The final ObjC release and all UIView operations must happen on main,
    // even when the last Rust owner was the media worker.
    dispatch_async(dispatch_get_main_queue(), ^{
        BKNativeStage *s = CFBridgingRelease(raw);
        atomic_fetch_add(&s->generation, 1);
        s->enabled = NO;
        stage_visibility(s);
        stage_set_audience(s, nil);
        [s->display flushAndRemoveImage];
        [s->matte removeFromSuperview];
    });
}

@interface BKNativeVideo : NSObject {
@public
    AVURLAsset *asset;
    AVAssetTrack *track;
    AVAssetReader *reader;
    AVAssetReaderTrackOutput *output;
    CMSampleBufferRef next, last;
    CMTime origin;
    int64_t duration;
    BOOL eof, initial;
}
@end
@implementation BKNativeVideo
- (void)dealloc {
    [reader cancelReading];
    if (next) CFRelease(next);
    if (last) CFRelease(last);
}
@end

static BKNativeVideo *video_ref(void *raw) { return (__bridge BKNativeVideo *)raw; }

void *bk_apple_video_open(int fd, int64_t *duration) {
    @autoreleasepool {
        // fd comes from the shared, pinned AppState claim, never the WebView.
        char path[MAXPATHLEN];
        if (!duration || fcntl(fd, F_GETPATH, path) == -1) return NULL;
        NSString *name = [NSFileManager.defaultManager stringWithFileSystemRepresentation:path length:strlen(path)];
        if (!name) return NULL;
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:name]
                                              options:@{AVURLAssetPreferPreciseDurationAndTimingKey:@YES}];
        AVAssetTrack *track = [asset tracksWithMediaType:AVMediaTypeVideo].firstObject;
        if (!track) return NULL;
        CGSize size = track.naturalSize;
        double seconds = CMTimeGetSeconds(track.timeRange.duration);
        if (!isfinite(seconds) || seconds <= 0 || seconds > 21600 ||
            !isfinite(size.width) || !isfinite(size.height) || size.width <= 0 || size.height <= 0 ||
            size.width > 4096 || size.height > 4096 || size.width * size.height > 4096.0 * 2304.0)
            return NULL;
        BKNativeVideo *v = [BKNativeVideo new];
        v->asset = asset;
        v->track = track;
        v->origin = track.timeRange.start;
        if (!CMTIME_IS_NUMERIC(v->origin)) return NULL;
        v->duration = llround(seconds * BK_RATE);
        *duration = v->duration;
        return (__bridge_retained void *)v;
    }
}
bool bk_apple_video_seek(void *raw, int64_t frame) {
    @autoreleasepool {
        BKNativeVideo *v = video_ref(raw);
        [v->reader cancelReading];
        v->reader = nil;
        v->output = nil;
        if (v->next) { CFRelease(v->next); v->next = NULL; }
        if (v->last) { CFRelease(v->last); v->last = NULL; }
        v->eof = NO;
        v->initial = YES;
        NSError *error = nil;
        AVAssetReader *reader = [[AVAssetReader alloc] initWithAsset:v->asset error:&error];
        if (!reader || error) return false;
        AVAssetReaderTrackOutput *output = [[AVAssetReaderTrackOutput alloc] initWithTrack:v->track outputSettings:
            @{(__bridge NSString *)kCVPixelBufferPixelFormatTypeKey:@(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)}];
        output.alwaysCopiesSampleData = NO;
        if (![reader canAddOutput:output]) return false;
        [reader addOutput:output];
        // At an exact end seek retain a final picture rather than start an
        // empty reader. Rust still owns the requested logical position.
        int64_t start = MAX(0, MIN(frame, MAX(0, v->duration - BK_RATE / 8)));
        reader.timeRange = CMTimeRangeMake(CMTimeAdd(v->origin, CMTimeMake(start, BK_RATE)),
                                           CMTimeMake(v->duration - start, BK_RATE));
        if (![reader startReading]) return false;
        v->reader = reader;
        v->output = output;
        return true;
    }
}

// 0 = waiting, 1 = picture queued, 2 = decoder EOF, -1 = failure.
// Bounded decode work and one pending main-thread frame; no JavaScript pixels.
int32_t bk_apple_video_tick(void *raw, void *surface, uint64_t token, int64_t target) {
    @autoreleasepool {
        BKNativeVideo *v = video_ref(raw);
        BKNativeStage *s = stage_ref(surface);
        if (!v->reader || atomic_load(&s->generation) != token) return -1;
        if (atomic_load(&s->queued)) return 0;
        if (v->last && !stage_delivered(s)) {
            if (stage_present(s, token, v->last)) return 1;
        }
        CMSampleBufferRef candidate = NULL;
        // Bound synchronous decode per tick; the worker services audio and
        // commands between ticks and catches up on the next one.
        CFAbsoluteTime started = CFAbsoluteTimeGetCurrent();
        for (int i = 0; i < 8; ++i) {
            if (v->eof) break;
            if (i > 0 && CFAbsoluteTimeGetCurrent() - started > 0.008) break;
            if (!v->next) v->next = [v->output copyNextSampleBuffer];
            if (!v->next) {
                AVAssetReaderStatus status = v->reader.status;
                if (status == AVAssetReaderStatusFailed || status == AVAssetReaderStatusCancelled) {
                    if (candidate) CFRelease(candidate);
                    return -1;
                }
                if (status == AVAssetReaderStatusCompleted) v->eof = YES;
                break;
            }
            CMTime timestamp = CMTimeSubtract(CMSampleBufferGetPresentationTimeStamp(v->next), v->origin);
            if (!CMTIME_IS_NUMERIC(timestamp)) {
                if (candidate) CFRelease(candidate);
                return -1;
            }
            int64_t frame = CMTimeConvertScale(timestamp, BK_RATE, kCMTimeRoundingMethod_RoundHalfAwayFromZero).value;
            if (!v->initial && frame > target + BK_RATE / 100 && target < v->duration) break;
            if (candidate) CFRelease(candidate);
            candidate = v->next;
            v->next = NULL;
            if (v->initial) { v->initial = NO; break; }
        }
        if (candidate) {
            if (v->last) CFRelease(v->last);
            v->last = candidate;
            if (stage_present(s, token, candidate)) return 1;
        }
        return v->eof ? 2 : 0;
    }
}
void bk_apple_video_close(void *raw) {
    if (raw) { @autoreleasepool { BKNativeVideo *v = CFBridgingRelease(raw); [v->reader cancelReading]; } }
}

typedef struct {
    AudioQueueRef queue;
    AudioQueueTimelineRef timeline;
    AudioQueueBufferRef buffers[BK_BUFFERS];
    atomic_uint freeMask;
    bool timelineValid;
    void *awake; // macOS: the running request, retained
} BKNativeAudio;

// A browser keeps the screen on for its own video and knows nothing of this one.
// On iOS the Host does so all the time (ios_platform.rs).
static void audio_keep_awake(BKNativeAudio *a, bool playing) {
#if TARGET_OS_IPHONE
    (void)a; (void)playing;
#else
    if (playing == (a->awake != NULL)) return;
    if (playing) {
        a->awake = (void *)CFBridgingRetain([NSProcessInfo.processInfo
            beginActivityWithOptions:NSActivityIdleDisplaySleepDisabled | NSActivityIdleSystemSleepDisabled
                              reason:@"bilikara plays a song"]);
    } else {
        id activity = CFBridgingRelease(a->awake);
        a->awake = NULL;
        [NSProcessInfo.processInfo endActivity:activity];
    }
#endif
}

static void audio_done(void *opaque, AudioQueueRef queue, AudioQueueBufferRef buffer) {
    BKNativeAudio *a = opaque;
    (void)queue;
    for (unsigned i = 0; i < BK_BUFFERS; ++i) {
        if (a->buffers[i] == buffer) {
            atomic_fetch_or_explicit(&a->freeMask, 1u << i, memory_order_release);
            break;
        }
    }
}
// Idempotent. True only once the queue is synchronously disposed. Otherwise
// the callback storage stays alive and the Rust worker keeps retrying, with
// replacement audio fenced until it succeeds.
bool bk_apple_audio_close(void *raw) {
    BKNativeAudio *a = raw;
    if (!a) return true;
    if (a->queue) {
        // Stop is best effort; synchronous disposal is the confirmation.
        AudioQueueStop(a->queue, true);
        if (a->timeline) {
            AudioQueueDisposeTimeline(a->queue, a->timeline);
            a->timeline = NULL;
        }
        if (AudioQueueDispose(a->queue, true) != noErr) return false;
        a->queue = NULL;
    }
    @autoreleasepool { audio_keep_awake(a, false); }
    free(a);
    return true;
}
static void *audio_open_failed(BKNativeAudio *a, void **unconfirmed) {
    // A partial queue that cannot be disposed is handed back for retry.
    if (!bk_apple_audio_close(a) && unconfirmed) *unconfirmed = a;
    return NULL;
}
void *bk_apple_audio_open(void **unconfirmed) {
    if (unconfirmed) *unconfirmed = NULL;
    BKNativeAudio *a = calloc(1, sizeof(*a));
    if (!a) return NULL;
    atomic_init(&a->freeMask, (1u << BK_BUFFERS) - 1);
    AudioStreamBasicDescription format = {
        .mSampleRate = BK_RATE, .mFormatID = kAudioFormatLinearPCM,
        .mFormatFlags = kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        .mBytesPerPacket = 2 * sizeof(float), .mFramesPerPacket = 1,
        .mBytesPerFrame = 2 * sizeof(float), .mChannelsPerFrame = 2, .mBitsPerChannel = 32
    };
    if (AudioQueueNewOutput(&format, audio_done, a, NULL, NULL, 0, &a->queue) ||
        AudioQueueCreateTimeline(a->queue, &a->timeline))
        return audio_open_failed(a, unconfirmed);
    for (unsigned i = 0; i < BK_BUFFERS; ++i) {
        if (AudioQueueAllocateBuffer(a->queue, BK_CHUNK * 2 * sizeof(float), &a->buffers[i]))
            return audio_open_failed(a, unconfirmed);
    }
    return a;
}
bool bk_apple_audio_space(void *raw) {
    return atomic_load_explicit(&((BKNativeAudio *)raw)->freeMask, memory_order_acquire) != 0;
}
bool bk_apple_audio_push(void *raw, const float *data, uint32_t frames) {
    BKNativeAudio *a = raw;
    if (!data || !frames || frames > BK_CHUNK) return false;
    unsigned mask = atomic_load_explicit(&a->freeMask, memory_order_acquire);
    if (!mask) return false;
    unsigned i = (unsigned)__builtin_ctz(mask);
    atomic_fetch_and_explicit(&a->freeMask, ~(1u << i), memory_order_acq_rel);
    AudioQueueBufferRef buffer = a->buffers[i];
    buffer->mAudioDataByteSize = frames * 2 * sizeof(float);
    memcpy(buffer->mAudioData, data, buffer->mAudioDataByteSize);
    if (AudioQueueEnqueueBuffer(a->queue, buffer, 0, NULL)) {
        atomic_fetch_or(&a->freeMask, 1u << i);
        return false;
    }
    return true;
}
bool bk_apple_audio_start(void *raw) {
    @autoreleasepool {
#if TARGET_OS_IPHONE
        NSError *error = nil;
        AVAudioSession *session = AVAudioSession.sharedInstance;
        if (![session.category isEqualToString:AVAudioSessionCategoryPlayback] &&
            ![session setCategory:AVAudioSessionCategoryPlayback error:&error]) return false;
        if (![session setActive:YES error:&error]) return false;
#endif
        if (AudioQueueStart(((BKNativeAudio *)raw)->queue, NULL) != noErr) return false;
        audio_keep_awake(raw, true);
        return true;
    }
}
bool bk_apple_audio_pause(void *raw) {
    if (AudioQueuePause(((BKNativeAudio *)raw)->queue) != noErr) return false;
    @autoreleasepool { audio_keep_awake(raw, false); }
    return true;
}
bool bk_apple_audio_gain(void *raw, float gain) {
    return AudioQueueSetParameter(((BKNativeAudio *)raw)->queue, kAudioQueueParam_Volume, gain) == noErr;
}
// Device-consumed frames, -1 when no sample time is available, -2 when the
// queue's timeline restarted (device, route or format change) after it had
// been rendering. The old sample times no longer map to submitted PCM, so the
// worker rebuilds the queue at the last consumed position.
int64_t bk_apple_audio_clock(void *raw) {
    BKNativeAudio *a = raw;
    AudioTimeStamp stamp = {0};
    Boolean discontinuity = false;
    if (AudioQueueGetCurrentTime(a->queue, a->timeline, &stamp, &discontinuity)) return -1;
    if (discontinuity) {
        bool lost = a->timelineValid;
        a->timelineValid = false;
        if (lost) return -2;
    }
    if (!(stamp.mFlags & kAudioTimeStampSampleTimeValid) || !isfinite(stamp.mSampleTime) ||
        stamp.mSampleTime < 0 || stamp.mSampleTime > 21610.0 * BK_RATE) return -1;
    if (stamp.mSampleTime > 0) a->timelineValid = true;
    return (int64_t)stamp.mSampleTime;
}

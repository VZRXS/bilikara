// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

#import "files.h"
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <dispatch/dispatch.h>
#include <errno.h>
#include <sys/stat.h>

UIDocumentPickerViewController *BKLVPicker(bool folder, NSString *extensions) {
    NSMutableArray<UTType *> *types = [NSMutableArray array];
    if (folder) {
        [types addObject:UTTypeFolder];
    } else {
        [types addObjectsFromArray:@[UTTypeMovie, UTTypeVideo]];
        for (NSString *ext in [extensions componentsSeparatedByString:@","]) {
            UTType *type = [UTType typeWithFilenameExtension:ext];
            if (type && ![types containsObject:type]) [types addObject:type];
        }
    }
    UIDocumentPickerViewController *picker =
        [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:types asCopy:NO];
    picker.allowsMultipleSelection = NO;
    picker.modalInPresentation = YES;
    return picker;
}

static int32_t Failure(NSError *error, int32_t fallback) {
    if ([error.domain isEqualToString:NSCocoaErrorDomain]) {
        switch (error.code) {
            case NSFileReadNoPermissionError: return BKLVPermissionLost;
            case NSFileReadNoSuchFileError:
            case NSFileNoSuchFileError: return BKLVMissing;
            case NSFileReadUnsupportedSchemeError: return BKLVUnseekable;
            case NSUserCancelledError: return BKLVCancelled;
        }
    }
    if ([error.domain isEqualToString:NSPOSIXErrorDomain]) {
        switch (error.code) {
            case EPERM: case EACCES: return BKLVPermissionLost;
            case ENOENT: case ENOTDIR: return BKLVMissing;
            case ESPIPE: return BKLVUnseekable;
            case ENODEV: case ENXIO: case ESTALE: case ETIMEDOUT: case EIO:
            case ENETDOWN: case ENETUNREACH: case EHOSTUNREACH: return BKLVOffline;
        }
    }
    if ([error.domain isEqualToString:NSURLErrorDomain]) return BKLVOffline;
    return fallback;
}

NSString *BKLVDocuments(void) {
    @autoreleasepool {
        return [NSFileManager.defaultManager URLsForDirectory:NSDocumentDirectory
                                                    inDomains:NSUserDomainMask].firstObject.path;
    }
}

// UIKit and Foundation can spell the sandbox prefix /var or /private/var.
// Do not resolve any link *inside* the selected tree.
static NSString *SandboxPath(NSString *path) {
    return [path hasPrefix:@"/private/var/"] ? [path substringFromIndex:8] : path;
}

static BOOL InContainer(NSString *path) {
    NSString *home = SandboxPath(NSHomeDirectory());
    return [path isEqualToString:home] || [path hasPrefix:[home stringByAppendingString:@"/"]];
}

NSString *BKLVBookmark(NSURL *scoped, int32_t *failure) {
    @autoreleasepool {
        @try {
            NSError *error = nil;
            // On iOS the picker supplies the scope. The explicit security-scope
            // creation/resolution flags are macOS options.
            NSData *data = [scoped bookmarkDataWithOptions:NSURLBookmarkCreationMinimalBookmark
                            includingResourceValuesForKeys:nil relativeToURL:nil error:&error];
            if (!data.length || data.length > 6144) {
                *failure = Failure(error, BKLVPermissionLost);
                return nil;
            }
            *failure = BKLVSuccess;
            return [data base64EncodedStringWithOptions:0];
        } @catch (__unused NSException *exception) {
            *failure = BKLVReadFailed;
            return nil;
        }
    }
}

NSString *BKLVToken(NSURL *picked, BKLVCancel cancelled, const void *context, int32_t *failure) {
    @autoreleasepool {
        @try {
            *failure = BKLVPermissionLost;
            if (!picked.isFileURL || !picked.path.isAbsolutePath) return nil;
            NSString *path = SandboxPath(picked.path);
            NSString *documents = SandboxPath(BKLVDocuments());
            if (!documents.length) return nil;
            if ([path isEqualToString:documents]) {
                *failure = BKLVSuccess;
                return @"documents:.";
            }
            if ([path hasPrefix:[documents stringByAppendingString:@"/"]]) {
                *failure = BKLVSuccess;
                return [@"documents:" stringByAppendingString:
                        [path substringFromIndex:documents.length + 1]];
            }
            if (cancelled(context)) {
                *failure = BKLVCancelled;
                return nil;
            }
            if (InContainer(path) || ![picked startAccessingSecurityScopedResource]) return nil;
            @try {
                if (cancelled(context)) {
                    *failure = BKLVCancelled;
                    return nil;
                }
                return BKLVBookmark(picked, failure);
            } @finally {
                [picked stopAccessingSecurityScopedResource];
            }
        } @catch (__unused NSException *exception) {
            *failure = BKLVReadFailed;
            return nil;
        }
    }
}

NSURL *BKLVResolve(NSString *token, bool *stale, BKLVCancel cancelled,
                   const void *context, int32_t *failure) {
    @autoreleasepool {
        @try {
            *failure = BKLVPermissionLost;
            *stale = false;
            NSData *data = [[NSData alloc] initWithBase64EncodedString:token options:0];
            if (!data.length) return nil;
            BOOL replace = NO;
            NSError *error = nil;
            NSURL *url = [NSURL URLByResolvingBookmarkData:data
                options:NSURLBookmarkResolutionWithoutUI | NSURLBookmarkResolutionWithoutMounting
                relativeToURL:nil bookmarkDataIsStale:&replace error:&error];
            if (!url.isFileURL || !url.path.isAbsolutePath) {
                *failure = Failure(error, BKLVPermissionLost);
                if (*failure == BKLVMissing) *failure = BKLVOffline;
                return nil;
            }
            if (cancelled(context)) {
                *failure = BKLVCancelled;
                return nil;
            }
            if (InContainer(SandboxPath(url.path)) || ![url startAccessingSecurityScopedResource]) return nil;
            *failure = BKLVSuccess;
            *stale = replace;
            return url;
        } @catch (__unused NSException *exception) {
            *failure = BKLVReadFailed;
            return nil;
        }
    }
}

void BKLVStop(NSURL *scoped) {
    @autoreleasepool {
        [scoped stopAccessingSecurityScopedResource];
    }
}

NSString *BKLVResource(NSString *path, bool *placeholder, int32_t *failure) {
    @autoreleasepool {
        @try {
            *failure = BKLVSuccess;
            *placeholder = false;
            NSURL *url = [NSURL fileURLWithPath:path];
            NSString *volume = nil;
            [url getResourceValue:&volume forKey:NSURLVolumeUUIDStringKey error:nil];
#ifdef SF_DATALESS
            struct stat info;
            if (lstat(path.fileSystemRepresentation, &info) == 0 && (info.st_flags & SF_DATALESS)) {
                *placeholder = true;
                return volume;
            }
#endif
            if ([NSFileManager.defaultManager isUbiquitousItemAtURL:url]) {
                NSString *status = nil;
                NSError *error = nil;
                if (![url getResourceValue:&status forKey:NSURLUbiquitousItemDownloadingStatusKey
                                     error:&error]) {
                    *failure = Failure(error, BKLVOffline);
                    return nil;
                }
                *placeholder = !status || [status isEqualToString:NSURLUbiquitousItemDownloadingStatusNotDownloaded];
            }
            return volume;
        } @catch (__unused NSException *exception) {
            *failure = BKLVReadFailed;
            return nil;
        }
    }
}

bool BKLVExclude(NSString *path) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:path];
        return [url setResourceValue:@YES forKey:NSURLIsExcludedFromBackupKey error:nil];
    }
}

// Preflight is already on a bounded, disposable worker. A synchronous
// metadata accessor here needs no second thread waiting for its release.
int32_t BKLVInspect(NSString *path, BKLVVisit visit, void *context) {
    @autoreleasepool {
        @try {
            NSURL *url = [NSURL fileURLWithPath:path];
            NSFileCoordinator *coordinator = [[NSFileCoordinator alloc] initWithFilePresenter:nil];
            NSError *error = nil;
            __block bool visited = false;
            [coordinator coordinateReadingItemAtURL:url
                options:NSFileCoordinatorReadingImmediatelyAvailableMetadataOnly error:&error
                byAccessor:^(NSURL *actual) {
                    if (visited || !actual.isFileURL ||
                        ![SandboxPath(actual.path) isEqualToString:SandboxPath(url.path)]) return;
                    visited = true;
                    visit(context);
                }];
            return visited && !error ? BKLVSuccess : Failure(error, BKLVReadFailed);
        } @catch (__unused NSException *exception) {
            return BKLVReadFailed;
        }
    }
}

void *BKLVCoordinate(NSString *path, bool content, BKLVCancel cancelled,
                     const void *context, int32_t *failure) {
    @autoreleasepool {
        *failure = BKLVCancelled;
        if (cancelled(context)) return NULL;
        NSURL *url = [NSURL fileURLWithPath:path];
        NSFileCoordinator *coordinator = [[NSFileCoordinator alloc] initWithFilePresenter:nil];
        NSFileCoordinatorReadingOptions options = content
            ? NSFileCoordinatorReadingWithoutChanges
            : NSFileCoordinatorReadingImmediatelyAvailableMetadataOnly;
        dispatch_semaphore_t ready = dispatch_semaphore_create(0);
        dispatch_semaphore_t finish = dispatch_semaphore_create(0);
        dispatch_semaphore_t exited = dispatch_semaphore_create(0);
        // One token that is never given back: whoever takes it decides whether
        // this request starts or is given up. Signalled after its creation,
        // because libdispatch traps when a semaphore ends below its first value.
        dispatch_semaphore_t claim = dispatch_semaphore_create(0);
        dispatch_semaphore_signal(claim);
        __block int32_t result = BKLVReadFailed;
        // Each accessor covers its whole read. Independent providers must
        // make progress concurrently. Rust reuses this accessor when the
        // same reader checks the same binding before closing its descriptor.
        // The caller waits for this work, so it must not run below the caller.
        qos_class_t priority = qos_class_self();
        if (priority == QOS_CLASS_UNSPECIFIED) priority = QOS_CLASS_DEFAULT;
        dispatch_async(dispatch_get_global_queue(priority, 0), ^{
            @autoreleasepool {
                // Given up before the start: the caller has left, ask nothing.
                if (dispatch_semaphore_wait(claim, DISPATCH_TIME_NOW)) return;
                NSError *error = nil;
                @try {
                    [coordinator coordinateReadingItemAtURL:url options:options error:&error
                        byAccessor:^(NSURL *actual) {
                            if (!actual.isFileURL ||
                                ![SandboxPath(actual.path) isEqualToString:SandboxPath(url.path)]) return;
                            result = BKLVSuccess;
                            dispatch_semaphore_signal(ready);
                            dispatch_semaphore_wait(finish, DISPATCH_TIME_FOREVER);
                        }];
                } @catch (__unused NSException *exception) {
                    // Never expose a provider exception, even in a diagnostic.
                } @finally {
                    if (result != BKLVSuccess) {
                        result = Failure(error, BKLVReadFailed);
                        dispatch_semaphore_signal(ready);
                    }
                    dispatch_semaphore_signal(exited);
                }
            }
        });
        // Only this synchronous call uses the borrowed Rust cancellation
        // context. A stuck provider can delay its reader, never the main queue.
        bool abandoned = false;
        while (dispatch_semaphore_wait(ready, dispatch_time(DISPATCH_TIME_NOW, 20 * NSEC_PER_MSEC))) {
            if (!abandoned && cancelled(context)) {
                // Nothing has started, so nothing holds the file: do not wait.
                if (!dispatch_semaphore_wait(claim, DISPATCH_TIME_NOW)) return NULL;
                // Once started, its accessor may hold the file until it exits.
                abandoned = true;
                [coordinator cancel];
            }
        }
        dispatch_block_t end = ^{
            dispatch_semaphore_signal(finish);
            dispatch_semaphore_wait(exited, DISPATCH_TIME_FOREVER);
        };
        if (abandoned || cancelled(context) || result != BKLVSuccess) {
            *failure = abandoned || cancelled(context) ? BKLVCancelled : result;
            end();
            return NULL;
        }
        *failure = BKLVSuccess;
        return (__bridge_retained void *)[end copy];
    }
}

void BKLVEnd(void *handle) {
    @autoreleasepool {
        dispatch_block_t end = (__bridge_transfer dispatch_block_t)handle;
        end();
    }
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

#import <Foundation/Foundation.h>
#import <UIKit/UIKit.h>
#include <stdbool.h>

// The narrow Foundation boundary used by native.rs and the simulator tests.
// Every returned Objective-C object is +1. No NSError crosses the boundary.
enum {
    BKLVSuccess = 0,
    BKLVCancelled = 1,
    BKLVOffline = 2,
    BKLVPermissionLost = 3,
    BKLVUnseekable = 4,
    BKLVNotDownloaded = 5,
    BKLVMissing = 6,
    BKLVReadFailed = 7
};

// Cancellation may only be queried within the synchronous call.
typedef bool (*BKLVCancel)(const void *context);
UIDocumentPickerViewController *BKLVPicker(bool folder,
                                          NSString *extensions) NS_RETURNS_RETAINED;
NSString *BKLVDocuments(void) NS_RETURNS_RETAINED;
NSString *BKLVToken(NSURL *picked, BKLVCancel cancelled, const void *context,
                    int32_t *failure) NS_RETURNS_RETAINED;
NSURL *BKLVResolve(NSString *token, bool *stale, BKLVCancel cancelled,
                   const void *context, int32_t *failure) NS_RETURNS_RETAINED;
NSString *BKLVBookmark(NSURL *scoped, int32_t *failure) NS_RETURNS_RETAINED;
void BKLVStop(NSURL *scoped);
NSString *BKLVResource(NSString *path, bool *placeholder, int32_t *failure) NS_RETURNS_RETAINED;
bool BKLVExclude(NSString *path);

// Preflight only. Run at most once within the synchronous accessor.
typedef void (*BKLVVisit)(void *context);
int32_t BKLVInspect(NSString *path, BKLVVisit visit, void *context);

// Only the calling thread borrows context. A successful acquisition returns
// one retained handle, consumed by BKLVEnd after the last read.
void *BKLVCoordinate(NSString *path, bool content, BKLVCancel cancelled,
                     const void *context, int32_t *failure);
void BKLVEnd(void *handle);

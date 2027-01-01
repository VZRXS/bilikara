#import <XCTest/XCTest.h>
#import "../../src-tauri/src/ios_local_video/files.h"
#import <objc/runtime.h>
#include <stdatomic.h>

// Only to find a call that never returns, not a demand on speed: on a simulator
// that had just booted eleven seconds went by before a cancelled request even began.
static const NSTimeInterval StuckAfter = 60;

typedef void (^Accessor)(NSURL *);
typedef void (*CoordinateRead)(id, SEL, NSURL *, NSFileCoordinatorReadingOptions,
                               NSError *__autoreleasing *, Accessor);
static atomic_uint requests;

static bool Cancelled(const void *context) {
    return *(const bool *)context;
}

static void CountVisit(void *context) {
    ++*(unsigned *)context;
}

// Simulate a departure between requesting coordination and receiving it.
static bool CancelAfterStart(const void *context) {
    unsigned *polls = *(unsigned *const *)context;
    return ++*polls > 1;
}

// Implement just the messages the adapter sends to an external picker URL.
// No real security-scoped URL or file provider is available to this test.
@interface TestPickerItem : NSObject
@property(nonatomic) unsigned starts;
@property(nonatomic) unsigned stops;
@property(nonatomic) unsigned attempts;
@end

@implementation TestPickerItem
- (BOOL)isFileURL { return YES; }
- (NSString *)path { return @"/external/test.mp4"; }
- (BOOL)startAccessingSecurityScopedResource { self.starts++; return YES; }
- (void)stopAccessingSecurityScopedResource { self.stops++; }
- (NSData *)bookmarkDataWithOptions:(NSURLBookmarkCreationOptions)options
      includingResourceValuesForKeys:(NSArray *)keys relativeToURL:(NSURL *)base
                               error:(NSError **)error {
    self.attempts++;
    @throw [NSException exceptionWithName:@"TestBookmarkFailure" reason:@"fixture" userInfo:nil];
}
@end

@interface FilesTests : XCTestCase
@property(nonatomic, copy) NSString *directory;
// Written by the worker, read by the test when the worker does not return.
@property(atomic, copy) NSString *step;
@property(atomic) NSTimeInterval stepStarted;
@end

@implementation FilesTests

// Log each step, so that a slow run and a stuck one can be told apart.
- (void)enter:(NSString *)step {
    NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
    if (self.step) NSLog(@"step ended after %.2f s: %@", now - self.stepStarted, self.step);
    self.step = step;
    self.stepStarted = now;
    if (step) NSLog(@"step started: %@", step);
}

- (void)finish:(XCTestExpectation *)done {
    XCTWaiterResult result = [XCTWaiter waitForExpectations:@[done] timeout:StuckAfter];
    XCTAssertEqual(result, XCTWaiterResultCompleted, @"%@ did not end, still in: %@",
                   done.expectationDescription, self.step);
}

- (void)setUp {
    [super setUp];
    NSString *root = BKLVDocuments();
    XCTAssertTrue(root.isAbsolutePath);
    NSString *path = [root stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
    BOOL created = [NSFileManager.defaultManager createDirectoryAtPath:path
                                          withIntermediateDirectories:YES attributes:nil error:nil];
    XCTAssertTrue(created);
    if (created) self.directory = path;
}

- (void)tearDown {
    if (self.directory) {
        XCTAssertTrue([NSFileManager.defaultManager removeItemAtPath:self.directory error:nil]);
    }
    [super tearDown];
}

- (void)testPickerOnlyAllowsOneFileOrFolder {
    XCTAssertTrue(NSThread.isMainThread);
    NSString *extensions = @"mp4,webm,mkv,flv";
    UIDocumentPickerViewController *folder = BKLVPicker(true, extensions);
    UIDocumentPickerViewController *files = BKLVPicker(false, extensions);
    XCTAssertNotNil(folder);
    XCTAssertNotNil(files);
    XCTAssertFalse(folder.allowsMultipleSelection);
    XCTAssertFalse(files.allowsMultipleSelection);
    XCTAssertTrue(folder.isModalInPresentation);
    XCTAssertTrue(files.isModalInPresentation);
}

- (void)testOwnDocumentsAreRelativeAndPrivateFilesCannotBecomeGrants {
    int32_t result = 0;
    bool cancel = false;
    NSString *file = [self.directory stringByAppendingPathComponent:@"音 🎤.mp4"];
    XCTAssertTrue([@"fixture" writeToFile:file atomically:NO encoding:NSUTF8StringEncoding error:nil]);
    NSString *relative = [self.directory.lastPathComponent stringByAppendingPathComponent:file.lastPathComponent];
    NSString *token = BKLVToken([NSURL fileURLWithPath:file], Cancelled, &cancel, &result);
    XCTAssertEqualObjects(token, [@"documents:" stringByAppendingString:relative]);
    XCTAssertEqual(result, BKLVSuccess);
    XCTAssertEqualObjects(BKLVToken([NSURL fileURLWithPath:BKLVDocuments()], Cancelled, &cancel, &result), @"documents:.");
    NSURL *library = [NSFileManager.defaultManager URLsForDirectory:NSLibraryDirectory
                                                          inDomains:NSUserDomainMask].firstObject;
    XCTAssertNil(BKLVToken(library, Cancelled, &cancel, &result));
    XCTAssertEqual(result, BKLVPermissionLost);
    XCTAssertNil(BKLVToken([NSURL URLWithString:@"https://example.invalid/"], Cancelled, &cancel, &result));
    XCTAssertEqual(result, BKLVPermissionLost);
    bool stale = true;
    XCTAssertNil(BKLVResolve(@"%%%", &stale, Cancelled, &cancel, &result));
    XCTAssertFalse(stale);
    XCTAssertEqual(result, BKLVPermissionLost);
    NSString *bookmark = BKLVBookmark(library, &result);
    XCTAssertNotNil(bookmark);
    XCTAssertEqual(result, BKLVSuccess);
    // An otherwise valid bookmark cannot turn private app storage into a grant.
    XCTAssertNil(BKLVResolve(bookmark, &stale, Cancelled, &cancel, &result));
    XCTAssertEqual(result, BKLVPermissionLost);
}

- (void)testALateScopeAndABookmarkExceptionEachReleaseTheirOwnAccessOnce {
    TestPickerItem *item = [TestPickerItem new];
    id picked = item;
    int32_t result = BKLVSuccess;
    unsigned polls = 0, *counter = &polls;
    XCTAssertNil(BKLVToken(picked, CancelAfterStart, &counter, &result));
    XCTAssertEqual(result, BKLVCancelled);
    XCTAssertEqual(item.starts, 1u);
    XCTAssertEqual(item.stops, 1u);
    XCTAssertEqual(item.attempts, 0u);
    bool cancel = false;
    XCTAssertNil(BKLVToken(picked, Cancelled, &cancel, &result));
    XCTAssertEqual(result, BKLVReadFailed);
    XCTAssertEqual(item.starts, 2u);
    XCTAssertEqual(item.stops, 2u);
    XCTAssertEqual(item.attempts, 1u);
}

- (void)testIndependentReadsCanOverlapAndCancellationDoesNotOpenAReader {
    NSString *file = [self.directory stringByAppendingPathComponent:@"sample.mp4"];
    NSString *other = [self.directory stringByAppendingPathComponent:@"next.mp4"];
    NSData *before = [@"fixture" dataUsingEncoding:NSUTF8StringEncoding];
    NSData *next = [@"another item" dataUsingEncoding:NSUTF8StringEncoding];
    XCTAssertTrue([before writeToFile:file atomically:NO]);
    XCTAssertTrue([next writeToFile:other atomically:NO]);
    XCTestExpectation *done = [[XCTestExpectation alloc] initWithDescription:@"coordinated read"];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        int32_t result = 0;
        unsigned visits = 0;
        [self enter:@"first metadata request"];
        XCTAssertEqual(BKLVInspect(file, CountVisit, &visits), BKLVSuccess);
        XCTAssertEqual(visits, 1u);
        bool placeholder = true;
        [self enter:@"resource values"];
        BKLVResource(file, &placeholder, &result);
        XCTAssertEqual(result, BKLVSuccess);
        XCTAssertFalse(placeholder);
        bool cancel = true;
        [self enter:@"cancelled before the request"];
        XCTAssertEqual(BKLVCoordinate(file, true, Cancelled, &cancel, &result), NULL);
        XCTAssertEqual(result, BKLVCancelled);
        unsigned polls = 0, *counter = &polls;
        [self enter:@"cancelled during the request"];
        XCTAssertEqual(BKLVCoordinate(file, true, CancelAfterStart, &counter, &result), NULL);
        XCTAssertGreaterThan(polls, 1U);
        XCTAssertEqual(result, BKLVCancelled);
        cancel = false;
        [self enter:@"first read"];
        void *opened = BKLVCoordinate(file, true, Cancelled, &cancel, &result);
        XCTAssertNotEqual(opened, NULL);
        XCTAssertEqual(result, BKLVSuccess);
        if (opened) {
            NSFileHandle *reader = [NSFileHandle fileHandleForReadingAtPath:file];
            XCTAssertEqualObjects([reader readDataToEndOfFile], before);
            // Another request can inspect and read a different file while
            // the first accessor is still active.
            [self enter:@"metadata of another file during the first read"];
            void *check = BKLVCoordinate(other, false, Cancelled, &cancel, &result);
            XCTAssertNotEqual(check, NULL);
            if (check) BKLVEnd(check);
            [self enter:@"read of another file during the first read"];
            void *second = BKLVCoordinate(other, true, Cancelled, &cancel, &result);
            XCTAssertNotEqual(second, NULL);
            if (second) {
                XCTAssertEqualObjects([NSData dataWithContentsOfFile:other], next);
                BKLVEnd(second);
            }
            [self enter:@"end of the first read"];
            // Reopen the first path under its existing coordination.
            XCTAssertEqualObjects([NSData dataWithContentsOfFile:file], before);
            [reader closeFile];
            BKLVEnd(opened);
        }
        XCTAssertEqualObjects([NSData dataWithContentsOfFile:file], before);
        XCTAssertEqualObjects([NSData dataWithContentsOfFile:other], next);
        [self enter:nil];
        [done fulfill];
    });
    [self finish:done];
}

- (void)testAReadCancelledBeforeItStartsReturnsAtOnceAndAsksForNothing {
    NSString *file = [self.directory stringByAppendingPathComponent:@"queued.mp4"];
    XCTAssertTrue([@"fixture" writeToFile:file atomically:NO encoding:NSUTF8StringEncoding error:nil]);
    // Count what reaches Foundation for this file, and pass everything on.
    NSString *ours = file.lastPathComponent;
    SEL name = @selector(coordinateReadingItemAtURL:options:error:byAccessor:);
    Method method = class_getInstanceMethod(NSFileCoordinator.class, name);
    CoordinateRead original = (CoordinateRead)method_getImplementation(method);
    atomic_store(&requests, 0);
    IMP counting = imp_implementationWithBlock(^(id coordinator, NSURL *url,
            NSFileCoordinatorReadingOptions options, NSError *__autoreleasing *error, Accessor accessor) {
        if ([url.lastPathComponent isEqualToString:ours]) atomic_fetch_add(&requests, 1);
        original(coordinator, name, url, options, error, accessor);
    });
    method_setImplementation(method, counting);
    // A global queue starts its blocks in order and has far fewer threads than
    // this (a process has 512 in all). While they wait, the next cannot start.
    dispatch_queue_t queue = dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0);
    dispatch_semaphore_t release = dispatch_semaphore_create(0);
    dispatch_group_t waiting = dispatch_group_create();
    const unsigned count = 600;
    for (unsigned i = 0; i < count; i++) {
        dispatch_group_async(waiting, queue, ^{ dispatch_semaphore_wait(release, DISPATCH_TIME_FOREVER); });
    }
    XCTestExpectation *left = [[XCTestExpectation alloc] initWithDescription:@"cancelled request"];
    XCTestExpectation *read = [[XCTestExpectation alloc] initWithDescription:@"later read"];
    dispatch_semaphore_t released = dispatch_semaphore_create(0);
    // A thread of its own: the queue has none left for this caller.
    NSThread *caller = [[NSThread alloc] initWithBlock:^{
        int32_t result = BKLVSuccess;
        unsigned polls = 0, *counter = &polls;
        [self enter:@"cancelled before the start"];
        XCTAssertEqual(BKLVCoordinate(file, true, CancelAfterStart, &counter, &result), NULL);
        XCTAssertEqual(result, BKLVCancelled);
        XCTAssertEqual(polls, 2u);
        XCTAssertEqual(atomic_load(&requests), 0u);
        [self enter:@"the queue runs again"];
        [left fulfill];
        dispatch_semaphore_wait(released, DISPATCH_TIME_FOREVER);
        // The abandoned block started before this request. Only this one counts.
        bool cancel = false;
        [self enter:@"later read"];
        void *opened = BKLVCoordinate(file, true, Cancelled, &cancel, &result);
        XCTAssertNotEqual(opened, NULL);
        XCTAssertEqual(result, BKLVSuccess);
        if (opened) BKLVEnd(opened);
        [self enter:nil];
        [read fulfill];
    }];
    caller.qualityOfService = NSQualityOfServiceUserInitiated;
    [caller start];
    [self finish:left];
    for (unsigned i = 0; i < count; i++) dispatch_semaphore_signal(release);
    dispatch_time_t limit = dispatch_time(DISPATCH_TIME_NOW, (int64_t)(StuckAfter * NSEC_PER_SEC));
    XCTAssertEqual(dispatch_group_wait(waiting, limit), 0);
    dispatch_semaphore_signal(released);
    [self finish:read];
    XCTAssertEqual(atomic_load(&requests), 1u);
    method_setImplementation(method, (IMP)original);
    imp_removeBlock(counting);
}

- (void)testExclusionSurvivesAnInPlaceWriteAndRename {
    NSFileManager *manager = NSFileManager.defaultManager;
    NSString *stage = [self.directory stringByAppendingPathComponent:@"empty.tmp"];
    NSString *published = [self.directory stringByAppendingPathComponent:@"private.json"];
    XCTAssertTrue([manager createFileAtPath:stage contents:nil attributes:nil]);
    XCTAssertTrue(BKLVExclude(self.directory));
    XCTAssertTrue(BKLVExclude(stage));
    NSFileHandle *writer = [NSFileHandle fileHandleForWritingAtPath:stage];
    XCTAssertNotNil(writer);
    [writer writeData:[@"{}" dataUsingEncoding:NSUTF8StringEncoding]];
    [writer closeFile];
    XCTAssertTrue([manager moveItemAtPath:stage toPath:published error:nil]);
    for (NSString *path in @[self.directory, published]) {
        NSNumber *excluded = nil;
        XCTAssertTrue([[NSURL fileURLWithPath:path] getResourceValue:&excluded
            forKey:NSURLIsExcludedFromBackupKey error:nil]);
        XCTAssertTrue(excluded.boolValue);
    }
}
@end

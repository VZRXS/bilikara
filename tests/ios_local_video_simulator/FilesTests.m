#import <XCTest/XCTest.h>
#import "../../src-tauri/src/ios_local_video/files.h"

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
@end

@implementation FilesTests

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
    XCTestExpectation *done = [self expectationWithDescription:@"coordinated read ended"];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        int32_t result = 0;
        unsigned visits = 0;
        XCTAssertEqual(BKLVInspect(file, CountVisit, &visits), BKLVSuccess);
        XCTAssertEqual(visits, 1u);
        bool placeholder = true;
        BKLVResource(file, &placeholder, &result);
        XCTAssertEqual(result, BKLVSuccess);
        XCTAssertFalse(placeholder);
        bool cancel = true;
        XCTAssertEqual(BKLVCoordinate(file, true, Cancelled, &cancel, &result), NULL);
        XCTAssertEqual(result, BKLVCancelled);
        unsigned polls = 0, *counter = &polls;
        XCTAssertEqual(BKLVCoordinate(file, true, CancelAfterStart, &counter, &result), NULL);
        XCTAssertGreaterThan(polls, 1U);
        XCTAssertEqual(result, BKLVCancelled);
        cancel = false;
        void *opened = BKLVCoordinate(file, true, Cancelled, &cancel, &result);
        XCTAssertNotEqual(opened, NULL);
        XCTAssertEqual(result, BKLVSuccess);
        if (opened) {
            NSFileHandle *reader = [NSFileHandle fileHandleForReadingAtPath:file];
            XCTAssertEqualObjects([reader readDataToEndOfFile], before);
            // Another request can inspect and read a different file while
            // the first accessor is still active.
            void *check = BKLVCoordinate(other, false, Cancelled, &cancel, &result);
            XCTAssertNotEqual(check, NULL);
            if (check) BKLVEnd(check);
            void *second = BKLVCoordinate(other, true, Cancelled, &cancel, &result);
            XCTAssertNotEqual(second, NULL);
            if (second) {
                XCTAssertEqualObjects([NSData dataWithContentsOfFile:other], next);
                BKLVEnd(second);
            }
            // Reopen the first path under its existing coordination.
            XCTAssertEqualObjects([NSData dataWithContentsOfFile:file], before);
            [reader closeFile];
            BKLVEnd(opened);
        }
        XCTAssertEqualObjects([NSData dataWithContentsOfFile:file], before);
        XCTAssertEqualObjects([NSData dataWithContentsOfFile:other], next);
        [done fulfill];
    });
    [self waitForExpectationsWithTimeout:15 handler:nil];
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

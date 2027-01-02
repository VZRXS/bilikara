#import <XCTest/XCTest.h>
#import <UIKit/UIKit.h>
#import <WebKit/WebKit.h>

// Exercise the real page in WK. Loop the system messages back to a synthetic
// provider in Settings.js. This fixture has no Rust Host or user documents.
@interface SettingsTests : XCTestCase <WKScriptMessageHandler>
@property(nonatomic, strong) XCTestExpectation *done;
@property(nonatomic) NSUInteger documents;
@end

@implementation SettingsTests
- (void)testRetirementCancellationAndSingleOffer {
    XCTAssertTrue(NSThread.isMainThread);
    NSBundle *bundle = [NSBundle bundleForClass:self.class];
    NSURL *page = [bundle URLForResource:@"Settings" withExtension:@"html"];
    XCTAssertNotNil(page);
    NSString *html = [NSString stringWithContentsOfURL:page encoding:NSUTF8StringEncoding error:nil];
    XCTAssertNotNil(html);
    WKWebViewConfiguration *config = [WKWebViewConfiguration new];
    WKUserContentController *controller = config.userContentController;
    [controller addScriptMessageHandler:self name:@"bilikaraLocalVideo"];
    [controller addScriptMessageHandler:self name:@"filesTest"];
    UIWindow *window = nil;
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if ([scene isKindOfClass:UIWindowScene.class] &&
            [scene.session.role isEqualToString:UIWindowSceneSessionRoleApplication]) {
            window = ((UIWindowScene *)scene).keyWindow;
            if (window) break;
        }
    }
    XCTAssertNotNil(window);
    if (!window) return;
    WKWebView *view = [[WKWebView alloc] initWithFrame:window.bounds configuration:config];
    [window.rootViewController.view addSubview:view];
    self.done = [self expectationWithDescription:@"Restored page received only the new offer"];
    [view loadHTMLString:html baseURL:[NSURL URLWithString:@"http://127.0.0.1:4321/"]];
    [self waitForExpectationsWithTimeout:30 handler:nil];
    XCTAssertEqual(self.documents, 2U);
    [controller removeScriptMessageHandlerForName:@"bilikaraLocalVideo"];
    [controller removeScriptMessageHandlerForName:@"filesTest"];
    [view removeFromSuperview];
}

- (void)userContentController:(WKUserContentController *)controller
      didReceiveScriptMessage:(WKScriptMessage *)message {
    XCTAssertTrue(message.frameInfo.isMainFrame);
    if ([message.name isEqualToString:@"filesTest"]) {
        XCTAssertEqualObjects(message.body, @"ok");
        [self.done fulfill];
        return;
    }
    XCTAssertTrue([message.body isKindOfClass:NSString.class]);
    NSData *data = [message.body dataUsingEncoding:NSUTF8StringEncoding];
    NSDictionary *request = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    if ([request[@"op"] isEqual:@"document"]) {
        self.documents++;
        return;
    }
    NSData *json = [NSJSONSerialization dataWithJSONObject:request options:0 error:nil];
    NSString *text = [[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding];
    NSString *script = [NSString stringWithFormat:@"window.filesFixture(%@)", text];
    [message.webView evaluateJavaScript:script completionHandler:^(id value, NSError *error) {
        XCTAssertNil(error);
    }];
}
@end

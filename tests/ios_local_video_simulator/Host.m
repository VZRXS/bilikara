// Give the picker a running UIApplication and the tests their own sandbox.
#import <UIKit/UIKit.h>

@interface FilesHost : UIResponder <UIApplicationDelegate>
@end

@implementation FilesHost
@end

@interface FilesScene : UIResponder <UIWindowSceneDelegate>
@property(nonatomic, strong) UIWindow *window;
@end

@implementation FilesScene
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session
      options:(UISceneConnectionOptions *)options {
    self.window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
    self.window.rootViewController = [UIViewController new];
    [self.window makeKeyAndVisible];
}
@end

int main(int argc, char **argv) {
    @autoreleasepool {
        return UIApplicationMain(argc, argv, nil, NSStringFromClass(FilesHost.class));
    }
}

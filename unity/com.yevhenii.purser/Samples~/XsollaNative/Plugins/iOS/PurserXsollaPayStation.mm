// Shows Xsolla Pay Station for a payment token the billing server created, with Xsolla's iOS SDK (XsollaMobileSDK,
// added to the Xcode project as a Swift package by Editor/PurserXsollaXcode.cs), and reports how it ended.
//
// Adapted from XsollaStoreClientNativeIOS.mm of the Xsolla SDK for Unity
// (https://github.com/xsolla/xsolla-sdk-unity, Apache License 2.0, see NOTICE): only the settings and the token-based
// payment are kept; login, catalog, restore and Web Shop are left out, as the billing server owns the order.
#import <Foundation/Foundation.h>
#import "PurserXsollaStoreKit.h"

// Declared by the Swift transaction class of XsollaMobileSDK, as in the Xsolla SDK for Unity.
@interface SKXPaymentTransaction (PurserInternal)
@property (nonatomic) BOOL isDummyTransaction;
@property (nonatomic, copy, nullable) NSString *paystationToken;
@end

typedef void (*PurserXsollaClosedCallback)(const char *token, const char *result, const char *message);

// Set by Unity's app controller while the engine runs (cleared before the runtime shuts down).
extern bool _unityEngineInitialized;

@interface PurserXsollaObserver : NSObject <SKPaymentTransactionObserver>
@property (nonatomic) PurserXsollaClosedCallback callback;
@end

@implementation PurserXsollaObserver

- (void)answer:(NSString *)token result:(NSString *)result message:(NSString *)message {
    if (self.callback == NULL || !_unityEngineInitialized) {
        return;
    }
    self.callback([token UTF8String], [result UTF8String], [(message ?: @"") UTF8String]);
}

- (void)paymentQueue:(SKPaymentQueue *)queue updatedTransactions:(NSArray<SKPaymentTransaction *> *)transactions {
    for (SKPaymentTransaction *t in transactions) {
        if (!t.isDummyTransaction || t.paystationToken == nil) {
            continue;
        }
        switch (t.transactionState) {
            case SKPaymentTransactionStatePurchased:
                // The server grants it once Xsolla's webhook arrives; nothing to keep on the device.
                [[SKPaymentQueue defaultQueue] finishTransaction:t];
                [self answer:t.paystationToken result:@"paid" message:nil];
                break;
            case SKPaymentTransactionStateFailed: {
                BOOL cancelled = t.error != nil && t.error.code == SKErrorPaymentCancelled;
                [[SKPaymentQueue defaultQueue] finishTransaction:t];
                [self answer:t.paystationToken
                      result:(cancelled ? @"cancelled" : @"failed")
                     message:(t.error ? [t.error localizedDescription] : nil)];
                break;
            }
            default:
                break;
        }
    }
}

@end

static PurserXsollaObserver *s_observer = nil;
static BOOL s_sandbox = NO;
static BOOL s_started = NO;
static NSInteger s_projectId = 0;
static NSString *s_loginId = nil;
static NSString *s_webView = nil;
static NSString *s_returnUrl = nil;

static void PurserXsollaStart(BOOL sandbox, NSString *returnUrl) {
    SKPaymentSettings *settings = [[SKPaymentSettings alloc] initWithProjectId:s_projectId
                                                                loginProjectId:s_loginId
                                                                      platform:SKPaymentPlatformStandalone
                                                           paystationUIThemeId:SKPaystationThemeAuto
                                                              paystationUISize:SKPaystationSizeMedium
                                                                oAuth2ClientId:0];
    settings.useSandbox = sandbox;
    settings.useLocalPurchaseRestoration = NO;
    settings.enablePayments = YES;
    if (returnUrl.length > 0) {
        settings.paymentsRedirectUrl = returnUrl;
    }
    if ([s_webView isEqualToString:@"external"]) {
        settings.openExternalBrowser = YES;
    }

    SKPaymentQueue *queue = [SKPaymentQueue defaultQueue];
    [queue startWithSettings:settings];
    // The queue keeps every observer added, also the same one twice.
    [queue removeTransactionObserver:s_observer];
    [queue addTransactionObserver:s_observer];
    s_sandbox = sandbox;
    s_returnUrl = returnUrl;
    s_started = YES;
}

extern "C" {

void PurserXsollaInit(int projectId, const char *loginId, const char *webView, PurserXsollaClosedCallback callback) {
    if (s_observer == nil) {
        s_observer = [[PurserXsollaObserver alloc] init];
    }
    s_observer.callback = callback;
    s_projectId = projectId;
    s_loginId = [NSString stringWithUTF8String:(loginId ?: "")];
    s_webView = [NSString stringWithUTF8String:(webView ?: "auto")];
    s_started = NO;
}

void PurserXsollaOpen(const char *token, bool sandbox, const char *returnUrl) {
    NSString *paystationToken = [NSString stringWithUTF8String:(token ?: "")];
    NSString *redirect = [NSString stringWithUTF8String:(returnUrl ?: "")];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (s_observer == nil) {
            return;
        }
        if (!s_started || s_sandbox != sandbox || ![s_returnUrl isEqualToString:redirect]) {
            PurserXsollaStart(sandbox, redirect);
        }
        XMTokenPayment *payment = [[XMTokenPayment alloc] initWithPaystationToken:paystationToken];
        [[SKPaymentQueue defaultQueue] purchaseWithTokenPayment:payment];
    });
}

}

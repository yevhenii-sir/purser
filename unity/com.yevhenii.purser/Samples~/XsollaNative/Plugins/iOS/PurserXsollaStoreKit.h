// The StoreKit-like names of XsollaMobileSDK, as the Xsolla SDK for Unity maps them (StoreKitWrapper.h of
// https://github.com/xsolla/xsolla-sdk-unity, Apache License 2.0, see NOTICE).
#ifndef PurserXsollaStoreKit_h
#define PurserXsollaStoreKit_h

#import <XsollaMobileSDK/XsollaMobileSDK-Swift.h>

typedef SKXPaymentQueue SKPaymentQueue;
typedef SKXPaymentTransaction SKPaymentTransaction;

#define SKPaymentTransactionObserver SKXPaymentTransactionObserver

#endif /* PurserXsollaStoreKit_h */

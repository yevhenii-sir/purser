# Xsolla native Pay Station

Shows Xsolla Pay Station for `XsollaStoreAdapter` with Xsolla's own SDKs instead of the browser, and tells the
adapter when the player paid or closed it (without it the order is polled until `XsollaOptions.PaymentTimeout`).

| Platform | How Pay Station is shown | Needs |
|---|---|---|
| Android | Xsolla's Android SDK `com.xsolla.android:mobile` 3.1.9: a WebView, Custom Tabs or a Trusted Web Activity (`XsollaNativeSettings.WebView`) | the External Dependency Manager for Unity (EDM4U) |
| iOS | Xsolla's iOS SDK `XsollaMobileSDK` 3.15 (Swift package, added to the Xcode project after the build) | iOS Build Support, Xcode 15+ |
| WebGL | Xsolla's Pay Station widget over the game's page (no popup to block) | the page may load `https://cdn.xsolla.net` |
| Desktop, Editor | the Pay Station page in the browser | — |

The payment token still comes from your Purser server (`/checkout/xsolla`), and the server grants the order when
Xsolla's webhook arrives: the SDKs only show the payment page. They do not need Unity IAP.

## Setup

1. Import the sample (Package Manager → Purser → Samples → **Xsolla native Pay Station**).
2. Android: install [EDM4U](https://github.com/googlesamples/unity-jar-resolver) and run **Assets → External Dependency
   Manager → Android Resolver → Resolve** (or let it resolve on build). It adds Xsolla's Maven repository and
   `com.xsolla.android:mobile` from `Editor/PurserXsollaDependencies.xml`; a newer 3.x may be set there.
   `Editor/PurserXsollaGradle.cs` applies `PurserXsollaFixManifest.gradle` to the exported project: after the manifest
   merge it leaves Xsolla's own redirect activity as the only catcher of the payment link (two would show an app chooser).
3. iOS: nothing to add; `Editor/PurserXsollaXcode.cs` adds the Swift package
   `https://github.com/xsolla/xsolla-sdk-ios` (up to the next minor of 3.15.0) to the Xcode project.
4. Pass it to the adapter:

```csharp
var payStation = XsollaNativePayStation.Create(new XsollaNativeSettings
{
    ProjectId = 123456,          // Publisher Account → your project
    LoginId = "<login id>",      // Publisher Account → Players → Login
    WebView = XsollaWebView.Auto,
});
var xsolla = new XsollaStoreAdapter(config, new XsollaOptions
{
    PayStation = payStation,
    ReturnUrl = "mygame://purchase",   // an app link of the game (Player Settings → deep links / URL schemes)
});
```

Xsolla's SDKs need the Login ID in their settings even though a payment with the server's token does not sign the
player in. Purchases in the sandbox follow `XsollaOptions.Sandbox` (the token the server created is a sandbox one).

## Licence

The native code, the jslib and the Xcode step are adapted from the
[Xsolla SDK for Unity](https://github.com/xsolla/xsolla-sdk-unity) (Apache License 2.0): see `NOTICE` and
`LICENSE-Xsolla-Apache-2.0.txt`. Test the purchase on a device in the sandbox before a release: open Pay Station, pay,
close it without paying, and come back through the return URL.

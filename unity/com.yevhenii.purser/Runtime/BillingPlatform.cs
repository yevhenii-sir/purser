using System.Collections.Generic;
using UnityEngine;

namespace Purser
{
    /// <summary>
    /// Where the build sells. Matches the platforms of the billing server (<c>game_app.platform</c>):
    /// Google Play (<c>android</c>), App Store (<c>ios</c>), Amazon Appstore (<c>amazon</c>), Steam, web.
    /// Unity IAP covers Google and Apple; the others need an <see cref="IStoreAdapter"/> in
    /// <see cref="BillingDependencies.Store"/> (<see cref="AmazonStoreAdapter"/> for Amazon,
    /// <see cref="SteamStoreAdapter"/> for Steam, <see cref="StripeStoreAdapter"/> or <see cref="XsollaStoreAdapter"/> for web).
    /// </summary>
    public enum BillingPlatform
    {
        /// <summary>Platform without a supported store (Editor, Standalone).</summary>
        Unsupported,
        /// <summary>Google Play (Android, Unity IAP).</summary>
        Google,
        /// <summary>App Store (iOS, tvOS, macOS, Unity IAP).</summary>
        Apple,
        /// <summary>Amazon Appstore (Fire OS / Android). Use <see cref="AmazonStoreAdapter"/>.</summary>
        Amazon,
        /// <summary>Steam microtransactions. Use <see cref="SteamStoreAdapter"/>.</summary>
        Steam,
        /// <summary>Browser / web shop: <see cref="StripeStoreAdapter"/>, <see cref="XsollaStoreAdapter"/> or your own
        /// <see cref="IStoreAdapter"/> (its <see cref="IStoreAdapter.Store"/> names the server's store).</summary>
        Web,
        /// <summary>Huawei AppGallery (HMS devices). Use <see cref="HuaweiStoreAdapter"/>.</summary>
        Huawei,
        /// <summary>Samsung Galaxy Store (Samsung IAP on Android). Use <see cref="SamsungStoreAdapter"/>.</summary>
        Samsung,
        /// <summary>Meta Horizon Store (Meta Quest; an Android build with store <c>meta</c> on the server). Use
        /// <see cref="MetaQuestStoreAdapter"/>.</summary>
        MetaQuest,
    }

    /// <summary>Which store an Android build talks to.</summary>
    public enum AndroidStore
    {
        /// <summary>Google Play, unless the app was installed by the Amazon Appstore, Huawei AppGallery or Galaxy Store.</summary>
        Auto,
        GooglePlay,
        AmazonAppstore,
        /// <summary>Huawei AppGallery (<see cref="HuaweiStoreAdapter"/>); <see cref="Auto"/> picks it when AppGallery
        /// installed the app.</summary>
        HuaweiAppGallery,
        /// <summary>Samsung Galaxy Store (<see cref="SamsungStoreAdapter"/>); <see cref="Auto"/> picks it when Galaxy
        /// Store installed the app.</summary>
        SamsungGalaxyStore,
    }

    /// <summary>
    /// Store ids of the billing server (<c>purser_core::registry</c>): the <c>/verify/{store}</c> route, the
    /// <see cref="BillingBuild.store"/> of a build and the key of a product's per-store id. Every
    /// <see cref="IStoreAdapter.Store"/> is one of them.
    /// </summary>
    public static class BillingStores
    {
        public const string Google = "google";
        public const string Apple = "apple";
        public const string Amazon = "amazon";
        public const string Steam = "steam";
        public const string Stripe = "stripe";
        public const string Xsolla = "xsolla";
        public const string Huawei = "huawei";
        /// <summary>Telegram Stars (Telegram Mini Apps).</summary>
        public const string Telegram = "telegram";
        /// <summary>Samsung Galaxy Store (an Android build of its own on the server).</summary>
        public const string Samsung = "samsung";

        /// <summary>Meta Horizon Store (Meta Quest).</summary>
        public const string Meta = "meta";

        /// <summary>Yandex Pay (payment page in roubles; a build of its own on the server).</summary>
        public const string YandexPay = "yandex_pay";

        /// <summary>Stores the server knows, in the order the inspector lists them.</summary>
        public static readonly IReadOnlyList<string> All = new[] { Google, Apple, Amazon, Steam, Stripe, Xsolla, Huawei, Telegram, Samsung, Meta, YandexPay };

        /// <summary>The store a platform implies; null for <see cref="BillingPlatform.Web"/> (Stripe, Xsolla, Telegram or Yandex Pay:
        /// the adapter names it) and <see cref="BillingPlatform.Unsupported"/>.</summary>
        public static string Of(BillingPlatform platform)
        {
            switch (platform)
            {
                case BillingPlatform.Google: return Google;
                case BillingPlatform.Apple: return Apple;
                case BillingPlatform.Amazon: return Amazon;
                case BillingPlatform.Steam: return Steam;
                case BillingPlatform.Huawei: return Huawei;
                case BillingPlatform.Samsung: return Samsung;
                case BillingPlatform.MetaQuest: return Meta;
                default: return null;
            }
        }
    }

    public static class BillingPlatforms
    {
        /// <summary>Store package of the Amazon Appstore (the installer of apps it delivers).</summary>
        public const string AmazonInstallerPackage = "com.amazon.venezia";

        /// <summary>Store package of Huawei AppGallery.</summary>
        public const string HuaweiInstallerPackage = "com.huawei.appmarket";

        /// <summary>Store package of Samsung Galaxy Store.</summary>
        public const string SamsungInstallerPackage = "com.sec.android.app.samsungapps";

        /// <summary>Platform Unity IAP serves on this device (Google on every Android device).</summary>
        public static BillingPlatform Current
        {
            get
            {
                switch (Application.platform)
                {
                    case RuntimePlatform.Android:
                        return BillingPlatform.Google;
                    case RuntimePlatform.IPhonePlayer:
                    case RuntimePlatform.tvOS:
                    case RuntimePlatform.OSXPlayer:
                        return BillingPlatform.Apple;
                    default:
                        return BillingPlatform.Unsupported;
                }
            }
        }

        /// <summary>Platform for a config: <see cref="Current"/>, with Android builds resolved by
        /// <see cref="BillingConfig.androidStore"/> (Auto = Amazon, Huawei or Samsung when installed by their store).</summary>
        public static BillingPlatform For(BillingConfig config)
        {
            var current = Current;
            if (current != BillingPlatform.Google || config == null)
                return current;
            switch (config.androidStore)
            {
                case AndroidStore.AmazonAppstore:
                    return BillingPlatform.Amazon;
                case AndroidStore.HuaweiAppGallery:
                    return BillingPlatform.Huawei;
                case AndroidStore.SamsungGalaxyStore:
                    return BillingPlatform.Samsung;
                case AndroidStore.Auto:
                    var installer = InstallerPackage();
                    return installer == AmazonInstallerPackage ? BillingPlatform.Amazon
                        : installer == HuaweiInstallerPackage ? BillingPlatform.Huawei
                        : installer == SamsungInstallerPackage ? BillingPlatform.Samsung
                        : BillingPlatform.Google;
                default:
                    return BillingPlatform.Google;
            }
        }

        /// <summary>True when the Amazon Appstore installed this app (Android only).</summary>
        public static bool IsAmazonAppstoreInstall() => InstallerPackage() == AmazonInstallerPackage;

        /// <summary>True when Huawei AppGallery installed this app (Android only).</summary>
        public static bool IsHuaweiAppGalleryInstall() => InstallerPackage() == HuaweiInstallerPackage;

        /// <summary>True when Samsung Galaxy Store installed this app (Android only).</summary>
        public static bool IsSamsungGalaxyStoreInstall() => InstallerPackage() == SamsungInstallerPackage;

        /// <summary>The package of the store that installed this app; null when unknown or not Android.</summary>
        public static string InstallerPackage()
        {
#if UNITY_ANDROID && !UNITY_EDITOR
            try
            {
                using (var player = new AndroidJavaClass("com.unity3d.player.UnityPlayer"))
                using (var activity = player.GetStatic<AndroidJavaObject>("currentActivity"))
                using (var pm = activity.Call<AndroidJavaObject>("getPackageManager"))
                {
                    return pm.Call<string>("getInstallerPackageName", activity.Call<string>("getPackageName"));
                }
            }
            catch (System.Exception)
            {
                return null;
            }
#else
            return null;
#endif
        }
    }
}

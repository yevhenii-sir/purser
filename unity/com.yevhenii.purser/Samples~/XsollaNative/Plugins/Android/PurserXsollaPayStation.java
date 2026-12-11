// Shows Xsolla Pay Station for a payment token the billing server created, with Xsolla's Android SDK
// (com.xsolla.android:mobile, requested by Editor/PurserXsollaDependencies.xml), and reports how it ended.
//
// Adapted from XsollaStoreClientNativeAndroid.java of the Xsolla SDK for Unity
// (https://github.com/xsolla/xsolla-sdk-unity, Apache License 2.0, see NOTICE): only the configuration and the
// token-based billing flow are kept; login, catalog, restore and consumption are left out, as the billing server owns
// the order.
package com.yevhenii.purser.xsolla;

import android.app.Activity;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.util.Log;

import androidx.annotation.Keep;
import androidx.annotation.NonNull;
import androidx.annotation.Nullable;

import com.xsolla.android.mobile.BillingClient;
import com.xsolla.android.mobile.BillingClientStateListener;
import com.xsolla.android.mobile.BillingFlowTokenParams;
import com.xsolla.android.mobile.BillingResult;
import com.xsolla.android.mobile.Config;
import com.xsolla.android.mobile.LoginUuid;
import com.xsolla.android.mobile.ProjectId;
import com.xsolla.android.mobile.Purchase;
import com.xsolla.android.mobile.PurchasesUpdatedListener;

import java.util.List;

@Keep
public final class PurserXsollaPayStation implements PurchasesUpdatedListener {
    private static final String TAG = "PurserXsolla";

    /** Called from C# through an AndroidJavaProxy: how Pay Station of {@code token} ended. */
    @Keep
    public interface Listener {
        void onClosed(String token, String result, String message);
    }

    private final Activity activity;
    private final Listener listener;
    private final int projectId;
    private final String loginId;
    private final String webView;
    private final Handler main = new Handler(Looper.getMainLooper());

    @Nullable private BillingClient client;
    private boolean clientSandbox;
    private boolean ready;
    @Nullable private String pendingToken;
    @Nullable private String currentToken;

    /**
     * @param webView {@code auto}, {@code ingame} (a WebView), {@code customtabs}, {@code trusted} (TWA) or
     *                {@code external} (the browser).
     */
    @Keep
    public PurserXsollaPayStation(Activity activity, int projectId, String loginId, String webView, Listener listener) {
        this.activity = activity;
        this.projectId = projectId;
        this.loginId = loginId;
        this.webView = webView == null ? "auto" : webView;
        this.listener = listener;
    }

    /** Opens Pay Station for {@code token}; the answer arrives through {@link Listener#onClosed}. */
    @Keep
    public void open(final String token, final boolean sandbox, final String returnUrl) {
        main.post(() -> {
            if (currentToken != null || pendingToken != null) {
                answer(token, "failed", "another payment is in progress");
                return;
            }
            try {
                if (client == null || clientSandbox != sandbox) {
                    connect(sandbox, returnUrl);
                }
            } catch (Exception e) {
                Log.w(TAG, "Xsolla SDK setup failed", e);
                answer(token, "failed", "Xsolla SDK setup failed: " + e.getMessage());
                return;
            }
            if (ready) {
                launch(token);
            } else {
                pendingToken = token;
            }
        });
    }

    /** Closes the connection (the game shuts the store down). */
    @Keep
    public void shutdown() {
        main.post(() -> {
            if (client != null) {
                client.endConnection();
            }
            client = null;
            ready = false;
        });
    }

    private void connect(boolean sandbox, @Nullable String returnUrl) {
        if (client != null) {
            client.endConnection();
        }
        ready = false;
        clientSandbox = sandbox;

        Config.Payments payments = Config.Payments.getDefault().withActivity(activityFor(webView));
        if (!TextUtils.isEmpty(returnUrl)) {
            payments = payments.withRedirectUrl(Uri.parse(returnUrl));
        }
        // The SDK signs players in only when a feature needs it (deferred authentication); a token-based payment does
        // not, but the configuration still names the project's Login.
        final Config config = new Config(
            Config.Common.getDefault().withSandboxEnabled(sandbox),
            Config.Integration.forXsolla(Config.Integration.Xsolla.Authentication.forAutoJWT(
                ProjectId.parse(projectId).getRightOrThrow(),
                LoginUuid.parse(loginId).getRightOrThrow()
            )),
            payments,
            Config.Analytics.getDefault()
        );

        final BillingClient created = BillingClient.newBuilder(activity)
            .setConfig(config)
            .setListener(this)
            .build();
        client = created;
        created.startConnection(new BillingClientStateListener() {
            @Override
            public void onBillingSetupFinished(@NonNull final BillingResult result) {
                main.post(() -> {
                    if (client != created) {
                        return;
                    }
                    final String token = pendingToken;
                    pendingToken = null;
                    if (result.getResponseCode() != BillingClient.BillingResponseCode.OK) {
                        client = null;
                        if (token != null) {
                            answer(token, "failed", "Xsolla SDK setup failed: " + result.getDebugMessage());
                        }
                        return;
                    }
                    ready = true;
                    if (token != null) {
                        launch(token);
                    }
                });
            }

            @Override
            public void onBillingServiceDisconnected() {
                main.post(() -> {
                    if (client == created) {
                        ready = false;
                        client = null;
                    }
                });
            }
        });
    }

    @Nullable
    private static Config.Payments.Activity activityFor(String webView) {
        switch (webView) {
            case "ingame":
                return Config.Payments.Activity.forWebView();
            case "customtabs":
                return Config.Payments.Activity.forCustomTabs();
            case "trusted":
                return Config.Payments.Activity.forTrustedWebActivity();
            case "external":
                return Config.Payments.Activity.forSystem();
            default:
                return null;
        }
    }

    private void launch(String token) {
        final BillingClient billing = client;
        if (billing == null) {
            answer(token, "failed", "Xsolla SDK is not connected");
            return;
        }
        currentToken = token;
        BillingResult result;
        try {
            result = billing.launchBillingFlow(activity, BillingFlowTokenParams.newBuilder()
                .setPaymentToken(token)
                .build());
        } catch (Exception e) {
            Log.w(TAG, "Pay Station did not open", e);
            currentToken = null;
            answer(token, "failed", "Pay Station did not open: " + e.getMessage());
            return;
        }
        if (result.getResponseCode() != BillingClient.BillingResponseCode.OK) {
            currentToken = null;
            answer(token, resultOf(result), result.getDebugMessage());
        }
    }

    @Override
    public void onPurchasesUpdated(@NonNull final BillingResult result, @Nullable final List<Purchase> purchases) {
        main.post(() -> {
            final String token = currentToken;
            currentToken = null;
            if (token == null) {
                return;
            }
            if (result.getResponseCode() == BillingClient.BillingResponseCode.OK && purchases != null) {
                answer(token, "paid", "");
            } else {
                answer(token, resultOf(result), result.getDebugMessage());
            }
        });
    }

    private static String resultOf(BillingResult result) {
        return result.getResponseCode() == BillingClient.BillingResponseCode.USER_CANCELED ? "cancelled" : "failed";
    }

    private void answer(String token, String result, @Nullable String message) {
        try {
            listener.onClosed(token, result, message == null ? "" : message);
        } catch (Exception e) {
            Log.w(TAG, "the Pay Station answer was not delivered", e);
        }
    }
}

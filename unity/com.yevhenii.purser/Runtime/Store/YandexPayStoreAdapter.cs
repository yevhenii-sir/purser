using System;
using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using Newtonsoft.Json;
using UnityEngine;

namespace Purser
{
    /// <summary>Settings of <see cref="YandexPayStoreAdapter"/>.</summary>
    public sealed class YandexPayOptions
    {
        /// <summary>Where the payment page sends the player back (required): the game's page (https), or in a mobile
        /// game an app link of its own, e.g. <c>mygame://purchase</c> (register the scheme as the app's deep link): the
        /// order is checked as soon as the player comes back.</summary>
        public string ReturnUrl;

        /// <summary>Pay in Yandex Pay's sandbox (test cards). The build must allow sandbox purchases on the server.</summary>
        public bool Sandbox;

        /// <summary>Opens the payment page. Default: the system browser (<c>Application.OpenURL</c>). A WebGL game may
        /// open it in the same tab or a new one.</summary>
        public Action<string> OpenPage;

        /// <summary>How often the order status is asked while the player pays.</summary>
        public TimeSpan PollInterval = TimeSpan.FromSeconds(3);

        /// <summary>How long to wait for the payment before reporting <see cref="PurchaseStatus.PendingPayment"/>.
        /// The order is remembered and checked again at the next launch.</summary>
        public TimeSpan PaymentTimeout = TimeSpan.FromMinutes(10);

        /// <summary>Orders older than this are forgotten (never paid; the server forgets them after 7 days).</summary>
        public TimeSpan ForgetAfter = TimeSpan.FromDays(2);
    }

    /// <summary>Answer of <c>POST /checkout/yandex_pay</c>.</summary>
    public sealed class YandexPayCheckoutResponse
    {
        [JsonProperty("status")] public string Status;
        [JsonProperty("message")] public string Message;
        /// <summary>The payment page to open.</summary>
        [JsonProperty("url")] public string Url;
        [JsonProperty("order_id")] public string OrderId;
        [JsonProperty("sandbox")] public bool Sandbox;
        [JsonProperty("product_id")] public string ProductId;
    }

    /// <summary>
    /// <see cref="IStoreAdapter"/> for Yandex Pay (web, desktop, and mobile games next to the app store through
    /// <see cref="CompositeStoreAdapter"/>, e.g. with <see cref="CurrencyStoreRouter"/> for roubles). Purchase: the
    /// billing server creates an order (<c>/checkout/yandex_pay</c>), the adapter opens its payment page, and the order
    /// is polled (<c>/checkout/yandex_pay/status</c>) until the server granted it (Yandex Pay's webhook, or the server
    /// reading the order itself). Unpaid orders are remembered and checked again at the next launch.
    /// <code>new BillingDependencies { Store = new YandexPayStoreAdapter(config, new YandexPayOptions { ReturnUrl = "mygame://purchase" }) }</code>
    /// The app id is the <c>yandex_pay</c> build of <see cref="BillingConfig.builds"/>; products are priced in roubles on
    /// the server. Subscriptions are not sold through this adapter.
    /// </summary>
    public sealed class YandexPayStoreAdapter : ServerCheckoutStoreAdapter, IWebhookStoreAdapter
    {
        private const string PendingKey = "purser.yandex_pay.pending";

        private sealed class CheckoutRequest
        {
            [JsonProperty("app_id")] public string AppId;
            [JsonProperty("product_id")] public string ProductId;
            [JsonProperty("user_id")] public string UserId;
            [JsonProperty("return_url")] public string ReturnUrl;
            [JsonProperty("sandbox")] public bool Sandbox;
            [JsonProperty("attribution", NullValueHandling = NullValueHandling.Ignore)] public IReadOnlyDictionary<string, string> Attribution;
        }

        private sealed class StatusRequest
        {
            [JsonProperty("app_id")] public string AppId;
            [JsonProperty("user_id")] public string UserId;
            [JsonProperty("order_id")] public string OrderId;
        }

        private readonly string m_AppId;
        private readonly YandexPayOptions m_Options;
        private readonly JsonHttp m_Http;
        private readonly string m_AppLinkPrefix;

        /// <inheritdoc/>
        public override BillingPlatform Platform => BillingPlatform.Web;
        /// <inheritdoc/>
        public override string Store => BillingStores.YandexPay;

        /// <param name="config">Server URL, request timeout and the app id of its <c>yandex_pay</c> build.</param>
        /// <param name="storage">Remembers unpaid orders across launches (default: PlayerPrefs).</param>
        public YandexPayStoreAdapter(BillingConfig config, YandexPayOptions options, IHttpTransport transport = null,
            IBillingStorage storage = null, BillingLog log = null)
            : this(config ? config.Resolved().serverBaseUrl : null, config ? config.Resolved().AppIdFor(BillingStores.YandexPay) : null,
                config ? config.Resolved().requestTimeoutSeconds : BillingConfig.DefaultRequestTimeoutSeconds, options, transport, storage, log)
        {
        }

        /// <param name="serverBaseUrl">Billing server, <c>https://&lt;host&gt;/v1/database/&lt;db&gt;/route</c>.</param>
        /// <param name="appId">App id of the Yandex Pay build on the server.</param>
        public YandexPayStoreAdapter(string serverBaseUrl, string appId, int timeoutSeconds, YandexPayOptions options,
            IHttpTransport transport = null, IBillingStorage storage = null, BillingLog log = null)
            : base(storage, log, PendingKey, (options ?? new YandexPayOptions()).ForgetAfter)
        {
            if (string.IsNullOrWhiteSpace(appId))
                throw new ArgumentException("The Yandex Pay build's app id is empty (a yandex_pay build in BillingConfig.builds)", nameof(appId));
            if (string.IsNullOrWhiteSpace(options?.ReturnUrl))
                throw new ArgumentException("YandexPayOptions.ReturnUrl is required: the payment page sends the player back there", nameof(options));
            m_Http = new JsonHttp(serverBaseUrl, timeoutSeconds, transport);
            m_AppId = appId;
            m_Options = options;
            m_AppLinkPrefix = XsollaStoreAdapter.AppLinkPrefix(m_Options.ReturnUrl);
            if (m_AppLinkPrefix != null)
                Application.deepLinkActivated += OnDeepLink;
        }

        /// <summary>The payment page sent the player back to the game: check the order now.</summary>
        internal void OnDeepLink(string url)
        {
            if (m_AppLinkPrefix != null && url != null && url.StartsWith(m_AppLinkPrefix, StringComparison.OrdinalIgnoreCase))
                CheckNow();
        }

        /// <inheritdoc/>
        public override void Dispose()
        {
            if (m_AppLinkPrefix != null)
                Application.deepLinkActivated -= OnDeepLink;
            base.Dispose();
        }

        protected override bool IsSold(BillingProductConfig product) => product.type != BillingProductType.Subscription;

        protected override async Task StartCheckoutAsync(string sku, string userId)
        {
            var request = new CheckoutRequest
            {
                AppId = m_AppId,
                ProductId = sku,
                UserId = userId,
                ReturnUrl = m_Options.ReturnUrl,
                Sandbox = m_Options.Sandbox,
                Attribution = Checkout?.Attribution?.Count > 0 ? Checkout.Attribution : null,
            };
            var res = await m_Http.PostAsync<YandexPayCheckoutResponse>("/checkout/yandex_pay", request, userId, Lifetime);
            var checkout = res.Value;
            if (!res.IsHttpSuccess || string.IsNullOrEmpty(checkout?.Url) || string.IsNullOrEmpty(checkout.OrderId))
            {
                Fail(sku, "checkout: " + (checkout?.Message ?? res.Error ?? "no answer"));
                return;
            }
            if (!IsSafePage(sku, checkout.Url))
                return;
            var order = Remember(checkout.OrderId, sku, userId);
            (m_Options.OpenPage ?? Application.OpenURL)(checkout.Url);
            RaisePending(ToOrder(order, checkout));
        }

        /// <summary>Polls <c>/checkout/yandex_pay/status</c> until the order is granted, refunded or the payment timeout
        /// passes. The attribution went with the checkout.</summary>
        public Task<ApiResult<VerifyResponse>> CheckOrderAsync(StoreOrder order, VerifyRequest request, CancellationToken ct)
        {
            var user = BuyerOf(order);
            if (user == null)
                return Task.FromResult(Answer(VerifyStatus.PendingOrCanceled, "the order belongs to another user"));
            var status = new StatusRequest { AppId = m_AppId, UserId = user, OrderId = order.TransactionId };
            return CheckAsync(order, token => m_Http.PostAsync<VerifyResponse>("/checkout/yandex_pay/status", status, user, token),
                m_Options.PollInterval, m_Options.PaymentTimeout, () => false, ct);
        }

        /// <inheritdoc/>
        public override void SetPlayerTokenProvider(IPlayerTokenProvider provider)
        {
            base.SetPlayerTokenProvider(provider);
            m_Http.Tokens = provider;
        }
    }
}

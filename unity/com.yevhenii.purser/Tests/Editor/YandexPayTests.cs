using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using Newtonsoft.Json.Linq;
using NUnit.Framework;

namespace Purser.Tests
{
    /// <summary>Billing server stand-in for the Yandex Pay routes: answers per path, synchronously.</summary>
    internal sealed class YandexPayServer : IHttpTransport
    {
        public const string Order = "ya0123456789abcdef0123456789abcd";
        public readonly List<(string Url, JObject Body)> Requests = new List<(string, JObject)>();
        public HttpResponse Checkout = new HttpResponse(200,
            "{\"status\":\"ok\",\"url\":\"https://pay.yandex.ru/l/abc\",\"order_id\":\"" + Order + "\",\"sandbox\":false,\"product_id\":\"gems_100\"}");
        /// <summary>Status answers in order; the last one repeats.</summary>
        public readonly List<HttpResponse> Statuses = new List<HttpResponse>();
        private int m_Status;

        public Task<HttpResponse> SendAsync(string method, string url, string jsonBody, IReadOnlyDictionary<string, string> headers,
            int timeoutSeconds, CancellationToken ct)
        {
            Requests.Add((url, JObject.Parse(jsonBody)));
            if (url.EndsWith("/checkout/yandex_pay"))
                return Task.FromResult(Checkout);
            var next = Statuses.Count == 0 ? Status("pending_or_canceled") : Statuses[Math.Min(m_Status, Statuses.Count - 1)];
            m_Status++;
            return Task.FromResult(next);
        }

        public int StatusCalls => Requests.Count(r => r.Url.EndsWith("/checkout/yandex_pay/status"));

        public static HttpResponse Status(string status) =>
            new HttpResponse(200, new JObject
            {
                ["status"] = status, ["message"] = "", ["order_id"] = Order, ["transaction_id"] = Order,
                ["product_id"] = "gems_100", ["delivery"] = "server",
            }.ToString());
    }

    public sealed class YandexPayStoreAdapterTests
    {
        private const string User = "player-1";
        private BillingConfig m_Config;
        private YandexPayServer m_Server;
        private List<string> m_Opened;
        private DateTime m_Now;
        private BillingService m_Service;
        private YandexPayStoreAdapter m_Adapter;

        [SetUp]
        public void SetUp()
        {
            m_Config = BillingConfig.Create("https://billing.example.com/route",
                new BillingProductConfig("gems_100", BillingProductType.Consumable),
                new BillingProductConfig("vip", BillingProductType.Subscription));
            m_Config.WithBuild(BillingStores.YandexPay, "com.test.game.web");
            m_Config.refreshEntitlementsOnInit = false;
            m_Config.restoreOnFirstLaunch = false;
            m_Config.logLevel = BillingLogLevel.None;
            m_Server = new YandexPayServer();
            m_Opened = new List<string>();
            m_Now = new DateTime(2026, 12, 11, 12, 0, 0, DateTimeKind.Utc);
        }

        [TearDown]
        public void TearDown()
        {
            m_Service?.Dispose();
            UnityEngine.Object.DestroyImmediate(m_Config);
        }

        private BillingService CreateService(string returnUrl = "mygame://purchase", bool sandbox = false)
        {
            var options = new YandexPayOptions { ReturnUrl = returnUrl, Sandbox = sandbox, OpenPage = m_Opened.Add };
            m_Adapter = new YandexPayStoreAdapter(m_Config, options, m_Server, new MemoryBillingStorage())
            {
                Delay = (d, ct) =>
                {
                    m_Now += d;
                    return Task.CompletedTask;
                },
                UtcNow = () => m_Now,
            };
            m_Service = new BillingService(m_Config, new BillingDependencies
            {
                Store = m_Adapter,
                Api = new FakeApi(),
                UserIdProvider = new StaticUserIdProvider(User),
                Storage = new MemoryBillingStorage(),
                Delay = (d, ct) => Task.CompletedTask,
                IsEditor = false,
            });
            Sync.Run(m_Service.InitializeAsync());
            return m_Service;
        }

        [Test]
        public void Purchase_OpensThePaymentPageAndPollsUntilGranted()
        {
            m_Server.Statuses.Add(YandexPayServer.Status("pending_or_canceled"));
            m_Server.Statuses.Add(YandexPayServer.Status("success"));
            CreateService(sandbox: true);
            Assert.AreEqual(BillingStores.YandexPay, m_Service.Store);

            var result = Sync.Run(m_Service.PurchaseAsync("gems_100"));

            Assert.AreEqual(PurchaseStatus.Success, result.Status, result.ToString());
            Assert.AreEqual(YandexPayServer.Order, result.TransactionId);
            CollectionAssert.AreEqual(new[] { "https://pay.yandex.ru/l/abc" }, m_Opened);
            var checkout = m_Server.Requests.First();
            Assert.AreEqual("https://billing.example.com/route/checkout/yandex_pay", checkout.Url);
            Assert.AreEqual(("com.test.game.web", "gems_100", User, "mygame://purchase", true),
                ((string)checkout.Body["app_id"], (string)checkout.Body["product_id"], (string)checkout.Body["user_id"],
                    (string)checkout.Body["return_url"], (bool)checkout.Body["sandbox"]));
            var status = m_Server.Requests.Last();
            Assert.AreEqual("https://billing.example.com/route/checkout/yandex_pay/status", status.Url);
            Assert.AreEqual(YandexPayServer.Order, (string)status.Body["order_id"]);
        }

        [Test]
        public void ACheckoutTheServerRefusesFails()
        {
            m_Server.Checkout = new HttpResponse(400, "{\"status\":\"error\",\"message\":\"gems_100: the product's price must be in RUB for Yandex Pay\"}");
            CreateService();

            var result = Sync.Run(m_Service.PurchaseAsync("gems_100"));

            Assert.AreNotEqual(PurchaseStatus.Success, result.Status);
            StringAssert.Contains("RUB", result.Message);
            Assert.IsEmpty(m_Opened);
        }

        [Test]
        public void SubscriptionsAreNotForSale()
        {
            CreateService();

            Assert.IsTrue(m_Service.GetProduct("gems_100").AvailableToPurchase);
            Assert.IsFalse(m_Service.GetProduct("vip").AvailableToPurchase);
        }

        [Test]
        public void AReturnUrlIsRequired()
        {
            Assert.Throws<ArgumentException>(() => new YandexPayStoreAdapter(m_Config, new YandexPayOptions(), m_Server, new MemoryBillingStorage()));
        }
    }
}

// IXsollaPayStation with Xsolla's own SDKs: Android (com.xsolla.android:mobile) and iOS (XsollaMobileSDK) show Pay
// Station for the server's payment token and report whether the player paid or closed it; WebGL shows Xsolla's Pay
// Station widget over the page. Elsewhere (desktop, the Editor) the Pay Station page opens in the browser.
//      var payStation = XsollaNativePayStation.Create(new XsollaNativeSettings { ProjectId = 123456, LoginId = "<login id>" });
//      var xsolla = new XsollaStoreAdapter(config, new XsollaOptions { PayStation = payStation, ReturnUrl = "mygame://purchase" });
using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using UnityEngine;

namespace Purser.Samples
{
    /// <summary>How Xsolla's Android SDK shows Pay Station (iOS: only <see cref="External"/> differs from the SDK's
    /// own choice).</summary>
    public enum XsollaWebView
    {
        /// <summary>The SDK's default.</summary>
        Auto,
        /// <summary>A WebView in the game (Android).</summary>
        InGame,
        /// <summary>Chrome Custom Tabs over the game (Android).</summary>
        CustomTabs,
        /// <summary>A Trusted Web Activity (Android).</summary>
        Trusted,
        /// <summary>The system browser.</summary>
        External,
    }

    /// <summary>The Xsolla project of <see cref="XsollaNativePayStation"/>.</summary>
    [Serializable]
    public sealed class XsollaNativeSettings
    {
        /// <summary>Project ID of Publisher Account.</summary>
        public int ProjectId;
        /// <summary>Login ID of the project's Login (Publisher Account → Players → Login). Xsolla's SDKs need it in
        /// their settings; a payment with the server's token does not sign the player in.</summary>
        public string LoginId;
        /// <summary>How Pay Station is shown on Android.</summary>
        public XsollaWebView WebView = XsollaWebView.Auto;
    }

    public sealed class XsollaNativePayStation : MonoBehaviour, IXsollaPayStation
    {
        private const string ObjectName = "PurserXsollaPayStation";

        private static XsollaNativePayStation s_Instance;
        private readonly Dictionary<string, Action<string>> m_Open = new Dictionary<string, Action<string>>();
        private readonly ConcurrentQueue<(string Token, string Result, string Message)> m_Answers =
            new ConcurrentQueue<(string, string, string)>();
        private XsollaNativeSettings m_Settings;

        /// <summary>The settings of <see cref="Create"/>.</summary>
        public XsollaNativeSettings Settings => m_Settings;

        /// <summary>The Pay Station of this game, on a GameObject of its own (answers arrive on the main thread).</summary>
        public static XsollaNativePayStation Create(XsollaNativeSettings settings)
        {
            if (settings == null || settings.ProjectId <= 0 || string.IsNullOrEmpty(settings.LoginId))
                throw new ArgumentException("XsollaNativeSettings needs the Project ID and the Login ID");
            if (s_Instance == null)
            {
                var go = new GameObject(ObjectName);
                DontDestroyOnLoad(go);
                s_Instance = go.AddComponent<XsollaNativePayStation>();
            }
            s_Instance.Init(settings);
            return s_Instance;
        }

        public void Open(XsollaPayStationRequest request, Action<string> closed)
        {
            if (string.IsNullOrEmpty(request.Token))
            {
                closed?.Invoke(XsollaPayStationResult.Failed);
                return;
            }
            m_Open[request.Token] = closed;
#if UNITY_ANDROID && !UNITY_EDITOR
            m_Android.Call("open", request.Token, request.Sandbox, request.ReturnUrl ?? "");
#elif UNITY_IOS && !UNITY_EDITOR
            PurserXsollaOpen(request.Token, request.Sandbox, request.ReturnUrl ?? "");
#elif UNITY_WEBGL && !UNITY_EDITOR
            PurserXsollaOpenWidget(request.Token, request.Sandbox ? 1 : 0, gameObject.name);
#else
            m_Open.Remove(request.Token);
            Application.OpenURL(request.Url);
#endif
        }

        private void Update()
        {
            while (m_Answers.TryDequeue(out var answer))
            {
                if (!string.IsNullOrEmpty(answer.Message))
                    Debug.Log($"[Purser] Xsolla Pay Station {answer.Result}: {answer.Message}");
                if (m_Open.TryGetValue(answer.Token, out var closed))
                {
                    m_Open.Remove(answer.Token);
                    closed?.Invoke(answer.Result);
                }
            }
        }

        /// <summary>From the SDKs' threads: handled on the next frame.</summary>
        private static void Enqueue(string token, string result, string message)
        {
            if (s_Instance != null)
                s_Instance.m_Answers.Enqueue((token ?? "", result ?? XsollaPayStationResult.Failed, message));
        }

        /// <summary>WebGL: the jslib answers <c>token|result</c> with SendMessage.</summary>
        private void OnPayStationClosed(string answer)
        {
            var i = answer?.LastIndexOf('|') ?? -1;
            if (i > 0)
                Enqueue(answer.Substring(0, i), answer.Substring(i + 1), null);
        }

        private static string WebViewName(XsollaWebView view) => view switch
        {
            XsollaWebView.InGame => "ingame",
            XsollaWebView.CustomTabs => "customtabs",
            XsollaWebView.Trusted => "trusted",
            XsollaWebView.External => "external",
            _ => "auto",
        };

#if UNITY_ANDROID && !UNITY_EDITOR
        private AndroidJavaObject m_Android;

        private sealed class Listener : AndroidJavaProxy
        {
            public Listener() : base("com.yevhenii.purser.xsolla.PurserXsollaPayStation$Listener") { }

            // Called by the bridge (Java main thread).
            public void onClosed(string token, string result, string message) => Enqueue(token, result, message);
        }

        private void Init(XsollaNativeSettings settings)
        {
            if (m_Android != null && m_Settings == settings)
                return;
            m_Settings = settings;
            m_Android?.Call("shutdown");
            m_Android?.Dispose();
            using (var player = new AndroidJavaClass("com.unity3d.player.UnityPlayer"))
            using (var activity = player.GetStatic<AndroidJavaObject>("currentActivity"))
            {
                m_Android = new AndroidJavaObject("com.yevhenii.purser.xsolla.PurserXsollaPayStation", activity,
                    settings.ProjectId, settings.LoginId, WebViewName(settings.WebView), new Listener());
            }
        }

        private void OnDestroy()
        {
            m_Android?.Call("shutdown");
            m_Android?.Dispose();
            m_Android = null;
        }
#elif UNITY_IOS && !UNITY_EDITOR
        private delegate void ClosedCallback(string token, string result, string message);

        [DllImport("__Internal")]
        private static extern void PurserXsollaInit(int projectId, string loginId, string webView, ClosedCallback callback);

        [DllImport("__Internal")]
        private static extern void PurserXsollaOpen(string token, bool sandbox, string returnUrl);

        [AOT.MonoPInvokeCallback(typeof(ClosedCallback))]
        private static void OnClosed(string token, string result, string message) => Enqueue(token, result, message);

        private void Init(XsollaNativeSettings settings)
        {
            m_Settings = settings;
            PurserXsollaInit(settings.ProjectId, settings.LoginId, WebViewName(settings.WebView), OnClosed);
        }
#elif UNITY_WEBGL && !UNITY_EDITOR
        [DllImport("__Internal")]
        private static extern void PurserXsollaOpenWidget(string token, int sandbox, string gameObject);

        private void Init(XsollaNativeSettings settings) => m_Settings = settings;
#else
        private void Init(XsollaNativeSettings settings) => m_Settings = settings;
#endif
    }
}

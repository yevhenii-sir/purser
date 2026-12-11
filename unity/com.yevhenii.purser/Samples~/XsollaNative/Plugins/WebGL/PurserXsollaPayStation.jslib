// Xsolla's Pay Station widget (a lightbox over the game's page, no popup to block) for a payment token the billing
// server created. Adapted from paystation.jslib of the Xsolla SDK for Unity
// (https://github.com/xsolla/xsolla-sdk-unity, Apache License 2.0, see NOTICE).
mergeInto(LibraryManager.library, {
	PurserXsollaOpenWidget: function (tokenPtr, sandbox, gameObjectPtr) {
		var token = UTF8ToString(tokenPtr);
		var gameObject = UTF8ToString(gameObjectPtr);
		var answered = false;
		var answer = function (result) {
			if (answered) {
				return;
			}
			answered = true;
			SendMessage(gameObject, 'OnPayStationClosed', token + '|' + result);
		};

		var openWidget = function () {
			XPayStationWidget.off();
			XPayStationWidget.on(XPayStationWidget.eventTypes.STATUS, function (event, data) {
				if (data && data.paymentInfo && data.paymentInfo.status === 'done') {
					answer('paid');
					XPayStationWidget.off();
					setTimeout(function () { XPayStationWidget.close(); }, 0);
				}
			});
			XPayStationWidget.on(XPayStationWidget.eventTypes.CLOSE, function (event, data) {
				// Closed before any payment status: not paid. After one, the payment may still be processing: the
				// order is polled as after a payment.
				answer(data === undefined ? 'cancelled' : 'paid');
				XPayStationWidget.off();
			});
			XPayStationWidget.init({
				access_token: token,
				sandbox: sandbox > 0,
				lightbox: { width: '740px', height: '760px', spinner: 'round', spinnerColor: '#cccccc' },
				queryParams: { engine: 'unity', browser_type: 'iframe', build_platform: 'webglplayer' }
			});
			XPayStationWidget.open();
		};

		if (typeof XPayStationWidget !== 'undefined') {
			openWidget();
			return;
		}
		var scriptId = 'purser-xsolla-paystation-widget';
		var script = document.getElementById(scriptId);
		if (script) {
			script.purserOpen = openWidget;
			return;
		}
		script = document.createElement('script');
		script.id = scriptId;
		script.async = true;
		script.src = 'https://cdn.xsolla.net/payments-bucket-prod/embed/1.5.0/widget.min.js';
		script.purserOpen = openWidget;
		script.addEventListener('load', function () { script.purserOpen(); }, false);
		script.addEventListener('error', function () {
			if (script.parentNode) {
				script.parentNode.removeChild(script);
			}
			answer('failed');
		}, false);
		document.getElementsByTagName('head')[0].appendChild(script);
	}
});

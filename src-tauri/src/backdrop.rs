//! Grab a small JPEG of the remote page for the blurred overlay backdrop.
//!
//! The capture uses the DevTools screencast: `Page.startScreencast` with
//! `maxWidth`/`quality` makes Chromium hand over a small JPEG of the composited
//! frame, which is all the blurred backdrop needs. It is also the only cheap
//! capture that does not disturb the page: `Page.captureScreenshot` with a
//! scaled `clip` (or a smaller `captureBeyondViewport` snapshot) makes Chromium
//! override the page's device metrics, so the live page visibly shrinks for a
//! frame or two — very obvious when the window is mirrored into VR with a GPU
//! capture tool such as Desktop+.
//!
//! Only the first frame is used; the screencast is stopped right after, so it
//! never keeps encoding frames.

/// DevTools payloads for the backdrop capture. The capture itself is
/// Windows-only; keeping the payload handling separate keeps it testable on
/// every platform.
#[cfg(any(windows, test))]
mod protocol {
    /// Longest edge of the captured frame in device pixels. The backdrop is
    /// blurred and stretched over the window, so a small frame is plenty.
    const MAX_EDGE: u32 = 400;

    /// JPEG quality for the backdrop. Low on purpose: the image is blurred.
    const JPEG_QUALITY: u32 = 45;

    /// `Page.startScreencast` arguments that deliver one small JPEG frame.
    ///
    /// Chromium scales screencast frames itself; never switch this back to a
    /// scaled `Page.captureScreenshot` clip, see the module docs.
    pub(super) fn screencast_arguments() -> String {
        serde_json::json!({
            "format": "jpeg",
            "quality": JPEG_QUALITY,
            "maxWidth": MAX_EDGE,
            "maxHeight": MAX_EDGE,
            "everyNthFrame": 1,
        })
        .to_string()
    }

    /// Base64 JPEG out of a `Page.screencastFrame` event payload.
    pub(super) fn parse_frame(json: &str) -> Result<String, String> {
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|error| format!("无法解析背景截图（{error}）。"))?;
        let data = value
            .get("data")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if data.is_empty() {
            return Err("远控页面没有返回背景截图。".to_string());
        }
        Ok(data.to_string())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn asks_for_one_small_frame() {
            let value: serde_json::Value = serde_json::from_str(&screencast_arguments()).unwrap();
            assert_eq!(value["format"], "jpeg");
            assert_eq!(value["quality"], JPEG_QUALITY);
            assert_eq!(value["maxWidth"], MAX_EDGE);
            assert_eq!(value["maxHeight"], MAX_EDGE);
            assert_eq!(value["everyNthFrame"], 1);
            // A screenshot would need a clip, which rescales the live page.
            assert!(value.get("clip").is_none());
        }

        #[test]
        fn reads_frame_payload() {
            let data = parse_frame(r#"{"data":"/9j/4AAQSkZJRg==","sessionId":3}"#).unwrap();
            assert_eq!(data, "/9j/4AAQSkZJRg==");
            assert!(parse_frame(r#"{"data":""}"#).is_err());
            assert!(parse_frame("{}").is_err());
            assert!(parse_frame("not json").is_err());
        }
    }
}

/// The screencast grab that is currently in flight on the UI thread.
///
/// `webview2_com` handlers must not unregister themselves from inside their own
/// callback, so the registration lives here and is released by [`finish`] on a
/// follow-up `with_webview` call.
#[cfg(windows)]
mod grab {
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2, ICoreWebView2DevToolsProtocolEventReceiver,
    };
    use webview2_com::{
        take_pwstr, CallDevToolsProtocolMethodCompletedHandler,
        DevToolsProtocolEventReceivedEventHandler,
    };
    use windows::core::HSTRING;

    use super::protocol::{parse_frame, screencast_arguments};

    struct Registration {
        receiver: ICoreWebView2DevToolsProtocolEventReceiver,
        token: i64,
    }

    thread_local! {
        static ACTIVE: RefCell<Option<Registration>> = const { RefCell::new(None) };
    }

    fn call(core: &ICoreWebView2, method: &str, arguments: &str) -> windows::core::Result<()> {
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
        unsafe {
            core.CallDevToolsProtocolMethod(
                &HSTRING::from(method),
                &HSTRING::from(arguments),
                &handler,
            )
        }
    }

    /// Drops the registration, and with it the pending frame sender.
    fn forget() {
        ACTIVE.with(|slot| {
            if let Some(registration) = slot.borrow_mut().take() {
                unsafe {
                    let _ = registration
                        .receiver
                        .remove_DevToolsProtocolEventReceived(registration.token);
                }
            }
        });
    }

    pub(super) fn start(
        core: &ICoreWebView2,
        sender: tokio::sync::oneshot::Sender<Result<String, String>>,
    ) {
        // A grab that never produced a frame must not outlive its registration.
        forget();

        let receiver = match unsafe {
            core.GetDevToolsProtocolEventReceiver(&HSTRING::from("Page.screencastFrame"))
        } {
            Ok(receiver) => receiver,
            Err(error) => {
                let _ = sender.send(Err(format!("无法等待背景截图（{error}）。")));
                return;
            }
        };

        let pending = Arc::new(Mutex::new(Some(sender)));
        let handler =
            DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_webview, args| {
                // A screencast keeps sending frames; only the first one is ours.
                let Some(sender) = pending.lock().ok().and_then(|mut slot| slot.take()) else {
                    return Ok(());
                };
                let payload = args
                    .and_then(|args| {
                        let mut value = windows::core::PWSTR::null();
                        unsafe { args.ParameterObjectAsJson(&mut value).ok()? };
                        Some(take_pwstr(value))
                    })
                    .unwrap_or_default();
                let _ = sender.send(parse_frame(&payload));
                Ok(())
            }));

        let mut token = 0;
        if let Err(error) =
            unsafe { receiver.add_DevToolsProtocolEventReceived(&handler, &mut token) }
        {
            // Dropping the handler also drops the sender, so the caller fails
            // instead of waiting for the timeout.
            crate::logging::warn(&format!("无法监听背景截图: {error}"));
            return;
        }
        ACTIVE.with(|slot| *slot.borrow_mut() = Some(Registration { receiver, token }));

        if let Err(error) = call(core, "Page.startScreencast", &screencast_arguments()) {
            crate::logging::warn(&format!("背景截图请求失败: {error}"));
            forget();
        }
    }

    pub(super) fn finish(core: Option<&ICoreWebView2>) {
        if let Some(core) = core {
            if ACTIVE.with(|slot| slot.borrow().is_some()) {
                let _ = call(core, "Page.stopScreencast", "{}");
            }
        }
        forget();
    }
}

/// Starts the backdrop grab; the first screencast frame is sent back as
/// base64-encoded JPEG data. Call [`finish`] afterwards.
#[cfg(windows)]
pub fn capture(
    platform: tauri::webview::PlatformWebview,
    sender: tokio::sync::oneshot::Sender<Result<String, String>>,
) {
    match unsafe { platform.controller().CoreWebView2() } {
        Ok(core) => grab::start(&core, sender),
        Err(error) => {
            let _ = sender.send(Err(format!("无法读取远控页面（{error}）。")));
        }
    }
}

/// Stops the screencast from [`capture`] and releases its event handler. Must
/// run on the UI thread, even when the frame never arrived.
#[cfg(windows)]
pub fn finish(platform: tauri::webview::PlatformWebview) {
    let controller = platform.controller();
    let core = unsafe { controller.CoreWebView2() }.ok();
    grab::finish(core.as_ref());
}

#[cfg(not(windows))]
pub fn capture(
    _platform: tauri::webview::PlatformWebview,
    sender: tokio::sync::oneshot::Sender<Result<String, String>>,
) {
    let _ = sender.send(Err("当前平台不支持背景截图。".to_string()));
}

#[cfg(not(windows))]
pub fn finish(_platform: tauri::webview::PlatformWebview) {}

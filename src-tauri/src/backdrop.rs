//! Grab a small JPEG of the remote page for the blurred overlay backdrop.
//!
//! The backdrop is blurred and stretched over the whole window, so it is
//! captured at a fraction of the viewport: `Page.captureScreenshot` with a
//! scaled `clip` makes Chromium produce the small image directly instead of
//! reading back the full device-pixel surface. That keeps the remote page's
//! frame pipeline mostly free when the menu opens (a full-resolution readback
//! stalls the compositor) and hands the local chrome WebView a few kilobytes
//! instead of a few hundred.

/// DevTools payloads for the backdrop capture. The capture itself is
/// Windows-only; keeping the payload handling separate keeps it testable on
/// every platform.
#[cfg(any(windows, test))]
mod protocol {
    /// Width of the captured backdrop in CSS pixels. The image is blurred
    /// afterwards, so extra detail is wasted work.
    const TARGET_WIDTH: f64 = 320.0;

    /// JPEG quality for the backdrop. Low on purpose: the CSS blur hides it.
    const JPEG_QUALITY: u32 = 55;

    /// Visible area of the remote page, in CSS pixels.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub(super) struct Viewport {
        /// Page coordinates of the visible corner (scroll offset).
        pub(super) x: f64,
        pub(super) y: f64,
        pub(super) width: f64,
        pub(super) height: f64,
    }

    pub(super) fn parse_viewport(json: &str) -> Result<Viewport, String> {
        let value: serde_json::Value = serde_json::from_str(json)
            .map_err(|error| format!("无法读取远控页面尺寸（{error}）。"))?;
        let viewport = value
            .get("cssVisualViewport")
            .or_else(|| value.get("cssLayoutViewport"))
            .ok_or_else(|| "远控页面没有返回可用尺寸。".to_string())?;
        let number = |key: &str| viewport.get(key).and_then(serde_json::Value::as_f64);
        let width = number("clientWidth").unwrap_or(0.0);
        let height = number("clientHeight").unwrap_or(0.0);
        if width < 1.0 || height < 1.0 {
            return Err("远控页面尺寸异常，无法截取背景。".to_string());
        }
        Ok(Viewport {
            x: number("pageX").unwrap_or(0.0),
            y: number("pageY").unwrap_or(0.0),
            width,
            height,
        })
    }

    /// `Page.captureScreenshot` arguments that return a small JPEG of the whole
    /// visible area.
    pub(super) fn screenshot_arguments(viewport: Viewport) -> String {
        let scale = (TARGET_WIDTH / viewport.width).clamp(0.01, 1.0);
        serde_json::json!({
            "format": "jpeg",
            "quality": JPEG_QUALITY,
            "fromSurface": true,
            "captureBeyondViewport": false,
            "clip": {
                "x": viewport.x,
                "y": viewport.y,
                "width": viewport.width,
                "height": viewport.height,
                "scale": scale,
            },
        })
        .to_string()
    }

    pub(super) fn parse_screenshot(json: &str) -> Result<String, String> {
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
        fn parses_visual_viewport() {
            let json = r#"{"cssVisualViewport":{"clientWidth":944.8,"clientHeight":556,"pageX":0,"pageY":120},"cssLayoutViewport":{"clientWidth":944,"clientHeight":556}}"#;
            assert_eq!(
                parse_viewport(json).unwrap(),
                Viewport {
                    x: 0.0,
                    y: 120.0,
                    width: 944.8,
                    height: 556.0,
                }
            );
        }

        #[test]
        fn falls_back_to_layout_viewport() {
            let json = r#"{"cssLayoutViewport":{"clientWidth":800,"clientHeight":600}}"#;
            assert_eq!(
                parse_viewport(json).unwrap(),
                Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: 800.0,
                    height: 600.0,
                }
            );
        }

        #[test]
        fn rejects_missing_or_empty_viewport() {
            assert!(parse_viewport("{}").is_err());
            assert!(parse_viewport("not json").is_err());
            assert!(
                parse_viewport(r#"{"cssVisualViewport":{"clientWidth":0,"clientHeight":0}}"#)
                    .is_err()
            );
        }

        #[test]
        fn scales_the_clip_down_to_the_target_width() {
            let arguments = screenshot_arguments(Viewport {
                x: 0.0,
                y: 0.0,
                width: 1280.0,
                height: 720.0,
            });
            let value: serde_json::Value = serde_json::from_str(&arguments).unwrap();
            assert_eq!(value["format"], "jpeg");
            assert_eq!(value["quality"], JPEG_QUALITY);
            assert_eq!(value["fromSurface"], true);
            assert_eq!(value["captureBeyondViewport"], false);
            assert_eq!(value["clip"]["width"], 1280.0);
            assert_eq!(value["clip"]["height"], 720.0);
            assert_eq!(value["clip"]["scale"], 0.25);
        }

        #[test]
        fn never_upscales_a_small_viewport() {
            let arguments = screenshot_arguments(Viewport {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 120.0,
            });
            let value: serde_json::Value = serde_json::from_str(&arguments).unwrap();
            assert_eq!(value["clip"]["scale"], 1.0);
            assert_eq!(value["clip"]["width"], 200.0);
        }

        #[test]
        fn keeps_the_scroll_offset_in_the_clip() {
            let arguments = screenshot_arguments(Viewport {
                x: 0.0,
                y: 480.0,
                width: 960.0,
                height: 540.0,
            });
            let value: serde_json::Value = serde_json::from_str(&arguments).unwrap();
            assert_eq!(value["clip"]["y"], 480.0);
        }

        #[test]
        fn reads_screenshot_payload() {
            let data = parse_screenshot(r#"{"data":"/9j/4AAQSkZJRg=="}"#).unwrap();
            assert_eq!(data, "/9j/4AAQSkZJRg==");
            assert!(parse_screenshot(r#"{"data":""}"#).is_err());
            assert!(parse_screenshot("{}").is_err());
            assert!(parse_screenshot("not json").is_err());
        }
    }
}

/// Captures the backdrop and sends it back as base64-encoded JPEG data.
#[cfg(windows)]
pub fn capture(
    platform: tauri::webview::PlatformWebview,
    sender: tokio::sync::oneshot::Sender<Result<String, String>>,
) {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::HSTRING;

    use self::protocol::{parse_screenshot, parse_viewport, screenshot_arguments};

    let controller = platform.controller();
    let core = match unsafe { controller.CoreWebView2() } {
        Ok(core) => core,
        Err(error) => {
            let _ = sender.send(Err(format!("无法读取远控页面（{error}）。")));
            return;
        }
    };

    let capture_core = core.clone();
    // Two DevTools calls: the screenshot needs the viewport geometry so the
    // clip covers the whole page and the scale keeps the result small.
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
        move |result: windows::core::Result<()>, json: String| {
            let viewport = match result
                .map_err(|error| format!("无法读取远控页面尺寸（{error}）。"))
                .and_then(|()| parse_viewport(&json))
            {
                Ok(viewport) => viewport,
                Err(error) => {
                    let _ = sender.send(Err(error));
                    return Ok(());
                }
            };

            let method = HSTRING::from("Page.captureScreenshot");
            let arguments = HSTRING::from(screenshot_arguments(viewport));
            let capture_handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                move |result: windows::core::Result<()>, json: String| {
                    let outcome = result
                        .map_err(|error| format!("无法截取远控画面（{error}）。"))
                        .and_then(|()| parse_screenshot(&json));
                    match &outcome {
                        Ok(data) => crate::logging::info(&format!(
                            "背景截图: {} 字节（base64）",
                            data.len()
                        )),
                        Err(error) => crate::logging::warn(&format!("背景截图失败: {error}")),
                    }
                    let _ = sender.send(outcome);
                    Ok(())
                },
            ));
            if let Err(error) = unsafe {
                capture_core.CallDevToolsProtocolMethod(&method, &arguments, &capture_handler)
            } {
                crate::logging::warn(&format!("背景截图请求失败: {error}"));
            }
            Ok(())
        },
    ));

    let method = HSTRING::from("Page.getLayoutMetrics");
    if let Err(error) =
        unsafe { core.CallDevToolsProtocolMethod(&method, &HSTRING::from("{}"), &handler) }
    {
        crate::logging::warn(&format!("背景截图尺寸请求失败: {error}"));
    }
}

#[cfg(not(windows))]
pub fn capture(
    _platform: tauri::webview::PlatformWebview,
    sender: tokio::sync::oneshot::Sender<Result<String, String>>,
) {
    let _ = sender.send(Err("当前平台不支持背景截图。".to_string()));
}

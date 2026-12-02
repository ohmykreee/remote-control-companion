//! Keeps browser print/save surfaces out of the embedded pages.
//!
//! The remote page is foreign web content running inside a desktop shell. Its
//! native context menu should not offer "Print" / "Save as", and browser
//! shortcuts should not open print or save dialogs. Everything else stays
//! native: copy, cut, paste, select all, inspect, and so on.
//!
//! WebKitGTK has no built-in print or save-page UI, so Linux needs no host-side
//! guard here. Page scripts calling `print()` are blocked by the injected
//! bootstrap on every platform.

use tauri::Webview;

/// Applies the guards to a WebView. Call once for each created WebView.
pub fn install(webview: &Webview) {
    #[cfg(windows)]
    win32::install(webview);

    #[cfg(not(windows))]
    let _ = webview;
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;

    use tauri::Webview;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2, ICoreWebView2AcceleratorKeyPressedEventArgs2, ICoreWebView2ContextMenuItem,
        ICoreWebView2ContextMenuItemCollection, ICoreWebView2Controller, ICoreWebView2_11,
        COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    };
    use webview2_com::{AcceleratorKeyPressedEventHandler, ContextMenuRequestedEventHandler};
    use windows::core::{Interface, PWSTR};
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VK_CONTROL, VK_MENU, VK_P, VK_S,
    };

    pub(super) fn install(webview: &Webview) {
        let _ = webview.with_webview(|platform| {
            let controller = platform.controller();
            let core = match unsafe { controller.CoreWebView2() } {
                Ok(core) => core,
                Err(error) => {
                    crate::logging::warn(&format!("无法设置打印/保存拦截: {error}"));
                    return;
                }
            };
            install_context_menu_filter(&core);
            install_accelerator_filter(&controller);
        });
    }

    /// Removes the print and save entries from the default context menu while
    /// leaving every other native item (copy, paste, inspect, ...) untouched.
    fn install_context_menu_filter(core: &ICoreWebView2) {
        let Ok(core) = core.cast::<ICoreWebView2_11>() else {
            crate::logging::warn("当前 WebView2 版本过旧，无法拦截右键菜单的打印/保存项");
            return;
        };
        let handler = ContextMenuRequestedEventHandler::create(Box::new(|_sender, args| {
            if let Some(args) = args {
                if let Ok(items) = unsafe { args.MenuItems() } {
                    remove_blocked_items(&items);
                }
            }
            Ok(())
        }));
        let mut token = 0i64;
        if let Err(error) = unsafe { core.add_ContextMenuRequested(&handler, &mut token) } {
            crate::logging::warn(&format!("无法拦截右键菜单的打印/保存项: {error}"));
        }
    }

    fn remove_blocked_items(items: &ICoreWebView2ContextMenuItemCollection) {
        let mut count = 0u32;
        if unsafe { items.Count(&mut count) }.is_err() {
            return;
        }
        let mut index = 0u32;
        while index < count {
            let Ok(item) = (unsafe { items.GetValueAtIndex(index) }) else {
                index += 1;
                continue;
            };
            if is_blocked_name(&item) {
                if unsafe { items.RemoveValueAtIndex(index) }.is_ok() {
                    count -= 1;
                    continue;
                }
            } else if let Ok(children) = unsafe { item.Children() } {
                remove_blocked_items(&children);
            }
            index += 1;
        }
    }

    fn is_blocked_name(item: &ICoreWebView2ContextMenuItem) -> bool {
        let mut raw = PWSTR::null();
        if unsafe { item.Name(&mut raw) }.is_err() {
            return false;
        }
        let name = unsafe { raw.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(raw.0 as *const c_void)) };
        is_blocked_menu_name(&name)
    }

    fn is_blocked_menu_name(name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        name.starts_with("print") || name.starts_with("save")
    }

    /// Stops the browser from acting on Ctrl+P / Ctrl+S. The event itself is
    /// still delivered to the page, so shortcuts implemented by the remote
    /// console keep working.
    fn install_accelerator_filter(controller: &ICoreWebView2Controller) {
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(|_sender, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
            if unsafe { args.KeyEventKind(&mut kind) }.is_err() {
                return Ok(());
            }
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
            {
                return Ok(());
            }
            let mut key = 0u32;
            if unsafe { args.VirtualKey(&mut key) }.is_err() {
                return Ok(());
            }
            if !is_print_or_save_shortcut(key) {
                return Ok(());
            }
            match args.cast::<ICoreWebView2AcceleratorKeyPressedEventArgs2>() {
                Ok(args) => {
                    let _ = unsafe { args.SetIsBrowserAcceleratorKeyEnabled(false) };
                }
                Err(_) => {
                    // Older runtimes cannot skip only the browser handling;
                    // consuming the key is the safe fallback.
                    let _ = unsafe { args.SetHandled(true) };
                }
            }
            Ok(())
        }));
        let mut token = 0i64;
        if let Err(error) = unsafe { controller.add_AcceleratorKeyPressed(&handler, &mut token) } {
            crate::logging::warn(&format!("无法拦截打印/保存快捷键: {error}"));
        }
    }

    fn is_print_or_save_shortcut(key: u32) -> bool {
        if key != u32::from(VK_P.0) && key != u32::from(VK_S.0) {
            return false;
        }
        let ctrl_down = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0;
        let alt_down = unsafe { GetKeyState(i32::from(VK_MENU.0)) } < 0;
        ctrl_down && !alt_down
    }

    #[cfg(test)]
    mod tests {
        use super::is_blocked_menu_name;

        #[test]
        fn blocks_print_and_every_save_variant() {
            for name in [
                "print",
                "printPreview",
                "saveAs",
                "saveImageAs",
                "saveLinkAs",
                "saveMediaAs",
            ] {
                assert!(is_blocked_menu_name(name), "{name} should be removed");
            }
        }

        #[test]
        fn keeps_editing_and_navigation_items() {
            for name in [
                "copy",
                "cut",
                "paste",
                "selectAll",
                "reload",
                "inspectElement",
            ] {
                assert!(!is_blocked_menu_name(name), "{name} should stay");
            }
        }
    }
}

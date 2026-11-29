//! Cross-platform transparent always-on-top overlay helpers, cached global cursor queries,
//! per-monitor fullscreen auto-hide detection, and Launch-on-Startup registration.

use glam::Vec2;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::window::{Window, WindowAttributes, WindowLevel};

/// Snapshot of the OS pointer position and primary button state relative to an overlay window.
#[derive(Debug, Clone, Copy)]
pub struct PointerSnapshot {
    /// Cursor position in **logical window coordinates** relative to the client top-left.
    pub pos: Vec2,
    /// `true` if the OS reports the logical primary mouse button is currently held down.
    pub primary_button_down: bool,
}

/// Physical monitor bounding rectangle `(x, y, width, height)` for fullscreen checks.
#[derive(Debug, Clone, Copy)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Builds `winit::window::WindowAttributes` configured for a transparent, borderless,
/// always-on-top overlay covering the specified physical monitor rectangle.
pub fn overlay_window_attributes(
    title: &str,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) -> WindowAttributes {
    let attrs = Window::default_attributes()
        .with_title(title)
        .with_visible(false)
        .with_transparent(true)
        .with_decorations(false)
        .with_resizable(false)
        .with_window_level(WindowLevel::AlwaysOnTop)
        .with_position(position)
        .with_inner_size(size);

    #[cfg(target_os = "windows")]
    let attrs = {
        use winit::platform::windows::WindowAttributesExtWindows;
        attrs.with_skip_taskbar(true)
    };

    #[cfg(target_os = "macos")]
    let attrs = {
        use winit::platform::macos::WindowAttributesExtMacOS;
        attrs.with_has_shadow(false)
    };

    attrs
}

/// Manages per-pixel click-through state on an overlay window without redundant OS calls.
#[derive(Debug, Default)]
pub struct OverlayClickThrough {
    last_hittest: Option<bool>,
}

impl OverlayClickThrough {
    /// Creates a new click-through state tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Updates whether the overlay window accepts pointer events (`hittest = true`)
    /// or passes clicks straight through to underlying windows (`hittest = false`).
    pub fn set_hittest(&mut self, window: &Window, hittest: bool) {
        if self.last_hittest == Some(hittest) {
            return;
        }
        if let Err(err) = window.set_cursor_hittest(hittest) {
            log::warn!("failed to set cursor hittest={hittest}: {err}");
        } else {
            self.last_hittest = Some(hittest);
        }
    }
}

/// Applies post-creation OS-specific overlay tweaks (tool window flags, taskbar/pager skip,
/// multi-space visibility).
pub fn configure_overlay_window(window: &Window) {
    window.set_window_level(WindowLevel::AlwaysOnTop);
    platform::configure_window(window);
}

/// Restores a minimized/backgrounded window (such as Hangiee Studio) and raises it to the
/// foreground on desktop platforms.
pub fn bring_window_to_front(window: &Window) {
    window.set_minimized(false);
    window.set_visible(true);
    platform::bring_window_to_front(window);
    window.focus_window();
}

/// Persistent OS pointer & fullscreen state tracker that caches display connections (e.g., X11).
#[derive(Default)]
pub struct PointerTracker {
    inner: platform::PlatformPointerTracker,
}

impl PointerTracker {
    /// Creates a new pointer tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Queries the global pointer position in logical window coordinates and primary-button state.
    pub fn query(&mut self, window: &Window) -> Option<PointerSnapshot> {
        self.inner.query(window)
    }

    /// Returns `true` if another application's window is fullscreen on the given `monitor_rect`.
    pub fn is_monitor_fullscreen(
        &mut self,
        monitor_rect: MonitorRect,
        ignored_windows: &[&Window],
    ) -> bool {
        self.inner
            .is_monitor_fullscreen(monitor_rect, ignored_windows)
    }
}

/// Process-wide single-instance lock so launching Hangiee repeatedly activates the running
/// instance instead of spawning duplicate overlays and tray icons.
pub struct SingleInstanceGuard {
    inner: Option<platform::PlatformSingleInstance>,
}

impl SingleInstanceGuard {
    /// Tries to become the primary Hangiee instance.
    ///
    /// Returns `None` if another instance already holds the lock (after signaling it to wake).
    pub fn try_acquire() -> Option<Self> {
        platform::PlatformSingleInstance::try_acquire().map(|inner| Self { inner: Some(inner) })
    }

    /// Starts listening for secondary launch signals and invokes `on_activate` when triggered.
    pub fn listen_for_activation<F>(&mut self, on_activate: F)
    where
        F: Fn() + Send + 'static,
    {
        if let Some(inner) = &mut self.inner {
            inner.listen_for_activation(Box::new(on_activate));
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.inner.take();
    }
}

/// Returns `true` if Hangiee is registered to launch automatically on user login.
pub fn is_autostart_enabled() -> bool {
    platform::is_autostart_enabled()
}

/// Enables or disables Launch on Startup for the current Hangiee executable.
pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
    platform::set_autostart_enabled(enabled)
}

/// Formats a macOS LaunchAgent plist for Hangiee autostart.
pub fn format_macos_launch_agent_plist(exe_path: &str) -> String {
    let escaped = exe_path
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>com.hangiee.app</string>
    <key>ProgramArguments</key>
    <array>
        <string>{escaped}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#
    )
}

/// Formats a Linux XDG `.desktop` autostart entry for Hangiee with proper Exec & field-code escaping.
pub fn format_linux_autostart_entry(exe_path: &str) -> String {
    let escaped = exe_path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`")
        .replace('%', "%%");
    format!(
        "[Desktop Entry]\nType=Application\nName=Hangiee\nComment=Lightweight desktop hanging charms\nExec=\"{escaped}\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    )
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{MonitorRect, PointerSnapshot};
    use glam::Vec2;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, POINT, RECT, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ, RegCloseKey, RegDeleteValueW,
        RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
        WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, GWL_EXSTYLE, GWL_STYLE,
        GetClassNameW, GetCursorPos, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
        GetSystemMetrics, GetWindowLongPtrW, GetWindowLongW, GetWindowRect, IsIconic,
        IsWindowVisible, IsZoomed, SM_SWAPBUTTON, SW_RESTORE, SW_SHOW, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_CAPTION, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_THICKFRAME,
    };
    use winit::window::Window;

    const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0";
    const APP_VALUE_NAME: &str = "Hangiee\0";
    const SINGLE_INSTANCE_MUTEX: &str = "Local\\HangieeSingleInstanceLock\0";
    const ACTIVATE_EVENT_NAME: &str = "Local\\HangieeActivateStudioEvent\0";

    #[derive(Clone, Copy)]
    struct SendHandle(HANDLE);
    // SAFETY: Win32 event handles can be waited on and signaled across threads until closed in Drop.
    unsafe impl Send for SendHandle {}

    pub struct PlatformSingleInstance {
        mutex: HANDLE,
        activate_event: HANDLE,
        stop: Arc<AtomicBool>,
        waiter: Option<JoinHandle<()>>,
    }

    impl PlatformSingleInstance {
        pub fn try_acquire() -> Option<Self> {
            Self::try_acquire_with_names(SINGLE_INSTANCE_MUTEX, ACTIVATE_EVENT_NAME)
        }

        pub fn try_acquire_with_names(mutex_name: &str, event_name: &str) -> Option<Self> {
            let mutex_w: Vec<u16> = mutex_name.encode_utf16().collect();
            let event_w: Vec<u16> = event_name.encode_utf16().collect();
            // SAFETY: null-terminated UTF-16 strings valid for call duration.
            unsafe {
                let mutex = CreateMutexW(std::ptr::null(), 1, mutex_w.as_ptr());
                if mutex.is_null() {
                    return None;
                }
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    CloseHandle(mutex);
                    AllowSetForegroundWindow(ASFW_ANY);
                    let ev = OpenEventW(EVENT_MODIFY_STATE, 0, event_w.as_ptr());
                    if !ev.is_null() {
                        SetEvent(ev);
                        CloseHandle(ev);
                    }
                    return None;
                }
                let activate_event = CreateEventW(std::ptr::null(), 0, 0, event_w.as_ptr());
                Some(Self {
                    mutex,
                    activate_event,
                    stop: Arc::new(AtomicBool::new(false)),
                    waiter: None,
                })
            }
        }

        pub fn listen_for_activation(&mut self, on_activate: Box<dyn Fn() + Send + 'static>) {
            if self.activate_event.is_null() || self.waiter.is_some() {
                return;
            }
            let ev = SendHandle(self.activate_event);
            let stop = self.stop.clone();
            self.waiter = Some(std::thread::spawn(move || {
                let handle = ev;
                loop {
                    // SAFETY: `activate_event` remains open until after `waiter.join()` in Drop.
                    let wait_res = unsafe { WaitForSingleObject(handle.0, INFINITE) };
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    if wait_res == WAIT_OBJECT_0 {
                        on_activate();
                    } else {
                        break;
                    }
                }
            }));
        }
    }

    impl Drop for PlatformSingleInstance {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            // SAFETY: Closing handles only after joining the waiter thread.
            unsafe {
                if !self.activate_event.is_null() {
                    SetEvent(self.activate_event);
                    if let Some(handle) = self.waiter.take() {
                        let _ = handle.join();
                    }
                    CloseHandle(self.activate_event);
                }
                if !self.mutex.is_null() {
                    CloseHandle(self.mutex);
                }
            }
        }
    }

    #[derive(Default)]
    pub struct PlatformPointerTracker;

    fn hwnd_from_window(window: &Window) -> Option<HWND> {
        let handle = window.window_handle().ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
            _ => None,
        }
    }

    fn is_windows_shell_window(hwnd: HWND) -> bool {
        let mut buf = [0u16; 64];
        // SAFETY: `hwnd` is a valid Win32 window and `buf` is stack-allocated.
        let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len <= 0 {
            return false;
        }
        let class_name = String::from_utf16_lossy(&buf[..len as usize]);
        matches!(
            class_name.as_str(),
            "WorkerW"
                | "Progman"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "XamlExplorerHostWindow"
                | "TopLevelWindowForOverflowXamlIsland"
                | "TaskListThumbnailWnd"
        )
    }

    pub fn configure_window(window: &Window) {
        let Some(hwnd) = hwnd_from_window(window) else {
            return;
        };
        // SAFETY: `hwnd` is a valid Win32 window handle owned by `window` on the UI thread.
        unsafe {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let desired = ex_style | (WS_EX_TOOLWINDOW as isize) | (WS_EX_NOACTIVATE as isize);
            if desired != ex_style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired);
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    pub fn bring_window_to_front(window: &Window) {
        let Some(hwnd) = hwnd_from_window(window) else {
            return;
        };
        // SAFETY: `hwnd` is a valid Win32 window handle owned by `window` on the UI thread.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
        }
    }

    impl PlatformPointerTracker {
        pub fn query(&mut self, window: &Window) -> Option<PointerSnapshot> {
            let hwnd = hwnd_from_window(window)?;
            let mut pt = POINT { x: 0, y: 0 };
            // SAFETY: `pt` is a valid stack POINT and `hwnd` belongs to `window`.
            let ok = unsafe { GetCursorPos(&mut pt) != 0 && ScreenToClient(hwnd, &mut pt) != 0 };
            if !ok {
                return None;
            }
            // Respect Windows swapped mouse buttons (`SM_SWAPBUTTON`) so left-handed users can drag.
            // SAFETY: `GetSystemMetrics` and `GetAsyncKeyState` take standard constants.
            let primary_button_down = unsafe {
                let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
                let vkey = if swapped { VK_RBUTTON } else { VK_LBUTTON };
                GetAsyncKeyState(i32::from(vkey)) < 0
            };
            let scale = window.scale_factor() as f32;
            Some(PointerSnapshot {
                pos: Vec2::new(pt.x as f32 / scale, pt.y as f32 / scale),
                primary_button_down,
            })
        }

        pub fn is_monitor_fullscreen(
            &mut self,
            monitor_rect: MonitorRect,
            ignored_windows: &[&Window],
        ) -> bool {
            // SAFETY: Win32 foreground/monitor queries with stack-allocated structs.
            unsafe {
                let fg = GetForegroundWindow();
                if fg.is_null()
                    || fg == GetShellWindow()
                    || fg == GetDesktopWindow()
                    || IsWindowVisible(fg) == 0
                    || IsIconic(fg) != 0
                    || is_windows_shell_window(fg)
                {
                    return false;
                }
                if ignored_windows
                    .iter()
                    .filter_map(|w| hwnd_from_window(w))
                    .any(|h| h == fg)
                {
                    return false;
                }

                let mut fg_rect = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if GetWindowRect(fg, &mut fg_rect) == 0 {
                    return false;
                }

                let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
                if hmon.is_null() {
                    return false;
                }
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    rcMonitor: RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    },
                    rcWork: RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    },
                    dwFlags: 0,
                };
                if GetMonitorInfoW(hmon, &mut mi) == 0 {
                    return false;
                }

                let mon = mi.rcMonitor;
                let target_right = monitor_rect.x + monitor_rect.width as i32;
                let target_bottom = monitor_rect.y + monitor_rect.height as i32;
                let same_monitor = (mon.left - monitor_rect.x).abs() <= 4
                    && (mon.top - monitor_rect.y).abs() <= 4
                    && (mon.right - target_right).abs() <= 4
                    && (mon.bottom - target_bottom).abs() <= 4;
                if !same_monitor {
                    return false;
                }

                // Ignore normal titled/resizable/maximized desktop windows covering only the work area.
                let style = GetWindowLongW(fg, GWL_STYLE) as u32;
                if (style & WS_CAPTION) == WS_CAPTION {
                    return false;
                }
                if IsZoomed(fg) != 0 && (style & WS_THICKFRAME) != 0 {
                    return false;
                }
                if mi.rcWork.bottom < mon.bottom && fg_rect.bottom <= mi.rcWork.bottom + 8 {
                    return false;
                }

                fg_rect.left <= mon.left + 1
                    && fg_rect.top <= mon.top + 1
                    && fg_rect.right >= mon.right - 1
                    && fg_rect.bottom >= mon.bottom - 1
            }
        }
    }

    pub fn is_autostart_enabled() -> bool {
        let subkey: Vec<u16> = RUN_SUBKEY.encode_utf16().collect();
        let val_name: Vec<u16> = APP_VALUE_NAME.encode_utf16().collect();
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: Valid null-terminated UTF-16 registry strings and stack HKEY pointer.
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut key) != 0 {
                return false;
            }
            let status = RegQueryValueExW(
                key,
                val_name.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            RegCloseKey(key);
            status == 0
        }
    }

    pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
        let subkey: Vec<u16> = RUN_SUBKEY.encode_utf16().collect();
        let val_name: Vec<u16> = APP_VALUE_NAME.encode_utf16().collect();
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: Valid null-terminated UTF-16 registry strings and stack HKEY pointer.
        unsafe {
            let open = RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut key);
            if open != 0 {
                return Err(format!("failed to open Run registry key (code {open})"));
            }
            let res = if enabled {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("failed to resolve current exe: {e}"))?;
                let cmd = format!("\"{}\"\0", exe.display());
                let utf16: Vec<u16> = cmd.encode_utf16().collect();
                let byte_len = (utf16.len() * std::mem::size_of::<u16>()) as u32;
                let code = RegSetValueExW(
                    key,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    utf16.as_ptr().cast(),
                    byte_len,
                );
                if code == 0 {
                    Ok(())
                } else {
                    Err(format!("failed to write Run registry value (code {code})"))
                }
            } else {
                let code = RegDeleteValueW(key, val_name.as_ptr());
                if code == 0 || code == 2 {
                    Ok(())
                } else {
                    Err(format!("failed to delete Run registry value (code {code})"))
                }
            };
            RegCloseKey(key);
            res
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{MonitorRect, PointerSnapshot, format_macos_launch_agent_plist};
    use glam::Vec2;
    use objc2_app_kit::{
        NSApplication, NSApplicationPresentationOptions, NSEvent, NSScreen, NSView,
        NSWindowCollectionBehavior,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::path::PathBuf;
    use winit::window::Window;

    #[derive(Default)]
    pub struct PlatformPointerTracker;

    pub struct PlatformSingleInstance;

    impl PlatformSingleInstance {
        pub fn try_acquire() -> Option<Self> {
            Some(Self)
        }

        pub fn listen_for_activation(&mut self, _on_activate: Box<dyn Fn() + Send + 'static>) {}
    }

    pub fn configure_window(window: &Window) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return;
        };
        // SAFETY: `ns_view` is a valid AppKit NSView pointer on the main thread.
        unsafe {
            let ns_view: &NSView = &*(appkit.ns_view.as_ptr().cast());
            if let Some(ns_window) = ns_view.window() {
                ns_window.setOpaque(false);
                ns_window.setHasShadow(false);
                ns_window.setCollectionBehavior(
                    NSWindowCollectionBehavior::CanJoinAllSpaces
                        | NSWindowCollectionBehavior::Stationary,
                );
                ns_window.setIgnoresMouseEvents(true);
            }
        }
    }

    pub fn bring_window_to_front(_window: &Window) {}

    impl PlatformPointerTracker {
        pub fn query(&mut self, window: &Window) -> Option<PointerSnapshot> {
            let scale = window.scale_factor();
            let inner_pos = window.inner_position().ok()?;
            let logical_win_x = inner_pos.x as f64 / scale;
            let logical_win_y = inner_pos.y as f64 / scale;

            let mouse = NSEvent::mouseLocation();
            let primary_button_down = (NSEvent::pressedMouseButtons() & 1) != 0;
            let mtm = objc2::MainThreadMarker::new()?;
            let screens = NSScreen::screens(mtm);
            let primary = screens.firstObject()?;
            let primary_height = primary.frame().size.height;

            let global_top_left_y = primary_height - mouse.y;
            Some(PointerSnapshot {
                pos: Vec2::new(
                    (mouse.x - logical_win_x) as f32,
                    (global_top_left_y - logical_win_y) as f32,
                ),
                primary_button_down,
            })
        }

        pub fn is_monitor_fullscreen(
            &mut self,
            _monitor_rect: MonitorRect,
            _ignored_windows: &[&Window],
        ) -> bool {
            let Some(mtm) = objc2::MainThreadMarker::new() else {
                return false;
            };
            let app = NSApplication::sharedApplication(mtm);
            let opts = app.currentSystemPresentationOptions();
            opts.contains(NSApplicationPresentationOptions::FullScreen)
                || (opts.contains(NSApplicationPresentationOptions::HideMenuBar)
                    && opts.contains(NSApplicationPresentationOptions::HideDock))
        }
    }

    fn plist_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library")
                .join("LaunchAgents")
                .join("com.hangiee.app.plist"),
        )
    }

    pub fn is_autostart_enabled() -> bool {
        plist_path().is_some_and(|p| p.exists())
    }

    pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
        let path = plist_path().ok_or_else(|| "HOME is not set".to_string())?;
        if enabled {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create LaunchAgents dir: {e}"))?;
            }
            let exe = std::env::current_exe()
                .map_err(|e| format!("failed to resolve current exe: {e}"))?;
            let exe_str = exe
                .to_str()
                .ok_or_else(|| "executable path is not valid UTF-8".to_string())?;
            let plist = format_macos_launch_agent_plist(exe_str);
            std::fs::write(&path, plist)
                .map_err(|e| format!("failed to write LaunchAgent plist: {e}"))?;
        } else if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|e| format!("failed to remove LaunchAgent plist: {e}"))?;
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{MonitorRect, PointerSnapshot, format_linux_autostart_entry};
    use glam::Vec2;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::path::PathBuf;
    use winit::window::Window;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, KeyButMask, PropMode};
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    #[derive(Default)]
    pub struct PlatformPointerTracker {
        x11: Option<X11State>,
        x11_unavailable: bool,
    }

    pub struct PlatformSingleInstance;

    impl PlatformSingleInstance {
        pub fn try_acquire() -> Option<Self> {
            Some(Self)
        }

        pub fn listen_for_activation(&mut self, _on_activate: Box<dyn Fn() + Send + 'static>) {}
    }

    struct X11State {
        conn: RustConnection,
        root: u32,
        net_active_window: u32,
        net_wm_state: u32,
        net_wm_state_fullscreen: u32,
    }

    fn xid_from_window(window: &Window) -> Option<u32> {
        let handle = window.window_handle().ok()?;
        match handle.as_raw() {
            RawWindowHandle::Xlib(h) => u32::try_from(h.window).ok(),
            RawWindowHandle::Xcb(h) => Some(h.window.get()),
            _ => None,
        }
    }

    pub fn bring_window_to_front(_window: &Window) {}

    pub fn configure_window(window: &Window) {
        let Some(xid) = xid_from_window(window) else {
            return;
        };

        let Ok((conn, _)) = x11rb::connect(None) else {
            return;
        };
        let Ok(net_wm_state) = conn.intern_atom(false, b"_NET_WM_STATE") else {
            return;
        };
        let Ok(skip_taskbar) = conn.intern_atom(false, b"_NET_WM_STATE_SKIP_TASKBAR") else {
            return;
        };
        let Ok(skip_pager) = conn.intern_atom(false, b"_NET_WM_STATE_SKIP_PAGER") else {
            return;
        };

        if let (Ok(state), Ok(tb), Ok(pg)) = (
            net_wm_state.reply(),
            skip_taskbar.reply(),
            skip_pager.reply(),
        ) {
            let atoms = [tb.atom, pg.atom];
            let _ =
                conn.change_property32(PropMode::APPEND, xid, state.atom, AtomEnum::ATOM, &atoms);
            let _ = conn.flush();
        }
    }

    impl PlatformPointerTracker {
        fn ensure_x11(&mut self) -> Option<&X11State> {
            if self.x11_unavailable {
                return None;
            }
            if self.x11.is_none() {
                match x11rb::connect(None) {
                    Ok((conn, screen_num)) => {
                        let Some(root) = conn.setup().roots.get(screen_num).map(|s| s.root) else {
                            self.x11_unavailable = true;
                            return None;
                        };
                        let active_atom = conn
                            .intern_atom(false, b"_NET_ACTIVE_WINDOW")
                            .ok()
                            .and_then(|c| c.reply().ok())
                            .map(|r| r.atom)
                            .unwrap_or(0);
                        let state_atom = conn
                            .intern_atom(false, b"_NET_WM_STATE")
                            .ok()
                            .and_then(|c| c.reply().ok())
                            .map(|r| r.atom)
                            .unwrap_or(0);
                        let fs_atom = conn
                            .intern_atom(false, b"_NET_WM_STATE_FULLSCREEN")
                            .ok()
                            .and_then(|c| c.reply().ok())
                            .map(|r| r.atom)
                            .unwrap_or(0);
                        self.x11 = Some(X11State {
                            conn,
                            root,
                            net_active_window: active_atom,
                            net_wm_state: state_atom,
                            net_wm_state_fullscreen: fs_atom,
                        });
                    }
                    Err(_) => {
                        self.x11_unavailable = true;
                        return None;
                    }
                }
            }
            self.x11.as_ref()
        }

        pub fn query(&mut self, window: &Window) -> Option<PointerSnapshot> {
            let state = self.ensure_x11()?;
            let Ok(cookie) = state.conn.query_pointer(state.root) else {
                self.x11 = None;
                return None;
            };
            let Ok(reply) = cookie.reply() else {
                self.x11 = None;
                return None;
            };
            let inner_pos = window.inner_position().ok()?;
            let scale = window.scale_factor() as f32;
            Some(PointerSnapshot {
                pos: Vec2::new(
                    (reply.root_x as f32 - inner_pos.x as f32) / scale,
                    (reply.root_y as f32 - inner_pos.y as f32) / scale,
                ),
                primary_button_down: reply.mask.contains(KeyButMask::BUTTON1),
            })
        }

        pub fn is_monitor_fullscreen(
            &mut self,
            monitor_rect: MonitorRect,
            ignored_windows: &[&Window],
        ) -> bool {
            let Some(state) = self.ensure_x11() else {
                return false;
            };
            if state.net_active_window == 0
                || state.net_wm_state == 0
                || state.net_wm_state_fullscreen == 0
            {
                return false;
            }
            let Ok(prop_cookie) = state.conn.get_property(
                false,
                state.root,
                state.net_active_window,
                AtomEnum::WINDOW,
                0,
                1,
            ) else {
                self.x11 = None;
                return false;
            };
            let Ok(prop) = prop_cookie.reply() else {
                self.x11 = None;
                return false;
            };
            let Some(active_xid) = prop.value32().and_then(|mut it| it.next()) else {
                return false;
            };
            if active_xid == 0
                || ignored_windows
                    .iter()
                    .filter_map(|w| xid_from_window(w))
                    .any(|x| x == active_xid)
            {
                return false;
            }
            let Ok(state_cookie) = state.conn.get_property(
                false,
                active_xid,
                state.net_wm_state,
                AtomEnum::ATOM,
                0,
                32,
            ) else {
                return false;
            };
            let Ok(wm_state) = state_cookie.reply() else {
                return false;
            };
            let is_fs = wm_state
                .value32()
                .is_some_and(|mut it| it.any(|atom| atom == state.net_wm_state_fullscreen));
            if !is_fs {
                return false;
            }

            if let (Ok(geom_c), Ok(trans_c)) = (
                state.conn.get_geometry(active_xid),
                state
                    .conn
                    .translate_coordinates(active_xid, state.root, 0, 0),
            ) && let (Ok(geom), Ok(trans)) = (geom_c.reply(), trans_c.reply())
            {
                let wx = i32::from(trans.dst_x);
                let wy = i32::from(trans.dst_y);
                let wr = wx + i32::from(geom.width);
                let wb = wy + i32::from(geom.height);
                let mr = monitor_rect.x + monitor_rect.width as i32;
                let mb = monitor_rect.y + monitor_rect.height as i32;
                return wx < mr && wr > monitor_rect.x && wy < mb && wb > monitor_rect.y;
            }
            true
        }
    }

    fn desktop_file_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("autostart").join("hangiee.desktop"))
    }

    pub fn is_autostart_enabled() -> bool {
        desktop_file_path().is_some_and(|p| p.exists())
    }

    pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
        let path = desktop_file_path().ok_or_else(|| "HOME/XDG_CONFIG_HOME not set".to_string())?;
        if enabled {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create autostart dir: {e}"))?;
            }
            let exe = std::env::current_exe()
                .map_err(|e| format!("failed to resolve current exe: {e}"))?;
            let exe_str = exe
                .to_str()
                .ok_or_else(|| "executable path is not valid UTF-8".to_string())?;
            let desktop = format_linux_autostart_entry(exe_str);
            std::fs::write(&path, desktop)
                .map_err(|e| format!("failed to write autostart desktop entry: {e}"))?;
        } else if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|e| format!("failed to remove autostart desktop entry: {e}"))?;
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod platform {
    use super::{MonitorRect, PointerSnapshot};
    use winit::window::Window;

    #[derive(Default)]
    pub struct PlatformPointerTracker;

    pub struct PlatformSingleInstance;

    impl PlatformSingleInstance {
        pub fn try_acquire() -> Option<Self> {
            Some(Self)
        }

        pub fn listen_for_activation(&mut self, _on_activate: Box<dyn Fn() + Send + 'static>) {}
    }

    pub fn configure_window(_window: &Window) {}

    pub fn bring_window_to_front(_window: &Window) {}

    impl PlatformPointerTracker {
        pub fn query(&mut self, _window: &Window) -> Option<PointerSnapshot> {
            None
        }

        pub fn is_monitor_fullscreen(
            &mut self,
            _monitor_rect: MonitorRect,
            _ignored_windows: &[&Window],
        ) -> bool {
            false
        }
    }

    pub fn is_autostart_enabled() -> bool {
        false
    }

    pub fn set_autostart_enabled(_enabled: bool) -> Result<(), String> {
        Err("autostart not supported on this platform".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_attributes_build_without_panicking() {
        let attrs = overlay_window_attributes(
            "Hangiee Test",
            PhysicalPosition::new(0, 0),
            PhysicalSize::new(800, 600),
        );
        let _ = attrs;
    }

    #[test]
    fn autostart_formatters_emit_expected_fields_and_escape_specials() {
        let plist = format_macos_launch_agent_plist("/Applications/Hangiee & Co/charm-app");
        assert!(plist.contains("com.hangiee.app"));
        assert!(plist.contains("&amp;"));

        let desktop = format_linux_autostart_entry("/opt/100%/hangiee\\bin");
        assert!(desktop.contains("Exec=\"/opt/100%%/hangiee\\\\bin\""));
        assert!(desktop.contains("X-GNOME-Autostart-enabled=true"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn single_instance_blocks_second_acquire_and_releases_on_drop() {
        let mutex_name = "Local\\HangieeUnitTestMutex\0";
        let event_name = "Local\\HangieeUnitTestEvent\0";
        let guard =
            platform::PlatformSingleInstance::try_acquire_with_names(mutex_name, event_name);
        assert!(guard.is_some());
        assert!(
            platform::PlatformSingleInstance::try_acquire_with_names(mutex_name, event_name)
                .is_none()
        );
        drop(guard);
        assert!(
            platform::PlatformSingleInstance::try_acquire_with_names(mutex_name, event_name)
                .is_some()
        );
    }
}

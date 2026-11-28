//! Cross-platform transparent always-on-top overlay window helpers and cached global cursor queries.

use glam::Vec2;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::window::{Window, WindowAttributes, WindowLevel};

/// Snapshot of the OS pointer position and primary button state relative to the overlay window.
#[derive(Debug, Clone, Copy)]
pub struct PointerSnapshot {
    /// Cursor position in **logical window coordinates** relative to the client top-left.
    pub pos: Vec2,
    /// `true` if the OS reports the primary (left) mouse button is currently held down.
    pub left_button_down: bool,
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

/// Applies any post-creation OS-specific overlay tweaks (tool window flags, taskbar/pager skip,
/// multi-space visibility).
pub fn configure_overlay_window(window: &Window) {
    window.set_window_level(WindowLevel::AlwaysOnTop);
    platform::configure_window(window);
}

/// Persistent OS pointer tracker that caches display connections (e.g., X11 socket) across frames.
#[derive(Default)]
pub struct PointerTracker {
    inner: platform::PlatformPointerTracker,
}

impl PointerTracker {
    /// Creates a new pointer tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Queries the global pointer position in logical window coordinates and left-button state.
    ///
    /// Returns `None` if global pointer polling is unavailable (for example, on pure Wayland
    /// without XWayland `DISPLAY`).
    pub fn query(&mut self, window: &Window) -> Option<PointerSnapshot> {
        self.inner.query(window)
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::PointerSnapshot;
    use glam::Vec2;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };
    use winit::window::Window;

    #[derive(Default)]
    pub struct PlatformPointerTracker;

    fn hwnd_from_window(window: &Window) -> Option<HWND> {
        let handle = window.window_handle().ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
            _ => None,
        }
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

    impl PlatformPointerTracker {
        pub fn query(&mut self, window: &Window) -> Option<PointerSnapshot> {
            let hwnd = hwnd_from_window(window)?;
            let mut pt = POINT { x: 0, y: 0 };
            // SAFETY: `pt` is a valid stack POINT and `hwnd` belongs to `window`.
            let ok = unsafe { GetCursorPos(&mut pt) != 0 && ScreenToClient(hwnd, &mut pt) != 0 };
            if !ok {
                return None;
            }
            // SAFETY: `VK_LBUTTON` is a standard virtual-key code.
            let left_button_down = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) < 0 };
            let scale = window.scale_factor() as f32;
            Some(PointerSnapshot {
                pos: Vec2::new(pt.x as f32 / scale, pt.y as f32 / scale),
                left_button_down,
            })
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::PointerSnapshot;
    use glam::Vec2;
    use objc2_app_kit::{NSEvent, NSScreen, NSView, NSWindowCollectionBehavior};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    #[derive(Default)]
    pub struct PlatformPointerTracker;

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

    impl PlatformPointerTracker {
        pub fn query(&mut self, window: &Window) -> Option<PointerSnapshot> {
            let scale = window.scale_factor();
            let inner_pos = window.inner_position().ok()?;
            let logical_win_x = inner_pos.x as f64 / scale;
            let logical_win_y = inner_pos.y as f64 / scale;

            // Cocoa mouseLocation uses bottom-left origin on the primary screen.
            let mouse = NSEvent::mouseLocation();
            let left_button_down = (NSEvent::pressedMouseButtons() & 1) != 0;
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
                left_button_down,
            })
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::PointerSnapshot;
    use glam::Vec2;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, KeyButMask, PropMode};
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    #[derive(Default)]
    pub struct PlatformPointerTracker {
        x11: Option<(RustConnection, u32)>,
        x11_unavailable: bool,
    }

    pub fn configure_window(window: &Window) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let x11_win = match handle.as_raw() {
            RawWindowHandle::Xlib(h) => u32::try_from(h.window).ok(),
            RawWindowHandle::Xcb(h) => Some(h.window.get()),
            _ => None,
        };
        let Some(xid) = x11_win else {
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
        pub fn query(&mut self, window: &Window) -> Option<PointerSnapshot> {
            if self.x11_unavailable {
                return None;
            }
            if self.x11.is_none() {
                match x11rb::connect(None) {
                    Ok((conn, screen_num)) => {
                        if let Some(root) = conn.setup().roots.get(screen_num).map(|s| s.root) {
                            self.x11 = Some((conn, root));
                        } else {
                            self.x11_unavailable = true;
                            return None;
                        }
                    }
                    Err(_) => {
                        // Pure Wayland (no DISPLAY) or unreachable X server; avoid hammering sockets.
                        self.x11_unavailable = true;
                        return None;
                    }
                }
            }

            let (conn, root) = self.x11.as_ref()?;
            let Ok(cookie) = conn.query_pointer(*root) else {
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
                left_button_down: reply.mask.contains(KeyButMask::BUTTON1),
            })
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod platform {
    use super::PointerSnapshot;
    use winit::window::Window;

    #[derive(Default)]
    pub struct PlatformPointerTracker;

    pub fn configure_window(_window: &Window) {}

    impl PlatformPointerTracker {
        pub fn query(&mut self, _window: &Window) -> Option<PointerSnapshot> {
            None
        }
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
}

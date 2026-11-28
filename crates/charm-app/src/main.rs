//! Hangiee desktop overlay entry point: transparent overlay, click-through hit testing,
//! Idle Sleep (0 FPS when settled), system tray controls, and on-demand Customizer Studio.

use charm_physics::{CharmPhysics, GrabTarget, PhysicsConfig};
use charm_platform::{
    OverlayClickThrough, PointerTracker, configure_overlay_window, overlay_window_attributes,
};
use charm_render::{CharmAppearance, CharmHitMask, CharmRenderer};
use charm_studio::StudioWindow;
use glam::Vec2;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

const ANCHOR_EDGE_MARGIN: f32 = 24.0;
const ACTIVE_FRAME_INTERVAL: Duration = Duration::from_millis(16);
const IDLE_HOVER_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug)]
enum AppEvent {
    TrayMenu(MenuEvent),
    WakeStudio,
}

struct TrayState {
    _tray: TrayIcon,
    studio_id: MenuId,
    pause_item: MenuItem,
    pause_id: MenuId,
    reload_id: MenuId,
    quit_id: MenuId,
}

struct HangieeApp {
    proxy: EventLoopProxy<AppEvent>,
    window: Option<Arc<Window>>,
    renderer: Option<CharmRenderer>,
    appearance: CharmAppearance,
    hit_mask: CharmHitMask,
    physics: CharmPhysics,
    click_through: OverlayClickThrough,
    pointer_tracker: PointerTracker,
    studio: Option<StudioWindow>,
    tray: Option<TrayState>,
    paused: bool,
    last_tick: Instant,
    last_cursor: Option<Vec2>,
    last_cursor_time: Instant,
    cursor_updated_this_frame: bool,
    needs_initial_draw: bool,
}

impl HangieeApp {
    fn new(proxy: EventLoopProxy<AppEvent>) -> Self {
        let appearance = CharmAppearance::default();
        let hit_mask = CharmHitMask::from_appearance(&appearance);
        let physics = CharmPhysics::new(PhysicsConfig {
            link_count: appearance.chain_links,
            charm_hook_offset: appearance.charm_hook_offset(),
            ..Default::default()
        });

        Self {
            proxy,
            window: None,
            renderer: None,
            appearance,
            hit_mask,
            physics,
            click_through: OverlayClickThrough::new(),
            pointer_tracker: PointerTracker::new(),
            studio: None,
            tray: None,
            paused: false,
            last_tick: Instant::now(),
            last_cursor: None,
            last_cursor_time: Instant::now(),
            cursor_updated_this_frame: false,
            needs_initial_draw: true,
        }
    }

    fn init_tray(&mut self) {
        if self.tray.is_some() {
            return;
        }
        let menu = Menu::new();
        let studio_item = MenuItem::new("Open Studio...", true, None);
        let pause_item = MenuItem::new("Pause", true, None);
        let reload_item = MenuItem::new("Reload", true, None);
        let quit_item = MenuItem::new("Quit", true, None);
        let studio_id = studio_item.id().clone();
        let pause_id = pause_item.id().clone();
        let reload_id = reload_item.id().clone();
        let quit_id = quit_item.id().clone();

        if let Err(err) = menu.append_items(&[
            &studio_item,
            &PredefinedMenuItem::separator(),
            &pause_item,
            &reload_item,
            &PredefinedMenuItem::separator(),
            &quit_item,
        ]) {
            log::warn!("failed to build tray menu: {err}");
            return;
        }

        let icon = build_tray_icon();
        match TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Hangiee — Desktop Charm")
            .with_icon(icon)
            .build()
        {
            Ok(tray) => {
                let proxy = self.proxy.clone();
                MenuEvent::set_event_handler(Some(Arc::new(move |event| {
                    let _ = proxy.send_event(AppEvent::TrayMenu(event));
                })));
                self.tray = Some(TrayState {
                    _tray: tray,
                    studio_id,
                    pause_item,
                    pause_id,
                    reload_id,
                    quit_id,
                });
            }
            Err(err) => {
                log::warn!("failed to create system tray icon: {err}");
            }
        }
    }

    fn open_studio(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(studio) = &self.studio {
            studio.bring_to_front();
            return;
        }
        let proxy = self.proxy.clone();
        let wake_cb = Arc::new(move || {
            let _ = proxy.send_event(AppEvent::WakeStudio);
        });
        match StudioWindow::open(event_loop, &self.appearance, wake_cb) {
            Ok(studio) => {
                self.studio = Some(studio);
            }
            Err(err) => {
                log::error!("failed to open Customization Studio: {err}");
            }
        }
    }

    fn sync_overlay_after_studio_edit(&mut self, textures_changed: bool) {
        if textures_changed && let Some(renderer) = &mut self.renderer {
            renderer.sync_textures(&self.appearance);
        }
        self.hit_mask = CharmHitMask::from_appearance(&self.appearance);
        self.physics.set_link_count(self.appearance.chain_links);
        self.physics
            .set_charm_hook_offset(self.appearance.charm_hook_offset());
        self.needs_initial_draw = true;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn process_cursor_sample(&mut self, logical: Vec2) {
        let now = Instant::now();
        let dt = (now - self.last_cursor_time)
            .as_secs_f32()
            .max(1.0 / 1000.0);
        self.last_cursor_time = now;

        if self.physics.is_grabbed() {
            self.physics.move_grab(logical, dt);
            if let Some(window) = &self.window {
                self.click_through.set_hittest(window, true);
            }
        } else if !self.paused {
            if let Some(window) = &self.window {
                let hittest = self.hit_mask.hit_test(logical, &self.physics);
                self.click_through.set_hittest(window, hittest);
            }
            if let Some(prev) = self.last_cursor {
                self.physics.apply_breeze(logical, logical - prev, dt);
            }
        }
        self.last_cursor = Some(logical);
    }

    fn update_pointer_from_os(&mut self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let Some(snapshot) = self.pointer_tracker.query(window) else {
            return;
        };

        // Never leave a grab stuck if the button was released over another window or monitor.
        if self.physics.is_grabbed() && !snapshot.left_button_down {
            self.physics.end_grab();
            self.needs_initial_draw = true;
        }

        // Skip duplicate cursor update if CursorMoved already processed this frame's sample.
        if self.cursor_updated_this_frame {
            return;
        }

        self.process_cursor_sample(snapshot.pos);
    }

    fn handle_viewport_change(&mut self, width: u32, height: u32, scale: f32) {
        if width == 0 || height == 0 {
            return;
        }
        if let Some(renderer) = &mut self.renderer {
            renderer.resize(width, height, scale);
        }
        self.update_anchor_bounds(width, scale);
        self.needs_initial_draw = true;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn update_anchor_bounds(&mut self, width: u32, scale: f32) {
        let logical_w = width as f32 / scale.max(0.5);
        let max_x = (logical_w - ANCHOR_EDGE_MARGIN).max(ANCHOR_EDGE_MARGIN);
        self.physics.set_anchor_x_bounds(ANCHOR_EDGE_MARGIN, max_x);
    }

    fn handle_tray_menu(&mut self, event: MenuEvent, event_loop: &ActiveEventLoop) {
        let Some(tray) = &self.tray else {
            return;
        };
        if event.id == tray.quit_id {
            self.studio = None;
            event_loop.exit();
        } else if event.id == tray.studio_id {
            self.open_studio(event_loop);
        } else if event.id == tray.pause_id {
            self.paused = !self.paused;
            tray.pause_item
                .set_text(if self.paused { "Resume" } else { "Pause" });
            self.last_cursor = None;
            self.last_cursor_time = Instant::now();
            if self.physics.is_grabbed() {
                self.physics.end_grab();
            }
            if let Some(window) = &self.window {
                window.set_visible(!self.paused);
                if self.paused {
                    self.click_through.set_hittest(window, false);
                } else {
                    self.physics.wake();
                    self.last_tick = Instant::now();
                    self.needs_initial_draw = true;
                    window.request_redraw();
                }
            }
        } else if event.id == tray.reload_id {
            self.paused = false;
            tray.pause_item.set_text("Pause");
            self.last_cursor = None;
            self.last_cursor_time = Instant::now();
            self.physics.reset();
            self.last_tick = Instant::now();
            self.needs_initial_draw = true;
            if let Some(window) = &self.window {
                window.set_visible(true);
                window.request_redraw();
            }
        }
    }
}

impl ApplicationHandler<AppEvent> for HangieeApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.init_tray();
        if self.window.is_some() {
            return;
        }

        let monitor = event_loop
            .primary_monitor()
            .or_else(|| event_loop.available_monitors().next());
        let (pos, size, scale) = match monitor {
            Some(m) => (m.position(), m.size(), m.scale_factor()),
            None => (
                PhysicalPosition::new(0, 0),
                PhysicalSize::new(1280, 720),
                1.0,
            ),
        };

        let logical_w = size.width as f32 / scale as f32;
        self.update_anchor_bounds(size.width, scale as f32);
        self.physics.set_anchor(Vec2::new(logical_w * 0.5, 0.0));
        self.physics.reset();

        let attrs = overlay_window_attributes("Hangiee", pos, size);
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create overlay window"),
        );
        configure_overlay_window(&window);
        self.click_through.set_hittest(&window, false);

        match CharmRenderer::new(window.clone(), &self.appearance) {
            Ok(renderer) => {
                self.renderer = Some(renderer);
            }
            Err(err) => {
                log::error!("failed to initialize GPU renderer: {err}");
                event_loop.exit();
                return;
            }
        }

        window.request_redraw();
        self.window = Some(window);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::TrayMenu(menu_event) => self.handle_tray_menu(menu_event, event_loop),
            AppEvent::WakeStudio => {
                if let Some(studio) = &self.studio {
                    studio.request_redraw();
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if self
            .studio
            .as_ref()
            .is_some_and(|s| s.window_id() == window_id)
        {
            let outcome = self
                .studio
                .as_mut()
                .expect("studio verified present")
                .handle_event(&event, &mut self.appearance);
            if outcome.appearance_changed || outcome.textures_changed {
                self.sync_overlay_after_studio_edit(outcome.textures_changed);
            }
            if outcome.should_close {
                // Unload egui and GPU resources completely when the Studio window closes.
                self.studio = None;
            }
            return;
        }

        if !self.window.as_ref().is_some_and(|w| w.id() == window_id) {
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                self.studio = None;
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                if let Some(scale) = self.window.as_ref().map(|w| w.scale_factor() as f32) {
                    self.handle_viewport_change(new_size.width, new_size.height, scale);
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
                    self.handle_viewport_change(size.width, size.height, scale_factor as f32);
                }
            }
            WindowEvent::Focused(false) if self.physics.is_grabbed() => {
                if let Some(window) = &self.window
                    && self
                        .pointer_tracker
                        .query(window)
                        .is_some_and(|s| !s.left_button_down)
                {
                    self.physics.end_grab();
                    window.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(window) = &self.window {
                    let scale = window.scale_factor() as f32;
                    let logical = Vec2::new(position.x as f32 / scale, position.y as f32 / scale);
                    self.cursor_updated_this_frame = true;
                    self.process_cursor_sample(logical);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } if !self.paused => {
                let cursor = self.last_cursor.or_else(|| {
                    self.window
                        .as_ref()
                        .and_then(|w| self.pointer_tracker.query(w).map(|s| s.pos))
                });
                if let Some(pos) = cursor
                    && self.hit_mask.hit_test(pos, &self.physics)
                {
                    self.open_studio(event_loop);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed if !self.paused => {
                    let cursor = self.last_cursor.or_else(|| {
                        self.window
                            .as_ref()
                            .and_then(|w| self.pointer_tracker.query(w).map(|s| s.pos))
                    });
                    if let Some(pos) = cursor {
                        if self.hit_mask.hit_test_anchor(pos, &self.physics) {
                            self.physics.begin_grab(pos, GrabTarget::Anchor);
                        } else if self.hit_mask.hit_test(pos, &self.physics) {
                            self.physics.begin_grab(pos, GrabTarget::Charm);
                        }
                        if let Some(window) = &self.window
                            && self.physics.is_grabbed()
                        {
                            self.click_through.set_hittest(window, true);
                            window.request_redraw();
                        }
                    }
                }
                ElementState::Released if self.physics.is_grabbed() => {
                    self.physics.end_grab();
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
                _ => {}
            },
            WindowEvent::RedrawRequested => {
                if self.paused {
                    return;
                }
                if let Some(renderer) = &mut self.renderer
                    && renderer.render(&self.physics, &self.appearance)
                {
                    self.needs_initial_draw = false;
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let mut studio_outcome = charm_studio::StudioOutcome::default();
        if let Some(studio) = &mut self.studio {
            studio_outcome = studio.poll_background(&mut self.appearance);
        }
        if studio_outcome.appearance_changed || studio_outcome.textures_changed {
            self.sync_overlay_after_studio_edit(studio_outcome.textures_changed);
        }
        let studio_deadline = self.studio.as_ref().and_then(|s| s.next_repaint_deadline());

        if self.paused {
            self.cursor_updated_this_frame = false;
            match studio_deadline {
                Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
                None => event_loop.set_control_flow(ControlFlow::Wait),
            }
            return;
        }

        self.update_pointer_from_os();
        self.cursor_updated_this_frame = false;

        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32();
        self.last_tick = now;

        let active = self.physics.step(dt);
        let overlay_deadline = if active || self.needs_initial_draw {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            now + ACTIVE_FRAME_INTERVAL
        } else {
            // Idle Sleep: 0 FPS GPU rendering; only lightly poll global cursor for hover/breeze wakeups.
            now + IDLE_HOVER_POLL_INTERVAL
        };

        let next_wake = match studio_deadline {
            Some(sd) => sd.min(overlay_deadline),
            None => overlay_deadline,
        };
        event_loop.set_control_flow(ControlFlow::WaitUntil(next_wake));
    }
}

fn build_tray_icon() -> Icon {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let center = Vec2::new(size as f32 * 0.5, size as f32 * 0.5);

    for y in 0..size {
        for x in 0..size {
            let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5).distance(center);
            let idx = ((y * size + x) * 4) as usize;
            if d < 13.5 {
                let px = if d > 11.0 {
                    [242, 196, 84, 255]
                } else if d > 7.0 {
                    [23, 64, 158, 255]
                } else if d > 4.0 {
                    [248, 250, 255, 255]
                } else {
                    [16, 20, 36, 255]
                };
                rgba[idx..idx + 4].copy_from_slice(&px);
            }
        }
    }
    Icon::from_rgba(rgba, size, size).expect("valid 32x32 RGBA tray icon")
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let mut builder = EventLoop::<AppEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activation_policy(ActivationPolicy::Accessory);
    }

    let event_loop = builder.build().expect("failed to build winit event loop");
    let proxy = event_loop.create_proxy();
    let mut app = HangieeApp::new(proxy);
    if let Err(err) = event_loop.run_app(&mut app) {
        log::error!("event loop exited with error: {err}");
    }
}

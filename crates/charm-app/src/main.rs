#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Hangiee desktop overlay entry point: multi-charm overlays across monitors,
//! saved profiles (`profiles.json`), per-monitor fullscreen auto-hide, optional clink SFX,
//! Launch-on-Startup, Idle Sleep (0 FPS), and on-demand Customizer Studio.

mod sfx;

use charm_packs::{
    CharmProfileEntry, LoadedCharmPack, ModuleCommand, ModuleRegistry, ProfilesStore, TriggerEvent,
    discover_packs_in_dir, install_pack_into_dir, load_pack, save_charm_to_library_dir,
    user_packs_dir,
};
use charm_physics::{AnchorMode, CharmPhysics, GrabTarget, PhysicsConfig};
use charm_platform::{
    MonitorRect, OverlayClickThrough, PointerTracker, SingleInstanceGuard, bring_window_to_front,
    configure_overlay_window, is_autostart_enabled, overlay_window_attributes,
    set_autostart_enabled,
};
use charm_render::{
    ChainStyle, CharmAppearance, CharmHitMask, CharmRenderer, ClaspStyle, FrameStatus,
    generate_starter_evil_eye_charm, suggest_anchor_point,
};
use charm_studio::{
    ImportTarget, StudioCharmSummary, StudioCommand, StudioOutcome, StudioPackSummary,
    StudioProfileSummary, StudioWindow, StudioWorkspaceState, app_logo_rgba, load_png_rgba,
};
use glam::Vec2;
use sfx::ClinkAudio;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{
    CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

const ANCHOR_EDGE_MARGIN: f32 = 24.0;
const ACTIVE_FRAME_INTERVAL: Duration = Duration::from_micros(8333);
const IDLE_HOVER_POLL_INTERVAL: Duration = Duration::from_millis(33);
const FULLSCREEN_POLL_INTERVAL: Duration = Duration::from_millis(400);
const SFX_COOLDOWN: Duration = Duration::from_millis(380);
const PROFILE_SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

#[derive(Debug)]
enum AppEvent {
    TrayMenu(MenuEvent),
    WakeStudio,
    ActivateExisting,
}

#[derive(Debug, Clone)]
struct MonitorInfo {
    name: String,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    scale_factor: f32,
}

impl MonitorInfo {
    fn logical_size(&self) -> Vec2 {
        Vec2::new(
            self.size.width as f32 / self.scale_factor.max(0.5),
            self.size.height as f32 / self.scale_factor.max(0.5),
        )
    }

    fn rect(&self) -> MonitorRect {
        MonitorRect {
            x: self.position.x,
            y: self.position.y,
            width: self.size.width,
            height: self.size.height,
        }
    }
}

struct CharmRuntime {
    runtime_id: u64,
    entry_id: String,
    name: String,
    configured_monitor_index: usize,
    configured_anchor: [f32; 2],
    monitor_index: usize,
    charm_image_path: Option<PathBuf>,
    custom_segment_path: Option<PathBuf>,
    custom_clasp_path: Option<PathBuf>,
    appearance: CharmAppearance,
    hit_mask: CharmHitMask,
    physics: CharmPhysics,
    sfx_enabled: bool,
    last_clink: Instant,
    was_grabbed: bool,
    was_settled: bool,
}

struct MonitorOverlay {
    window: Arc<Window>,
    renderer: CharmRenderer,
    click_through: OverlayClickThrough,
    fullscreen_hidden: bool,
    last_cursor: Option<Vec2>,
    last_cursor_time: Instant,
    cursor_updated_this_frame: bool,
    needs_draw: bool,
    awaiting_redraw: bool,
    surface_retry_count: u8,
}

impl MonitorOverlay {
    fn request_redraw(&mut self) {
        if !self.awaiting_redraw {
            self.awaiting_redraw = true;
            self.window.request_redraw();
        }
    }
}

struct TrayState {
    tray: TrayIcon,
    _menu: Menu,
    studio_id: MenuId,
    pause_item: MenuItem,
    pause_id: MenuId,
    reload_id: MenuId,
    fullscreen_item: CheckMenuItem,
    fullscreen_id: MenuId,
    autostart_item: CheckMenuItem,
    autostart_id: MenuId,
    quit_id: MenuId,
    profile_items: Vec<(String, CheckMenuItem)>,
    profile_ids: HashMap<MenuId, String>,
}

struct HangieeApp {
    proxy: EventLoopProxy<AppEvent>,
    monitors: Vec<MonitorInfo>,
    overlays: BTreeMap<usize, MonitorOverlay>,
    charms: Vec<CharmRuntime>,
    next_runtime_id: u64,
    selected_charm: usize,
    store: ProfilesStore,
    profiles_path: Option<PathBuf>,
    pointer_tracker: PointerTracker,
    studio: Option<StudioWindow>,
    tray: Option<TrayState>,
    audio: ClinkAudio,
    paused: bool,
    available_packs: Vec<StudioPackSummary>,
    modules: ModuleRegistry,
    last_fullscreen_check: Instant,
    last_tick: Instant,
    next_overlay_frame: Instant,
    studio_wake_pending: bool,
    profile_dirty_since: Option<Instant>,
}

impl HangieeApp {
    fn new(proxy: EventLoopProxy<AppEvent>) -> Self {
        let profiles_path = ProfilesStore::default_path();
        let store = profiles_path
            .as_deref()
            .map(ProfilesStore::load_from_path)
            .unwrap_or_default();

        Self {
            proxy,
            monitors: Vec::new(),
            overlays: BTreeMap::new(),
            charms: Vec::new(),
            next_runtime_id: 1,
            selected_charm: 0,
            store,
            profiles_path,
            pointer_tracker: PointerTracker::new(),
            studio: None,
            tray: None,
            audio: ClinkAudio::new(),
            paused: false,
            available_packs: discover_all_packs(),
            modules: ModuleRegistry::new(),
            last_fullscreen_check: Instant::now() - FULLSCREEN_POLL_INTERVAL,
            last_tick: Instant::now(),
            next_overlay_frame: Instant::now(),
            studio_wake_pending: false,
            profile_dirty_since: None,
        }
    }

    fn mark_profile_dirty(&mut self) {
        if self.profile_dirty_since.is_none() {
            self.profile_dirty_since = Some(Instant::now());
        }
    }

    fn alloc_runtime_id(&mut self) -> u64 {
        let id = self.next_runtime_id;
        self.next_runtime_id += 1;
        id
    }

    fn next_charm_entry_id(&self) -> String {
        let mut idx = self.charms.len() + 1;
        loop {
            let candidate = format!("charm-{idx}");
            if !self.charms.iter().any(|c| c.entry_id == candidate) {
                return candidate;
            }
            idx += 1;
        }
    }

    fn refresh_monitors(&mut self, event_loop: &ActiveEventLoop) {
        let collected: Vec<MonitorInfo> = event_loop
            .available_monitors()
            .enumerate()
            .map(|(i, m)| MonitorInfo {
                name: m.name().unwrap_or_else(|| format!("Monitor {}", i + 1)),
                position: m.position(),
                size: m.size(),
                scale_factor: m.scale_factor() as f32,
            })
            .collect();

        self.monitors = if collected.is_empty() {
            vec![MonitorInfo {
                name: "Primary Monitor".to_string(),
                position: PhysicalPosition::new(0, 0),
                size: PhysicalSize::new(1280, 720),
                scale_factor: 1.0,
            }]
        } else {
            collected
        };

        // Re-map active monitor indices cleanly if monitor topology changed.
        let mon_count = self.monitors.len();
        for c in &mut self.charms {
            c.monitor_index = c.configured_monitor_index.min(mon_count - 1);
            let mon_logical = self.monitors[c.monitor_index].logical_size();
            c.physics.set_anchor_bounds(
                Vec2::new(ANCHOR_EDGE_MARGIN, 0.0),
                Vec2::new(
                    (mon_logical.x - ANCHOR_EDGE_MARGIN).max(ANCHOR_EDGE_MARGIN),
                    (mon_logical.y - 40.0).max(40.0),
                ),
            );
        }
    }

    fn load_charms_from_active_profile(&mut self) {
        let mon_count = self.monitors.len().max(1);
        let entries = self.store.active_profile().charms.clone();
        self.charms.clear();

        for entry in entries {
            let monitor_index = entry.monitor_index.min(mon_count - 1);
            let mon_logical = self.monitors[monitor_index].logical_size();
            let runtime = self.build_charm_runtime(&entry, monitor_index, mon_logical);
            self.charms.push(runtime);
        }
        self.selected_charm = self.selected_charm.min(self.charms.len().saturating_sub(1));
        self.sync_audio_usage();
    }

    fn build_charm_runtime(
        &mut self,
        entry: &CharmProfileEntry,
        monitor_index: usize,
        mon_logical: Vec2,
    ) -> CharmRuntime {
        let charm_image = entry
            .charm_image_path
            .as_deref()
            .and_then(|p| load_png_rgba(p, 4096).ok())
            .map(Arc::new)
            .unwrap_or_else(|| Arc::new(generate_starter_evil_eye_charm()));
        let custom_segment_image = entry
            .custom_segment_path
            .as_deref()
            .and_then(|p| load_png_rgba(p, 4096).ok())
            .map(Arc::new);
        let custom_clasp_image = entry
            .custom_clasp_path
            .as_deref()
            .and_then(|p| load_png_rgba(p, 4096).ok())
            .map(Arc::new);

        let appearance = CharmAppearance {
            charm_image,
            anchor_point: Vec2::new(entry.anchor_point[0], entry.anchor_point[1]),
            scale: entry.scale,
            drop_shadow: entry.drop_shadow,
            sheen: entry.sheen,
            chain_style: entry.chain_style,
            chain_links: entry.chain_links,
            chain_length_scale: entry.chain_length_scale,
            chain_thickness: entry.chain_thickness,
            chain_color: entry.chain_color,
            clasp_style: entry.clasp_style,
            custom_segment_image,
            tint_custom_segment: entry.tint_custom_segment,
            custom_clasp_image,
            tint_custom_clasp: entry.tint_custom_clasp,
            clasp_anchor_point: Vec2::new(entry.clasp_anchor_point[0], entry.clasp_anchor_point[1]),
        };
        let hit_mask = CharmHitMask::from_appearance(&appearance);

        let min_bounds = Vec2::new(ANCHOR_EDGE_MARGIN, 0.0);
        let max_bounds = Vec2::new(
            (mon_logical.x - ANCHOR_EDGE_MARGIN).max(ANCHOR_EDGE_MARGIN),
            (mon_logical.y - 40.0).max(40.0),
        );

        let mut physics = CharmPhysics::new(PhysicsConfig {
            anchor: Vec2::new(entry.anchor[0], entry.anchor[1]),
            anchor_mode: entry.anchor_mode,
            anchor_x_bounds: Some((min_bounds.x, max_bounds.x)),
            anchor_y_bounds: Some((min_bounds.y, max_bounds.y)),
            link_count: appearance.chain_links,
            link_length: appearance.effective_link_length(),
            charm_hook_offset: appearance.charm_hook_offset(),
            charm_mass: entry.mass,
            damping: entry.damping,
            breeze_sensitivity: entry.breeze_sensitivity,
            max_swing_deg: entry.max_swing_deg,
            ..Default::default()
        });
        physics.reset();

        CharmRuntime {
            runtime_id: self.alloc_runtime_id(),
            entry_id: entry.id.clone(),
            name: entry.name.clone(),
            configured_monitor_index: entry.monitor_index,
            configured_anchor: entry.anchor,
            monitor_index,
            charm_image_path: entry.charm_image_path.clone(),
            custom_segment_path: entry.custom_segment_path.clone(),
            custom_clasp_path: entry.custom_clasp_path.clone(),
            appearance,
            hit_mask,
            physics,
            sfx_enabled: entry.sfx_enabled,
            last_clink: Instant::now() - SFX_COOLDOWN,
            was_grabbed: false,
            was_settled: false,
        }
    }

    fn sync_audio_usage(&mut self) {
        let any_sfx = self.charms.iter().any(|c| c.sfx_enabled);
        self.audio.release_if_unused(any_sfx);
    }

    fn sync_active_profile_and_save(&mut self) {
        let mon_count = self.monitors.len();
        let entries: Vec<CharmProfileEntry> = self
            .charms
            .iter_mut()
            .map(|c| {
                // Preserve disconnected monitor assignments and coordinates when a secondary display is unplugged.
                let (saved_mon, saved_anchor) = if c.configured_monitor_index < mon_count {
                    let a = [c.physics.anchor().x, c.physics.anchor().y];
                    c.configured_anchor = a;
                    (c.monitor_index, a)
                } else {
                    (c.configured_monitor_index, c.configured_anchor)
                };

                CharmProfileEntry {
                    id: c.entry_id.clone(),
                    name: c.name.clone(),
                    monitor_index: saved_mon,
                    anchor_mode: c.physics.anchor_mode(),
                    anchor: saved_anchor,
                    charm_image_path: c.charm_image_path.clone(),
                    anchor_point: [c.appearance.anchor_point.x, c.appearance.anchor_point.y],
                    scale: c.appearance.scale,
                    drop_shadow: c.appearance.drop_shadow,
                    sheen: c.appearance.sheen,
                    chain_style: c.appearance.chain_style,
                    chain_links: c.appearance.chain_links,
                    chain_length_scale: c.appearance.chain_length_scale,
                    chain_thickness: c.appearance.chain_thickness,
                    chain_color: c.appearance.chain_color,
                    clasp_style: c.appearance.clasp_style,
                    custom_segment_path: c.custom_segment_path.clone(),
                    tint_custom_segment: c.appearance.tint_custom_segment,
                    custom_clasp_path: c.custom_clasp_path.clone(),
                    tint_custom_clasp: c.appearance.tint_custom_clasp,
                    clasp_anchor_point: [
                        c.appearance.clasp_anchor_point.x,
                        c.appearance.clasp_anchor_point.y,
                    ],
                    sfx_enabled: c.sfx_enabled,
                    mass: c.physics.config().charm_mass,
                    damping: c.physics.config().damping,
                    breeze_sensitivity: c.physics.config().breeze_sensitivity,
                    max_swing_deg: c.physics.config().max_swing_deg,
                }
            })
            .collect();
        self.store.active_profile_mut().charms = entries;
        self.profile_dirty_since = None;
        if let Some(path) = &self.profiles_path
            && let Err(err) = self.store.save_to_path(path)
        {
            log::warn!("failed to persist profiles.json: {err}");
        }
    }

    fn reconcile_monitor_overlays(&mut self, event_loop: &ActiveEventLoop) {
        let mon_count = self.monitors.len();
        self.overlays.retain(|&idx, _| idx < mon_count);
        let mut shared_gpu = self
            .overlays
            .values()
            .next()
            .map(|o| o.renderer.gpu_context());

        for mon_idx in 0..mon_count {
            let mut newly_created = false;
            if !self.overlays.contains_key(&mon_idx) {
                let mon = &self.monitors[mon_idx];
                let attrs = overlay_window_attributes(
                    &format!("Hangiee Overlay {}", mon_idx + 1),
                    mon.position,
                    mon.size,
                );
                let window = match event_loop.create_window(attrs) {
                    Ok(w) => Arc::new(w),
                    Err(err) => {
                        log::error!("failed to create overlay for monitor {mon_idx}: {err}");
                        continue;
                    }
                };
                configure_overlay_window(&window);
                let mut click_through = OverlayClickThrough::new();
                click_through.set_hittest(&window, false);

                let first_app = self
                    .charms
                    .iter()
                    .find(|c| c.monitor_index == mon_idx)
                    .map(|c| c.appearance.clone())
                    .unwrap_or_default();
                let renderer = match CharmRenderer::new_with_shared(
                    window.clone(),
                    &first_app,
                    shared_gpu.as_ref(),
                ) {
                    Ok(r) => r,
                    Err(err) => {
                        log::error!("failed to init renderer for monitor {mon_idx}: {err}");
                        continue;
                    }
                };
                if shared_gpu.is_none() {
                    shared_gpu = Some(renderer.gpu_context());
                }
                self.overlays.insert(
                    mon_idx,
                    MonitorOverlay {
                        window,
                        renderer,
                        click_through,
                        fullscreen_hidden: false,
                        last_cursor: None,
                        last_cursor_time: Instant::now(),
                        cursor_updated_this_frame: false,
                        needs_draw: true,
                        awaiting_redraw: false,
                        surface_retry_count: 0,
                    },
                );
                newly_created = true;
            }

            let has_charms = self.charms.iter().any(|c| c.monitor_index == mon_idx);
            if let Some(overlay) = self.overlays.get_mut(&mon_idx) {
                let mut active_ids = Vec::new();
                for c in self.charms.iter().filter(|c| c.monitor_index == mon_idx) {
                    if !overlay.renderer.has_charm_textures(c.runtime_id) {
                        overlay
                            .renderer
                            .sync_charm_textures(c.runtime_id, &c.appearance);
                    }
                    active_ids.push(c.runtime_id);
                }
                overlay.renderer.prune_charms(&active_ids);

                if newly_created {
                    // Present the first transparent frame before revealing the HWND so Windows DWM
                    // never flashes an uninitialized white client background.
                    let items: Vec<(u64, &CharmPhysics, &CharmAppearance)> = self
                        .charms
                        .iter()
                        .filter(|c| c.monitor_index == mon_idx)
                        .map(|c| (c.runtime_id, &c.physics, &c.appearance))
                        .collect();
                    let status = overlay.renderer.render_many_status(&items);
                    overlay.needs_draw = has_charms || status == FrameStatus::RetryNeeded;
                    overlay.window.set_visible(!self.paused);
                    if overlay.needs_draw && !self.paused {
                        overlay.request_redraw();
                    }
                } else if has_charms {
                    overlay.needs_draw = true;
                    overlay.request_redraw();
                }
            }
        }
    }

    fn update_tray_checkmarks(&self) {
        let Some(tray) = &self.tray else {
            return;
        };
        tray.pause_item
            .set_text(if self.paused { "Resume" } else { "Pause" });
        tray.fullscreen_item
            .set_checked(self.store.fullscreen_auto_hide);
        tray.autostart_item.set_checked(is_autostart_enabled());
        for (pid, item) in &tray.profile_items {
            item.set_checked(*pid == self.store.active_profile_id);
        }
    }

    fn rebuild_tray_menu(&mut self) {
        let studio_item = MenuItem::new("Open Studio...", true, None);
        let pause_item = MenuItem::new(if self.paused { "Resume" } else { "Pause" }, true, None);
        let reload_item = MenuItem::new("Reload", true, None);
        let fullscreen_item = CheckMenuItem::new(
            "Fullscreen Auto-Hide",
            true,
            self.store.fullscreen_auto_hide,
            None,
        );
        let autostart_item =
            CheckMenuItem::new("Launch on Startup", true, is_autostart_enabled(), None);
        let quit_item = MenuItem::new("Quit", true, None);

        let profiles_submenu = Submenu::new("Profiles", true);
        let mut profile_items = Vec::new();
        let mut profile_ids = HashMap::new();
        for p in &self.store.profiles {
            let item =
                CheckMenuItem::new(&p.name, true, p.id == self.store.active_profile_id, None);
            profile_ids.insert(item.id().clone(), p.id.clone());
            let _ = profiles_submenu.append(&item);
            profile_items.push((p.id.clone(), item));
        }

        let menu = Menu::new();
        if let Err(err) = menu.append_items(&[
            &studio_item,
            &profiles_submenu,
            &PredefinedMenuItem::separator(),
            &pause_item,
            &reload_item,
            &fullscreen_item,
            &autostart_item,
            &PredefinedMenuItem::separator(),
            &quit_item,
        ]) {
            log::warn!("failed to build tray menu: {err}");
            return;
        }

        let studio_id = studio_item.id().clone();
        let pause_id = pause_item.id().clone();
        let reload_id = reload_item.id().clone();
        let fullscreen_id = fullscreen_item.id().clone();
        let autostart_id = autostart_item.id().clone();
        let quit_id = quit_item.id().clone();

        if let Some(existing) = &mut self.tray {
            existing.tray.set_menu(Some(Box::new(menu.clone())));
            existing._menu = menu;
            existing.studio_id = studio_id;
            existing.pause_item = pause_item;
            existing.pause_id = pause_id;
            existing.reload_id = reload_id;
            existing.fullscreen_item = fullscreen_item;
            existing.fullscreen_id = fullscreen_id;
            existing.autostart_item = autostart_item;
            existing.autostart_id = autostart_id;
            existing.quit_id = quit_id;
            existing.profile_items = profile_items;
            existing.profile_ids = profile_ids;
            return;
        }

        let icon = build_tray_icon();
        match TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_tooltip("Hangiee — Desktop Charms")
            .with_icon(icon)
            .build()
        {
            Ok(tray) => {
                let proxy = self.proxy.clone();
                MenuEvent::set_event_handler(Some(Arc::new(move |event| {
                    let _ = proxy.send_event(AppEvent::TrayMenu(event));
                })));
                self.tray = Some(TrayState {
                    tray,
                    _menu: menu,
                    studio_id,
                    pause_item,
                    pause_id,
                    reload_id,
                    fullscreen_item,
                    fullscreen_id,
                    autostart_item,
                    autostart_id,
                    quit_id,
                    profile_items,
                    profile_ids,
                });
            }
            Err(err) => {
                log::warn!("failed to create system tray icon: {err}");
            }
        }
    }

    fn workspace_state_for_studio(&self) -> StudioWorkspaceState {
        let sel = self.selected_charm.min(self.charms.len().saturating_sub(1));
        let selected_runtime_id = self.charms.get(sel).map(|c| c.runtime_id).unwrap_or(0);
        StudioWorkspaceState {
            profiles: self
                .store
                .profiles
                .iter()
                .map(|p| StudioProfileSummary {
                    id: p.id.clone(),
                    name: p.name.clone(),
                })
                .collect(),
            active_profile_id: self.store.active_profile_id.clone(),
            packs: self.available_packs.clone(),
            charms: self
                .charms
                .iter()
                .map(|c| StudioCharmSummary {
                    name: c.name.clone(),
                    monitor_index: c.monitor_index,
                    anchor_mode: c.physics.anchor_mode(),
                    sfx_enabled: c.sfx_enabled,
                    mass: c.physics.config().charm_mass,
                    damping: c.physics.config().damping,
                    breeze_sensitivity: c.physics.config().breeze_sensitivity,
                    max_swing_deg: c.physics.config().max_swing_deg,
                })
                .collect(),
            selected_charm: sel,
            selected_runtime_id,
            monitor_labels: self
                .monitors
                .iter()
                .enumerate()
                .map(|(i, m)| format!("{}: {} ({}x{})", i + 1, m.name, m.size.width, m.size.height))
                .collect(),
            fullscreen_auto_hide: self.store.fullscreen_auto_hide,
            launch_on_startup: is_autostart_enabled(),
        }
    }

    fn open_studio(&mut self, event_loop: &ActiveEventLoop) {
        self.refresh_monitors(event_loop);
        self.available_packs = discover_all_packs();
        if let Some(studio) = &mut self.studio {
            studio.bring_to_front();
            bring_window_to_front(studio.window());
            return;
        }
        let proxy = self.proxy.clone();
        let wake_cb = Arc::new(move || {
            let _ = proxy.send_event(AppEvent::WakeStudio);
        });
        let idx = self.selected_charm.min(self.charms.len().saturating_sub(1));
        let app = self
            .charms
            .get(idx)
            .map(|c| c.appearance.clone())
            .unwrap_or_default();
        let shared_gpu = self
            .overlays
            .values()
            .next()
            .map(|o| o.renderer.gpu_context());
        match StudioWindow::open_with_gpu(event_loop, &app, wake_cb, shared_gpu.as_ref()) {
            Ok(studio) => {
                bring_window_to_front(studio.window());
                self.studio = Some(studio);
            }
            Err(err) => {
                log::error!("failed to open Customization Studio: {err}");
            }
        }
    }

    fn apply_studio_outcome(&mut self, event_loop: &ActiveEventLoop, outcome: StudioOutcome) {
        if outcome.should_close {
            self.studio = None;
            self.sync_active_profile_and_save();
            return;
        }

        let mut dirty_profile = false;
        let mut rebuild_overlays = false;
        let mut refresh_studio_charm = false;
        let mut rebuild_tray = false;
        let mut update_tray_checks = false;

        // Handle async picked file targeting its originating `target_charm_id`.
        if let Some((target_id, import_target, path)) = outcome.picked_file {
            if import_target == ImportTarget::CharmPack {
                match self.install_and_apply_pack_to_runtime_id(target_id, &path) {
                    Ok(msg) => {
                        dirty_profile = true;
                        let sel_id = self.charms.get(self.selected_charm).map(|c| c.runtime_id);
                        if sel_id == Some(target_id) {
                            refresh_studio_charm = true;
                        }
                        if let Some(studio) = &mut self.studio {
                            studio.set_status(msg);
                        }
                    }
                    Err(err) => {
                        if let Some(studio) = &mut self.studio {
                            studio.set_status(format!("Pack install failed: {err}"));
                        }
                    }
                }
            } else {
                let max_dim = self
                    .studio
                    .as_ref()
                    .map(|s| s.max_texture_dim())
                    .unwrap_or(4096);
                match load_png_rgba(&path, max_dim) {
                    Ok(img) => {
                        let arc = Arc::new(img);
                        if let Some(charm) =
                            self.charms.iter_mut().find(|c| c.runtime_id == target_id)
                        {
                            match import_target {
                                ImportTarget::CharmPng => {
                                    charm.appearance.anchor_point = suggest_anchor_point(&arc);
                                    charm.appearance.charm_image = arc;
                                    charm.charm_image_path = Some(path.clone());
                                }
                                ImportTarget::CustomLinkPng => {
                                    charm.appearance.custom_segment_image = Some(arc);
                                    charm.appearance.chain_style = ChainStyle::CustomSegment;
                                    charm.custom_segment_path = Some(path.clone());
                                }
                                ImportTarget::CustomClaspPng => {
                                    charm.appearance.custom_clasp_image = Some(arc);
                                    charm.appearance.clasp_style = ClaspStyle::CustomImage;
                                    charm.custom_clasp_path = Some(path.clone());
                                }
                                ImportTarget::CharmPack => unreachable!(),
                            }
                            charm.hit_mask = CharmHitMask::from_appearance(&charm.appearance);
                            charm
                                .physics
                                .set_charm_hook_offset(charm.appearance.charm_hook_offset());
                            if let Some(overlay) = self.overlays.get_mut(&charm.monitor_index) {
                                overlay
                                    .renderer
                                    .sync_charm_textures(charm.runtime_id, &charm.appearance);
                                overlay.needs_draw = true;
                                overlay.request_redraw();
                            }
                            dirty_profile = true;
                            let sel_id = self.charms.get(self.selected_charm).map(|c| c.runtime_id);
                            if sel_id == Some(target_id) {
                                refresh_studio_charm = true;
                            }
                            if let Some(studio) = &mut self.studio {
                                studio.set_status(format!(
                                    "Imported PNG: {}",
                                    path.file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("image.png")
                                ));
                            }
                        }
                    }
                    Err(err) => {
                        if let Some(studio) = &mut self.studio {
                            studio.set_status(format!("Import failed: {err}"));
                        }
                    }
                }
            }
        }

        // Apply inline slider/drop/reset edits to the targeted charm.
        let target_id = outcome.imported_target_id.or_else(|| {
            let sel_idx = self.selected_charm.min(self.charms.len().saturating_sub(1));
            self.charms.get(sel_idx).map(|c| c.runtime_id)
        });
        if let Some(tid) = target_id
            && let Some(charm) = self.charms.iter_mut().find(|c| c.runtime_id == tid)
        {
            if let Some(new_path) = outcome.imported_charm_path {
                charm.charm_image_path = new_path;
                dirty_profile = true;
            }
            if let Some(new_link_path) = outcome.imported_link_path {
                charm.custom_segment_path = new_link_path;
                dirty_profile = true;
            }
            if let Some(new_clasp_path) = outcome.imported_clasp_path {
                charm.custom_clasp_path = new_clasp_path;
                dirty_profile = true;
            }
            if outcome.appearance_changed || outcome.textures_changed {
                charm.hit_mask = CharmHitMask::from_appearance(&charm.appearance);
                charm.physics.set_link_count(charm.appearance.chain_links);
                charm
                    .physics
                    .set_link_length(charm.appearance.effective_link_length());
                charm
                    .physics
                    .set_charm_hook_offset(charm.appearance.charm_hook_offset());
                if outcome.textures_changed
                    && let Some(overlay) = self.overlays.get_mut(&charm.monitor_index)
                {
                    overlay
                        .renderer
                        .sync_charm_textures(charm.runtime_id, &charm.appearance);
                }
                if let Some(overlay) = self.overlays.get_mut(&charm.monitor_index) {
                    overlay.needs_draw = true;
                    overlay.request_redraw();
                }
                dirty_profile = true;
            }
        }

        for cmd in outcome.commands {
            let sel_idx = self.selected_charm.min(self.charms.len().saturating_sub(1));
            match cmd {
                StudioCommand::SelectProfile(id) => {
                    self.sync_active_profile_and_save();
                    if self.store.select_profile(&id) {
                        self.selected_charm = 0;
                        self.load_charms_from_active_profile();
                        rebuild_overlays = true;
                        refresh_studio_charm = true;
                        update_tray_checks = true;
                        dirty_profile = true;
                    }
                }
                StudioCommand::NewProfile(name) => {
                    if !name.trim().is_empty() {
                        self.sync_active_profile_and_save();
                        self.store.duplicate_active_profile(name);
                        self.selected_charm = 0;
                        self.load_charms_from_active_profile();
                        rebuild_overlays = true;
                        refresh_studio_charm = true;
                        rebuild_tray = true;
                        dirty_profile = true;
                    }
                }
                StudioCommand::DuplicateProfile => {
                    self.sync_active_profile_and_save();
                    let next_name = format!("{} Copy", self.store.active_profile().name);
                    self.store.duplicate_active_profile(next_name);
                    self.selected_charm = 0;
                    self.load_charms_from_active_profile();
                    rebuild_overlays = true;
                    refresh_studio_charm = true;
                    rebuild_tray = true;
                    dirty_profile = true;
                }
                StudioCommand::DeleteProfile(id) => {
                    if self.store.delete_profile(&id) {
                        self.selected_charm = 0;
                        self.load_charms_from_active_profile();
                        rebuild_overlays = true;
                        refresh_studio_charm = true;
                        rebuild_tray = true;
                        dirty_profile = true;
                    }
                }
                StudioCommand::SelectCharm(idx) => {
                    if idx < self.charms.len() {
                        self.selected_charm = idx;
                        refresh_studio_charm = true;
                    }
                }
                StudioCommand::AddCharm => {
                    let count = self.charms.len() + 1;
                    let mon_idx = self
                        .charms
                        .get(sel_idx)
                        .map(|c| c.monitor_index)
                        .unwrap_or(0)
                        .min(self.monitors.len().saturating_sub(1));
                    let mon_w = self.monitors[mon_idx].logical_size().x;
                    let entry = CharmProfileEntry {
                        id: self.next_charm_entry_id(),
                        name: format!("Charm {count}"),
                        monitor_index: mon_idx,
                        anchor: [
                            ((mon_w * 0.25) + ((count as f32 * 95.0) % (mon_w * 0.5).max(80.0)))
                                .clamp(
                                    ANCHOR_EDGE_MARGIN,
                                    (mon_w - ANCHOR_EDGE_MARGIN).max(ANCHOR_EDGE_MARGIN),
                                ),
                            0.0,
                        ],
                        ..Default::default()
                    };
                    let runtime = self.build_charm_runtime(
                        &entry,
                        mon_idx,
                        self.monitors[mon_idx].logical_size(),
                    );
                    self.charms.push(runtime);
                    self.selected_charm = self.charms.len() - 1;
                    rebuild_overlays = true;
                    refresh_studio_charm = true;
                    dirty_profile = true;
                }
                StudioCommand::DuplicateCharm => {
                    if let Some(src) = self.charms.get(sel_idx) {
                        let mon_idx = src.monitor_index;
                        let mon_logical = self.monitors[mon_idx].logical_size();
                        let mut entry = CharmProfileEntry {
                            id: self.next_charm_entry_id(),
                            name: format!("{} Copy", src.name),
                            monitor_index: mon_idx,
                            anchor_mode: src.physics.anchor_mode(),
                            anchor: [
                                (src.physics.anchor().x + 65.0).clamp(
                                    ANCHOR_EDGE_MARGIN,
                                    (mon_logical.x - ANCHOR_EDGE_MARGIN).max(ANCHOR_EDGE_MARGIN),
                                ),
                                src.physics.anchor().y,
                            ],
                            charm_image_path: src.charm_image_path.clone(),
                            anchor_point: [
                                src.appearance.anchor_point.x,
                                src.appearance.anchor_point.y,
                            ],
                            scale: src.appearance.scale,
                            drop_shadow: src.appearance.drop_shadow,
                            sheen: src.appearance.sheen,
                            chain_style: src.appearance.chain_style,
                            chain_links: src.appearance.chain_links,
                            chain_length_scale: src.appearance.chain_length_scale,
                            chain_thickness: src.appearance.chain_thickness,
                            chain_color: src.appearance.chain_color,
                            clasp_style: src.appearance.clasp_style,
                            custom_segment_path: src.custom_segment_path.clone(),
                            tint_custom_segment: src.appearance.tint_custom_segment,
                            custom_clasp_path: src.custom_clasp_path.clone(),
                            tint_custom_clasp: src.appearance.tint_custom_clasp,
                            clasp_anchor_point: [
                                src.appearance.clasp_anchor_point.x,
                                src.appearance.clasp_anchor_point.y,
                            ],
                            sfx_enabled: src.sfx_enabled,
                            mass: src.physics.config().charm_mass,
                            damping: src.physics.config().damping,
                            breeze_sensitivity: src.physics.config().breeze_sensitivity,
                            max_swing_deg: src.physics.config().max_swing_deg,
                        };
                        if entry.anchor_mode == AnchorMode::PinAnywhere {
                            entry.anchor[1] =
                                (entry.anchor[1] + 24.0).min((mon_logical.y - 40.0).max(40.0));
                        }
                        let runtime = self.build_charm_runtime(&entry, mon_idx, mon_logical);
                        self.charms.push(runtime);
                        self.selected_charm = self.charms.len() - 1;
                        rebuild_overlays = true;
                        refresh_studio_charm = true;
                        dirty_profile = true;
                    }
                }
                StudioCommand::RemoveCharm(idx) => {
                    if self.charms.len() > 1 && idx < self.charms.len() {
                        self.charms.remove(idx);
                        self.selected_charm =
                            self.selected_charm.min(self.charms.len().saturating_sub(1));
                        self.sync_audio_usage();
                        rebuild_overlays = true;
                        refresh_studio_charm = true;
                        dirty_profile = true;
                    }
                }
                StudioCommand::RenameSelectedCharm(target_runtime_id, name) => {
                    if let Some(c) = self
                        .charms
                        .iter_mut()
                        .find(|c| c.runtime_id == target_runtime_id)
                    {
                        let trimmed = name.trim();
                        if !trimmed.is_empty() && c.name != trimmed {
                            c.name = trimmed.to_string();
                            dirty_profile = true;
                        }
                    }
                }
                StudioCommand::SetSelectedAnchorMode(mode) => {
                    if let Some(c) = self.charms.get_mut(sel_idx) {
                        c.physics.set_anchor_mode(mode);
                        if let Some(overlay) = self.overlays.get_mut(&c.monitor_index) {
                            overlay.needs_draw = true;
                            overlay.request_redraw();
                        }
                        dirty_profile = true;
                    }
                }
                StudioCommand::SetSelectedSfx(enabled) => {
                    if let Some(c) = self.charms.get_mut(sel_idx) {
                        c.sfx_enabled = enabled;
                        self.sync_audio_usage();
                        dirty_profile = true;
                    }
                }
                StudioCommand::SetFullscreenAutoHide(enabled) => {
                    self.store.fullscreen_auto_hide = enabled;
                    if !enabled {
                        for overlay in self.overlays.values_mut() {
                            overlay.fullscreen_hidden = false;
                        }
                        self.apply_visibility();
                    }
                    update_tray_checks = true;
                    dirty_profile = true;
                }
                StudioCommand::SetLaunchOnStartup(enabled) => {
                    match set_autostart_enabled(enabled) {
                        Ok(()) => {
                            if let Some(studio) = &mut self.studio {
                                studio.set_status(if enabled {
                                    "Launch on Startup enabled."
                                } else {
                                    "Launch on Startup disabled."
                                });
                            }
                        }
                        Err(err) => {
                            log::warn!("autostart toggle failed: {err}");
                            if let Some(studio) = &mut self.studio {
                                studio.set_status(format!("Startup toggle failed: {err}"));
                            }
                        }
                    }
                    update_tray_checks = true;
                }
                StudioCommand::ApplyPack(path) => {
                    if let Some(target_id) = self.charms.get(sel_idx).map(|c| c.runtime_id) {
                        let res = if !path.is_dir() && user_packs_dir().is_some() {
                            self.install_and_apply_pack_to_runtime_id(target_id, &path)
                        } else {
                            load_pack(&path)
                                .map(|loaded| {
                                    let name = loaded.manifest.name.clone();
                                    self.apply_loaded_pack_to_runtime_id(target_id, &loaded);
                                    format!("Applied .charm pack: {name}")
                                })
                                .map_err(|e| e.to_string())
                        };
                        match res {
                            Ok(msg) => {
                                refresh_studio_charm = true;
                                dirty_profile = true;
                                if let Some(studio) = &mut self.studio {
                                    studio.set_status(msg);
                                }
                            }
                            Err(err) => {
                                if let Some(studio) = &mut self.studio {
                                    studio.set_status(format!("Failed to load pack: {err}"));
                                }
                            }
                        }
                    }
                }
                StudioCommand::InstallPack(path) => {
                    if let Some(target_id) = self.charms.get(sel_idx).map(|c| c.runtime_id) {
                        match self.install_and_apply_pack_to_runtime_id(target_id, &path) {
                            Ok(msg) => {
                                refresh_studio_charm = true;
                                dirty_profile = true;
                                if let Some(studio) = &mut self.studio {
                                    studio.set_status(msg);
                                }
                            }
                            Err(err) => {
                                if let Some(studio) = &mut self.studio {
                                    studio.set_status(format!("Pack install failed: {err}"));
                                }
                            }
                        }
                    }
                }
                StudioCommand::SaveSelectedToLibrary(target_runtime_id, name) => {
                    if let Some(charm) = self
                        .charms
                        .iter()
                        .find(|c| c.runtime_id == target_runtime_id)
                    {
                        match user_packs_dir() {
                            Some(dir) => match save_charm_to_library_dir(
                                &dir,
                                &name,
                                &charm.appearance,
                                charm.physics.config(),
                                charm.sfx_enabled,
                            ) {
                                Ok(saved) => {
                                    self.available_packs = discover_all_packs();
                                    if let Some(studio) = &mut self.studio {
                                        studio.set_status(format!(
                                            "Saved '{}' to Charm Library ({} charms available).",
                                            saved.manifest.name,
                                            self.available_packs.len()
                                        ));
                                    }
                                }
                                Err(err) => {
                                    if let Some(studio) = &mut self.studio {
                                        studio.set_status(format!(
                                            "Failed to save to Library: {err}"
                                        ));
                                    }
                                }
                            },
                            None => {
                                if let Some(studio) = &mut self.studio {
                                    studio
                                        .set_status("Unable to locate user Charm Library folder.");
                                }
                            }
                        }
                    }
                }
                StudioCommand::RefreshPacks => {
                    self.available_packs = discover_all_packs();
                    if let Some(studio) = &mut self.studio {
                        studio.set_status(format!(
                            "Refreshed packs ({} available).",
                            self.available_packs.len()
                        ));
                    }
                }
            }
        }

        if rebuild_overlays {
            self.reconcile_monitor_overlays(event_loop);
        }
        if refresh_studio_charm
            && let (Some(studio), Some(charm)) =
                (&mut self.studio, self.charms.get(self.selected_charm))
        {
            studio.sync_selected_charm(&charm.appearance);
        }
        if rebuild_tray {
            self.rebuild_tray_menu();
        } else if update_tray_checks {
            self.update_tray_checkmarks();
        }
        if dirty_profile {
            self.mark_profile_dirty();
        }
    }

    fn local_to_physical(&self, mon_idx: usize, logical: Vec2) -> Option<(i32, i32)> {
        let m = self.monitors.get(mon_idx)?;
        let scale = m.scale_factor.max(0.5);
        Some((
            m.position.x + (logical.x * scale).round() as i32,
            m.position.y + (logical.y * scale).round() as i32,
        ))
    }

    fn monitor_at_physical_point(&self, px: i32, py: i32) -> Option<(usize, Vec2)> {
        for (idx, m) in self.monitors.iter().enumerate() {
            let r = m.rect();
            if px >= r.x && px < r.x + r.width as i32 && py >= r.y && py < r.y + r.height as i32 {
                let scale = m.scale_factor.max(0.5);
                return Some((
                    idx,
                    Vec2::new((px - r.x) as f32 / scale, (py - r.y) as f32 / scale),
                ));
            }
        }
        None
    }

    fn transfer_charm_to_monitor(
        &mut self,
        charm_idx: usize,
        target_mon: usize,
        target_local: Vec2,
        grab_target: GrabTarget,
        event_loop: &ActiveEventLoop,
    ) {
        let Some(old_mon) = self.charms.get(charm_idx).map(|c| c.monitor_index) else {
            return;
        };
        if old_mon == target_mon || target_mon >= self.monitors.len() {
            return;
        }
        let mon_logical = self.monitors[target_mon].logical_size();
        let min_bounds = Vec2::new(ANCHOR_EDGE_MARGIN, 0.0);
        let max_bounds = Vec2::new(
            (mon_logical.x - ANCHOR_EDGE_MARGIN).max(ANCHOR_EDGE_MARGIN),
            (mon_logical.y - 40.0).max(40.0),
        );

        if let Some(c) = self.charms.get_mut(charm_idx) {
            c.monitor_index = target_mon;
            c.configured_monitor_index = target_mon;
            c.physics.set_anchor_bounds(min_bounds, max_bounds);

            let chain_span = c.appearance.chain_links as f32 * c.physics.config().link_length;
            let desired_anchor = match grab_target {
                GrabTarget::Anchor => target_local,
                GrabTarget::Charm => {
                    Vec2::new(target_local.x, (target_local.y - chain_span).max(0.0))
                }
            };
            c.physics.set_anchor(desired_anchor);
            c.physics.reset();
            c.physics.begin_grab(target_local, grab_target);
            let a = c.physics.anchor();
            c.configured_anchor = [a.x, a.y];
        }

        if let Some(old_overlay) = self.overlays.get_mut(&old_mon) {
            old_overlay
                .click_through
                .set_hittest(&old_overlay.window, false);
            old_overlay.last_cursor = None;
            // Clear the previous monitor's swapchain immediately so no ghost frame lingers while
            // active dragging continues on the destination monitor.
            let ok = old_overlay.renderer.render_many(&[]);
            old_overlay.needs_draw = !ok;
            if !ok {
                old_overlay.request_redraw();
            }
        }
        self.reconcile_monitor_overlays(event_loop);
        if let (Some(c), Some(new_overlay)) = (
            self.charms.get(charm_idx),
            self.overlays.get_mut(&target_mon),
        ) {
            if !new_overlay.renderer.has_charm_textures(c.runtime_id) {
                new_overlay
                    .renderer
                    .sync_charm_textures(c.runtime_id, &c.appearance);
            }
            new_overlay
                .click_through
                .set_hittest(&new_overlay.window, true);
            new_overlay.last_cursor = Some(target_local);
            let ok = new_overlay
                .renderer
                .render_many(&[(c.runtime_id, &c.physics, &c.appearance)]);
            new_overlay.needs_draw = !ok;
            if !ok {
                new_overlay.request_redraw();
            }
        }
        self.mark_profile_dirty();
    }

    fn process_cursor_sample_for_monitor(
        &mut self,
        event_loop: &ActiveEventLoop,
        mon_idx: usize,
        logical: Vec2,
    ) {
        let now = Instant::now();
        let dt = {
            let Some(overlay) = self.overlays.get_mut(&mon_idx) else {
                return;
            };
            let dt = (now - overlay.last_cursor_time)
                .as_secs_f32()
                .max(1.0 / 1000.0);
            overlay.last_cursor_time = now;
            dt
        };

        // Any active grab continues smoothly even when Windows keeps routing CursorMoved to the
        // origin monitor where LeftButton was pressed after crossing to another screen.
        let grabbed_idx = self.charms.iter().position(|c| c.physics.is_grabbed());

        if let Some(idx) = grabbed_idx {
            let charm_mon = self.charms[idx].monitor_index;
            let (mapped_mon, mapped_local) = if let Some((px, py)) =
                self.local_to_physical(mon_idx, logical)
                && let Some((cur_mon, cur_local)) = self.monitor_at_physical_point(px, py)
            {
                if cur_mon != charm_mon
                    && let Some(grab_target) = self.charms[idx].physics.grab_target()
                {
                    let old_r = self.monitors[charm_mon].rect();
                    let dx_out = if px < old_r.x {
                        (old_r.x - px) as f32
                    } else if px >= old_r.x + old_r.width as i32 {
                        (px - (old_r.x + old_r.width as i32 - 1)) as f32
                    } else {
                        0.0
                    };
                    let dy_out = if py < old_r.y {
                        (old_r.y - py) as f32
                    } else if py >= old_r.y + old_r.height as i32 {
                        (py - (old_r.y + old_r.height as i32 - 1)) as f32
                    } else {
                        0.0
                    };
                    let dist_outside_logical =
                        dx_out.max(dy_out) / self.monitors[charm_mon].scale_factor.max(0.5);
                    let transfer = match grab_target {
                        GrabTarget::Anchor => true,
                        GrabTarget::Charm => dist_outside_logical >= 42.0,
                    };
                    if transfer {
                        self.transfer_charm_to_monitor(
                            idx,
                            cur_mon,
                            cur_local,
                            grab_target,
                            event_loop,
                        );
                        return;
                    }
                }
                if cur_mon == charm_mon {
                    (charm_mon, cur_local)
                } else {
                    let c_mon = &self.monitors[charm_mon];
                    let scale = c_mon.scale_factor.max(0.5);
                    (
                        charm_mon,
                        Vec2::new(
                            (px - c_mon.position.x) as f32 / scale,
                            (py - c_mon.position.y) as f32 / scale,
                        ),
                    )
                }
            } else {
                (charm_mon, logical)
            };

            self.charms[idx].physics.move_grab(mapped_local, dt);
            if let Some(overlay) = self.overlays.get_mut(&mapped_mon) {
                overlay.click_through.set_hittest(&overlay.window, true);
                overlay.needs_draw = true;
                overlay.last_cursor = Some(mapped_local);
            }
            return;
        }

        if let Some(overlay) = self.overlays.get_mut(&mon_idx) {
            if !self.paused && !overlay.fullscreen_hidden {
                let mut any_hit = false;
                for c in self
                    .charms
                    .iter_mut()
                    .filter(|c| c.monitor_index == mon_idx)
                {
                    if c.hit_mask.hit_test(logical, &c.physics) {
                        any_hit = true;
                    }
                    if let Some(prev) = overlay.last_cursor {
                        c.physics.apply_breeze(logical, logical - prev, dt);
                    }
                }
                overlay.click_through.set_hittest(&overlay.window, any_hit);
            }
            overlay.last_cursor = Some(logical);
        }
    }

    fn update_pointers_from_os(&mut self, event_loop: &ActiveEventLoop) {
        let mon_indices: Vec<usize> = self.overlays.keys().copied().collect();
        let mut save_after_release = false;

        for mon_idx in mon_indices {
            if !self.charms.iter().any(|c| c.monitor_index == mon_idx) {
                continue;
            }
            let (hidden, snapshot) = {
                let Some(overlay) = self.overlays.get(&mon_idx) else {
                    continue;
                };
                if overlay.fullscreen_hidden {
                    continue;
                }
                (
                    overlay.fullscreen_hidden,
                    self.pointer_tracker.query(&overlay.window),
                )
            };
            let _ = hidden;
            let Some(snapshot) = snapshot else {
                continue;
            };

            let mut released_any = false;
            if !snapshot.primary_button_down {
                for c in &mut self.charms {
                    if c.physics.is_grabbed() {
                        c.physics.end_grab();
                        released_any = true;
                    }
                }
            }
            if released_any {
                save_after_release = true;
                for overlay in self.overlays.values_mut() {
                    overlay.needs_draw = true;
                }
            }

            let skip = self
                .overlays
                .get(&mon_idx)
                .is_some_and(|o| o.cursor_updated_this_frame);
            if !skip {
                self.process_cursor_sample_for_monitor(event_loop, mon_idx, snapshot.pos);
            }
        }

        if save_after_release {
            self.mark_profile_dirty();
        }
    }

    fn apply_visibility(&mut self) {
        for (&mon_idx, overlay) in &mut self.overlays {
            let visible = !self.paused && !overlay.fullscreen_hidden;
            overlay.window.set_visible(visible);
            if !visible {
                overlay.click_through.set_hittest(&overlay.window, false);
                overlay.last_cursor = None;
                overlay.awaiting_redraw = false;
            } else {
                // Re-apply overlay window flags (e.g. X11 _NET_WM_STATE after unmap/remap).
                configure_overlay_window(&overlay.window);
                overlay.needs_draw = true;
                overlay.request_redraw();
                for c in self
                    .charms
                    .iter_mut()
                    .filter(|c| c.monitor_index == mon_idx)
                {
                    c.physics.wake();
                }
            }
        }
        self.last_tick = Instant::now();
    }

    fn apply_loaded_pack_to_runtime_id(&mut self, runtime_id: u64, loaded: &LoadedCharmPack) {
        let Some(charm) = self.charms.iter_mut().find(|c| c.runtime_id == runtime_id) else {
            return;
        };
        charm.name = loaded.manifest.name.clone();
        charm.sfx_enabled = loaded.manifest.sound.enabled_by_default;
        charm.charm_image_path = loaded.charm_image_path.clone();
        charm.custom_segment_path = loaded.custom_segment_path.clone();
        charm.custom_clasp_path = loaded.custom_clasp_path.clone();
        charm.appearance.charm_image = Arc::new(loaded.charm_image.clone());
        charm.appearance.anchor_point = Vec2::new(
            loaded.manifest.anchor_point.x,
            loaded.manifest.anchor_point.y,
        );
        charm.appearance.scale = loaded.manifest.scale;
        charm.appearance.drop_shadow = loaded.manifest.visuals.drop_shadow.0;
        charm.appearance.sheen = loaded.manifest.visuals.sheen;
        charm.appearance.chain_style = loaded.chain_style;
        charm.appearance.chain_links = loaded.manifest.default_chain.links;
        charm.appearance.chain_length_scale = loaded.manifest.default_chain.length_scale;
        charm.appearance.chain_thickness = loaded.manifest.default_chain.thickness;
        charm.appearance.chain_color = loaded.chain_color;
        charm.appearance.clasp_style = loaded.clasp_style;
        charm.appearance.custom_segment_image = loaded.custom_segment_image.clone().map(Arc::new);
        charm.appearance.tint_custom_segment = false;
        charm.appearance.custom_clasp_image = loaded.custom_clasp_image.clone().map(Arc::new);
        charm.appearance.tint_custom_clasp = false;
        if let Some(ca) = &loaded.manifest.default_chain.clasp_anchor_point {
            charm.appearance.clasp_anchor_point = Vec2::new(ca.x, ca.y);
        } else {
            charm.appearance.clasp_anchor_point = Vec2::new(0.5, 0.85);
        }
        charm.hit_mask = CharmHitMask::from_appearance(&charm.appearance);

        charm.physics.set_link_count(charm.appearance.chain_links);
        charm
            .physics
            .set_link_length(charm.appearance.effective_link_length());
        charm
            .physics
            .set_charm_hook_offset(charm.appearance.charm_hook_offset());
        charm.physics.set_tuning(
            loaded.manifest.physics.mass,
            loaded.manifest.physics.damping,
            loaded.manifest.physics.breeze_sensitivity,
            loaded.manifest.physics.max_swing_deg,
        );

        if let Some(overlay) = self.overlays.get_mut(&charm.monitor_index) {
            overlay
                .renderer
                .sync_charm_textures(charm.runtime_id, &charm.appearance);
            overlay.needs_draw = true;
            overlay.request_redraw();
        }
        self.sync_audio_usage();
    }

    fn install_and_apply_pack_to_runtime_id(
        &mut self,
        runtime_id: u64,
        source: &std::path::Path,
    ) -> Result<String, String> {
        let packs_dir = user_packs_dir()
            .ok_or_else(|| "unable to determine user packs directory".to_string())?;
        let installed = install_pack_into_dir(source, &packs_dir).map_err(|e| e.to_string())?;
        self.available_packs = discover_all_packs();
        if self.charms.iter().any(|c| c.runtime_id == runtime_id) {
            self.apply_loaded_pack_to_runtime_id(runtime_id, &installed);
            Ok(format!(
                "Installed & applied .charm pack: {} v{}",
                installed.manifest.name, installed.manifest.version
            ))
        } else {
            Ok(format!(
                "Installed .charm pack: {} v{}",
                installed.manifest.name, installed.manifest.version
            ))
        }
    }

    fn dispatch_module_trigger(&mut self, charm_idx: usize, event: TriggerEvent) {
        if !self.modules.has_enabled() {
            return;
        }
        let Some(charm_id) = self.charms.get(charm_idx).map(|c| c.runtime_id) else {
            return;
        };
        let mut cmds = Vec::new();
        self.modules.dispatch(charm_id, &event, &mut cmds);
        for cmd in cmds {
            match cmd {
                ModuleCommand::ApplyImpulse { x, y } => {
                    if let Some(c) = self.charms.get_mut(charm_idx) {
                        c.physics.apply_impulse(Vec2::new(x, y));
                        if let Some(o) = self.overlays.get_mut(&c.monitor_index) {
                            o.needs_draw = true;
                        }
                    }
                }
                ModuleCommand::PlaySfx { intensity } => {
                    if self.charms.get(charm_idx).is_some_and(|c| c.sfx_enabled) {
                        self.audio.play_clink(intensity.clamp(0.05, 1.0));
                    }
                }
                ModuleCommand::RequestRedraw => {
                    if let Some(c) = self.charms.get(charm_idx)
                        && let Some(o) = self.overlays.get_mut(&c.monitor_index)
                    {
                        o.needs_draw = true;
                    }
                }
            }
        }
    }

    fn step_all_physics_and_sfx(&mut self, dt: f32) -> Vec<usize> {
        let now = Instant::now();
        let mut active_monitors = Vec::new();
        let mut any_awake = false;
        let has_modules = self.modules.has_enabled();
        let mut pending_triggers: Vec<(usize, TriggerEvent)> = Vec::new();

        for (idx, c) in self.charms.iter_mut().enumerate() {
            let grabbed_now = c.physics.is_grabbed();
            let active = c.physics.step(dt);
            if active || grabbed_now {
                any_awake = true;
            }

            let speed = c.physics.hook_speed();
            let just_released = c.was_grabbed && !grabbed_now;
            c.was_grabbed = grabbed_now;

            let settled_now = c.physics.is_settled();
            if has_modules {
                if just_released {
                    pending_triggers.push((idx, TriggerEvent::GrabRelease { speed }));
                }
                if settled_now && !c.was_settled {
                    pending_triggers.push((idx, TriggerEvent::IdleSleepEntered));
                } else if !settled_now && c.was_settled {
                    pending_triggers.push((idx, TriggerEvent::IdleSleepWoken));
                }
            }
            c.was_settled = settled_now;

            if c.sfx_enabled
                && !grabbed_now
                && ((just_released && speed > 280.0) || speed > 580.0)
                && now.duration_since(c.last_clink) >= SFX_COOLDOWN
            {
                self.audio.play_clink((speed / 1100.0).clamp(0.25, 1.0));
                c.last_clink = now;
            }

            if active && !active_monitors.contains(&c.monitor_index) {
                active_monitors.push(c.monitor_index);
            }
        }

        // Skip O(N^2) collision checks during Idle Sleep when all charms are settled.
        if !any_awake {
            for (idx, ev) in pending_triggers {
                self.dispatch_module_trigger(idx, ev);
            }
            return active_monitors;
        }

        let count = self.charms.len();
        for i in 0..count {
            for j in (i + 1)..count {
                if self.charms[i].monitor_index != self.charms[j].monitor_index {
                    continue;
                }
                let ci = self.charms[i].physics.charm_center();
                let cj = self.charms[j].physics.charm_center();
                let ri = self.charms[i].appearance.charm_display_size().max_element() * 0.42;
                let rj = self.charms[j].appearance.charm_display_size().max_element() * 0.42;
                let min_dist = ri + rj;
                let delta = cj - ci;
                let dist = delta.length();
                if dist < min_dist {
                    let normal = if dist > 1e-3 { delta / dist } else { Vec2::X };
                    let vi = self.charms[i].physics.hook_velocity();
                    let vj = self.charms[j].physics.hook_velocity();
                    let approach_speed = (vi - vj).dot(normal);

                    if approach_speed > 0.0 || dist < min_dist * 0.8 {
                        let push_mag = (min_dist - dist) * 4.5 + approach_speed.max(0.0) * 0.18;
                        let push = normal * push_mag;
                        self.charms[i].physics.apply_impulse(-push);
                        self.charms[j].physics.apply_impulse(push);

                        if has_modules && approach_speed > 60.0 {
                            pending_triggers.push((
                                i,
                                TriggerEvent::CharmCollision {
                                    impact_speed: approach_speed,
                                },
                            ));
                            pending_triggers.push((
                                j,
                                TriggerEvent::CharmCollision {
                                    impact_speed: approach_speed,
                                },
                            ));
                        }

                        let sfx_ok = (self.charms[i].sfx_enabled || self.charms[j].sfx_enabled)
                            && now.duration_since(self.charms[i].last_clink) >= SFX_COOLDOWN
                            && now.duration_since(self.charms[j].last_clink) >= SFX_COOLDOWN;
                        if sfx_ok && approach_speed > 120.0 {
                            self.audio
                                .play_clink((approach_speed / 600.0).clamp(0.2, 0.9));
                            self.charms[i].last_clink = now;
                            self.charms[j].last_clink = now;
                        }
                        let mon = self.charms[i].monitor_index;
                        if !active_monitors.contains(&mon) {
                            active_monitors.push(mon);
                        }
                    }
                }
            }
        }

        for (idx, ev) in pending_triggers {
            self.dispatch_module_trigger(idx, ev);
        }

        active_monitors
    }

    fn handle_tray_menu(&mut self, event: MenuEvent, event_loop: &ActiveEventLoop) {
        let Some(tray) = &self.tray else {
            return;
        };

        if let Some(profile_id) = tray.profile_ids.get(&event.id).cloned() {
            let outcome = StudioOutcome {
                commands: vec![StudioCommand::SelectProfile(profile_id)],
                ..Default::default()
            };
            self.apply_studio_outcome(event_loop, outcome);
            return;
        }

        if event.id == tray.quit_id {
            self.sync_active_profile_and_save();
            self.studio = None;
            event_loop.exit();
        } else if event.id == tray.studio_id {
            self.open_studio(event_loop);
        } else if event.id == tray.pause_id {
            self.paused = !self.paused;
            for c in &mut self.charms {
                if c.physics.is_grabbed() {
                    c.physics.end_grab();
                }
            }
            self.update_tray_checkmarks();
            self.apply_visibility();
        } else if event.id == tray.reload_id {
            self.refresh_monitors(event_loop);
            self.paused = false;
            for overlay in self.overlays.values_mut() {
                overlay.fullscreen_hidden = false;
            }
            for c in &mut self.charms {
                c.physics.reset();
            }
            self.reconcile_monitor_overlays(event_loop);
            self.update_tray_checkmarks();
            self.apply_visibility();
        } else if event.id == tray.fullscreen_id {
            let next = !self.store.fullscreen_auto_hide;
            let outcome = StudioOutcome {
                commands: vec![StudioCommand::SetFullscreenAutoHide(next)],
                ..Default::default()
            };
            self.apply_studio_outcome(event_loop, outcome);
        } else if event.id == tray.autostart_id {
            let next = !is_autostart_enabled();
            let outcome = StudioOutcome {
                commands: vec![StudioCommand::SetLaunchOnStartup(next)],
                ..Default::default()
            };
            self.apply_studio_outcome(event_loop, outcome);
        }
    }
}

impl ApplicationHandler<AppEvent> for HangieeApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.monitors.is_empty() {
            self.refresh_monitors(event_loop);
            self.load_charms_from_active_profile();
            self.reconcile_monitor_overlays(event_loop);
        }
        if self.tray.is_none() {
            self.rebuild_tray_menu();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::TrayMenu(menu_event) => self.handle_tray_menu(menu_event, event_loop),
            AppEvent::WakeStudio => {
                self.studio_wake_pending = true;
            }
            AppEvent::ActivateExisting => {
                if self.paused {
                    self.paused = false;
                    self.update_tray_checkmarks();
                    self.apply_visibility();
                }
                self.open_studio(event_loop);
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
            let ws = self.workspace_state_for_studio();
            let sel = self.selected_charm.min(self.charms.len().saturating_sub(1));
            let mut fallback = CharmAppearance::default();
            let app_ref = self
                .charms
                .get_mut(sel)
                .map(|c| &mut c.appearance)
                .unwrap_or(&mut fallback);
            let outcome = self
                .studio
                .as_mut()
                .expect("studio verified present")
                .handle_event(&event, app_ref, &ws);
            self.apply_studio_outcome(event_loop, outcome);
            return;
        }

        let Some(mon_idx) = self
            .overlays
            .iter()
            .find(|(_, o)| o.window.id() == window_id)
            .map(|(idx, _)| *idx)
        else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => {
                self.sync_active_profile_and_save();
                self.studio = None;
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                if new_size.width == 0 || new_size.height == 0 {
                    return;
                }
                if let Some(overlay) = self.overlays.get_mut(&mon_idx) {
                    let scale = overlay.window.scale_factor() as f32;
                    overlay
                        .renderer
                        .resize(new_size.width, new_size.height, scale);
                    overlay.surface_retry_count = 0;
                    overlay.needs_draw = true;
                    overlay.request_redraw();

                    if let Some(mon) = self.monitors.get_mut(mon_idx) {
                        mon.size = new_size;
                        mon.scale_factor = scale;
                    }
                    let logical = Vec2::new(
                        new_size.width as f32 / scale.max(0.5),
                        new_size.height as f32 / scale.max(0.5),
                    );
                    for c in self
                        .charms
                        .iter_mut()
                        .filter(|c| c.monitor_index == mon_idx)
                    {
                        c.physics.set_anchor_bounds(
                            Vec2::new(ANCHOR_EDGE_MARGIN, 0.0),
                            Vec2::new(
                                (logical.x - ANCHOR_EDGE_MARGIN).max(ANCHOR_EDGE_MARGIN),
                                (logical.y - 40.0).max(40.0),
                            ),
                        );
                    }
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(overlay) = self.overlays.get_mut(&mon_idx) {
                    let size = overlay.window.inner_size();
                    if size.width > 0 && size.height > 0 {
                        let scale = scale_factor as f32;
                        overlay.renderer.resize(size.width, size.height, scale);
                        overlay.needs_draw = true;
                        overlay.request_redraw();
                        if let Some(mon) = self.monitors.get_mut(mon_idx) {
                            mon.size = size;
                            mon.scale_factor = scale;
                        }
                    }
                }
            }
            WindowEvent::Focused(false) => {
                let mut released = false;
                if let Some(overlay) = self.overlays.get(&mon_idx)
                    && self
                        .pointer_tracker
                        .query(&overlay.window)
                        .is_some_and(|s| !s.primary_button_down)
                {
                    for c in self
                        .charms
                        .iter_mut()
                        .filter(|c| c.monitor_index == mon_idx)
                    {
                        if c.physics.is_grabbed() {
                            c.physics.end_grab();
                            released = true;
                        }
                    }
                }
                if released {
                    self.mark_profile_dirty();
                    if let Some(overlay) = self.overlays.get_mut(&mon_idx) {
                        overlay.needs_draw = true;
                        overlay.request_redraw();
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let logical = if let Some(overlay) = self.overlays.get_mut(&mon_idx) {
                    let scale = overlay.window.scale_factor() as f32;
                    overlay.cursor_updated_this_frame = true;
                    Some(Vec2::new(
                        position.x as f32 / scale,
                        position.y as f32 / scale,
                    ))
                } else {
                    None
                };
                if let Some(logical) = logical {
                    self.process_cursor_sample_for_monitor(event_loop, mon_idx, logical);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } if !self.paused => {
                let is_hidden = self
                    .overlays
                    .get(&mon_idx)
                    .is_some_and(|o| o.fullscreen_hidden);
                if is_hidden {
                    return;
                }
                let cursor = self.overlays.get(&mon_idx).and_then(|o| {
                    o.last_cursor
                        .or_else(|| self.pointer_tracker.query(&o.window).map(|s| s.pos))
                });
                if let Some(pos) = cursor
                    && let Some((idx, _)) = self.charms.iter().enumerate().rev().find(|(_, c)| {
                        c.monitor_index == mon_idx && c.hit_mask.hit_test(pos, &c.physics)
                    })
                {
                    self.selected_charm = idx;
                    self.open_studio(event_loop);
                    if let (Some(studio), Some(charm)) = (&mut self.studio, self.charms.get(idx)) {
                        studio.sync_selected_charm(&charm.appearance);
                    }
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed if !self.paused => {
                    let is_hidden = self
                        .overlays
                        .get(&mon_idx)
                        .is_some_and(|o| o.fullscreen_hidden);
                    if is_hidden {
                        return;
                    }
                    let cursor = self.overlays.get(&mon_idx).and_then(|o| {
                        o.last_cursor
                            .or_else(|| self.pointer_tracker.query(&o.window).map(|s| s.pos))
                    });
                    if let Some(pos) = cursor
                        && let Some((idx, _)) =
                            self.charms.iter().enumerate().rev().find(|(_, c)| {
                                c.monitor_index == mon_idx && c.hit_mask.hit_test(pos, &c.physics)
                            })
                    {
                        let changed_selection = self.selected_charm != idx;
                        self.selected_charm = idx;
                        let target = if self.charms[idx]
                            .hit_mask
                            .hit_test_anchor(pos, &self.charms[idx].physics)
                        {
                            GrabTarget::Anchor
                        } else {
                            GrabTarget::Charm
                        };
                        self.charms[idx].physics.begin_grab(pos, target);
                        self.dispatch_module_trigger(idx, TriggerEvent::GrabStart);
                        if changed_selection && let Some(studio) = &mut self.studio {
                            studio.sync_selected_charm(&self.charms[idx].appearance);
                        }
                        if let Some(overlay) = self.overlays.get_mut(&mon_idx) {
                            overlay.click_through.set_hittest(&overlay.window, true);
                            overlay.needs_draw = true;
                            overlay.request_redraw();
                        }
                    }
                }
                ElementState::Released => {
                    let mut released = false;
                    for c in &mut self.charms {
                        if c.physics.is_grabbed() {
                            c.physics.end_grab();
                            released = true;
                        }
                    }
                    if released {
                        self.mark_profile_dirty();
                        for overlay in self.overlays.values_mut() {
                            overlay.needs_draw = true;
                            overlay.request_redraw();
                        }
                    }
                }
                _ => {}
            },
            WindowEvent::RedrawRequested => {
                if let Some(overlay) = self.overlays.get_mut(&mon_idx) {
                    overlay.awaiting_redraw = false;
                }
                if self.paused {
                    return;
                }
                let is_hidden = self
                    .overlays
                    .get(&mon_idx)
                    .is_some_and(|o| o.fullscreen_hidden);
                if is_hidden {
                    return;
                }
                let items: Vec<(u64, &CharmPhysics, &CharmAppearance)> = self
                    .charms
                    .iter()
                    .filter(|c| c.monitor_index == mon_idx)
                    .map(|c| (c.runtime_id, &c.physics, &c.appearance))
                    .collect();
                if let Some(overlay) = self.overlays.get_mut(&mon_idx) {
                    match overlay.renderer.render_many_status(&items) {
                        FrameStatus::Presented => {
                            overlay.needs_draw = false;
                            overlay.surface_retry_count = 0;
                        }
                        FrameStatus::RetryNeeded => {
                            if overlay.surface_retry_count < 3 {
                                overlay.surface_retry_count += 1;
                                overlay.needs_draw = true;
                            } else {
                                overlay.needs_draw = false;
                            }
                        }
                        FrameStatus::Skipped => {
                            overlay.needs_draw = false;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if let Some(dirty_at) = self.profile_dirty_since
            && now.duration_since(dirty_at) >= PROFILE_SAVE_DEBOUNCE
        {
            self.sync_active_profile_and_save();
        }

        if self.studio_wake_pending {
            self.studio_wake_pending = false;
            if let Some(studio) = &mut self.studio {
                studio.queue_redraw();
            }
        }

        if !self.paused
            && self.store.fullscreen_auto_hide
            && now.duration_since(self.last_fullscreen_check) >= FULLSCREEN_POLL_INTERVAL
        {
            self.last_fullscreen_check = now;
            let mut ignored: Vec<&Window> = self.overlays.values().map(|o| &*o.window).collect();
            if let Some(studio) = &self.studio {
                ignored.push(studio.window());
            }
            let mon_indices: Vec<usize> = self.overlays.keys().copied().collect();
            let mut fs_states = Vec::with_capacity(mon_indices.len());
            for mon_idx in mon_indices {
                if let Some(mon) = self.monitors.get(mon_idx) {
                    let fs = self
                        .pointer_tracker
                        .is_monitor_fullscreen(mon.rect(), &ignored);
                    fs_states.push((mon_idx, fs));
                }
            }
            drop(ignored);

            let mut vis_changed = false;
            for (mon_idx, fs) in fs_states {
                if let Some(overlay) = self.overlays.get_mut(&mon_idx)
                    && overlay.fullscreen_hidden != fs
                {
                    overlay.fullscreen_hidden = fs;
                    vis_changed = true;
                }
            }
            if vis_changed {
                self.apply_visibility();
            }
        }

        let all_hidden = self.paused
            || (!self.overlays.is_empty() && self.overlays.values().all(|o| o.fullscreen_hidden));
        if all_hidden {
            for overlay in self.overlays.values_mut() {
                overlay.cursor_updated_this_frame = false;
            }
            let mut studio_outcome = StudioOutcome::default();
            if let Some(studio) = &mut self.studio {
                studio_outcome = studio.poll_background(false);
            }
            if studio_outcome.picked_file.is_some()
                || studio_outcome.appearance_changed
                || studio_outcome.textures_changed
                || studio_outcome.should_close
                || !studio_outcome.commands.is_empty()
            {
                self.apply_studio_outcome(event_loop, studio_outcome);
            }
            let studio_deadline = self.studio.as_ref().and_then(|s| s.next_repaint_deadline());
            let next_wake = match (self.paused, studio_deadline) {
                (true, Some(sd)) => ControlFlow::WaitUntil(sd),
                (true, None) => ControlFlow::Wait,
                (false, Some(sd)) => ControlFlow::WaitUntil(sd.min(now + FULLSCREEN_POLL_INTERVAL)),
                (false, None) => ControlFlow::WaitUntil(now + FULLSCREEN_POLL_INTERVAL),
            };
            event_loop.set_control_flow(next_wake);
            return;
        }

        self.update_pointers_from_os(event_loop);
        for overlay in self.overlays.values_mut() {
            overlay.cursor_updated_this_frame = false;
        }

        let dt = (now - self.last_tick).as_secs_f32();
        self.last_tick = now;

        let active_monitors = self.step_all_physics_and_sfx(dt);
        let any_needs_draw = self
            .overlays
            .values()
            .any(|o| !o.fullscreen_hidden && o.needs_draw);
        let any_active = !active_monitors.is_empty() || any_needs_draw;
        let studio_overdue = self
            .studio
            .as_ref()
            .is_some_and(|s| s.is_redraw_overdue(now));
        if !studio_overdue && any_active && (any_needs_draw || now >= self.next_overlay_frame) {
            for (&mon_idx, overlay) in &mut self.overlays {
                if overlay.fullscreen_hidden {
                    continue;
                }
                if active_monitors.contains(&mon_idx) || overlay.needs_draw {
                    overlay.request_redraw();
                }
            }
            while self.next_overlay_frame <= now {
                self.next_overlay_frame += ACTIVE_FRAME_INTERVAL;
            }
            if self.next_overlay_frame.saturating_duration_since(now) > ACTIVE_FRAME_INTERVAL {
                self.next_overlay_frame = now + ACTIVE_FRAME_INTERVAL;
            }
        } else if any_active && self.next_overlay_frame <= now {
            self.next_overlay_frame = now + ACTIVE_FRAME_INTERVAL;
        }

        let any_overlay_awaiting = self
            .overlays
            .values()
            .any(|o| !o.fullscreen_hidden && o.awaiting_redraw);
        let mut studio_outcome = StudioOutcome::default();
        if let Some(studio) = &mut self.studio {
            studio_outcome = studio.poll_background(any_overlay_awaiting);
        }
        if studio_outcome.picked_file.is_some()
            || studio_outcome.appearance_changed
            || studio_outcome.textures_changed
            || studio_outcome.should_close
            || !studio_outcome.commands.is_empty()
        {
            self.apply_studio_outcome(event_loop, studio_outcome);
        }
        let studio_deadline = self.studio.as_ref().and_then(|s| s.next_repaint_deadline());

        let overlay_deadline = if any_active {
            self.next_overlay_frame.max(now + Duration::from_millis(2))
        } else {
            self.next_overlay_frame = now + ACTIVE_FRAME_INTERVAL;
            now + IDLE_HOVER_POLL_INTERVAL
        };
        let next_wake = match studio_deadline {
            Some(sd) => sd.min(overlay_deadline),
            None => overlay_deadline,
        }
        .max(now + Duration::from_millis(2));
        event_loop.set_control_flow(ControlFlow::WaitUntil(next_wake));
    }
}

fn discover_all_packs() -> Vec<StudioPackSummary> {
    let mut out = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    if let Some(dir) = user_packs_dir() {
        for p in discover_packs_in_dir(&dir) {
            if seen_ids.insert(p.id.clone()) {
                out.push(StudioPackSummary {
                    id: p.id,
                    name: p.name,
                    author: p.author,
                    version: p.version,
                    source_label: "Installed".to_string(),
                    path: p.path,
                });
            }
        }
    }

    let mut starter_dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        starter_dirs.push(exe_dir.join("assets").join("starter-charms"));
        // macOS .app bundle Contents/Resources/assets/starter-charms
        starter_dirs.push(exe_dir.join("../Resources/assets/starter-charms"));
        // Linux FHS prefix /usr/share/hangiee/assets/starter-charms
        starter_dirs.push(exe_dir.join("../share/hangiee/assets/starter-charms"));
    }
    let dev_starters =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/starter-charms");
    starter_dirs.push(dev_starters);

    for dir in starter_dirs {
        if !dir.is_dir() {
            continue;
        }
        for p in discover_packs_in_dir(&dir) {
            if seen_ids.insert(p.id.clone()) {
                out.push(StudioPackSummary {
                    id: p.id,
                    name: p.name,
                    author: p.author,
                    version: p.version,
                    source_label: "Starter".to_string(),
                    path: p.path,
                });
            }
        }
    }

    out.sort_by(|a, b| {
        a.source_label
            .cmp(&b.source_label)
            .then(a.name.cmp(&b.name))
    });
    out
}

fn build_tray_icon() -> Icon {
    let size = 32u32;
    if let Some(rgba) = app_logo_rgba(size)
        && let Ok(icon) = Icon::from_rgba(rgba, size, size)
    {
        return icon;
    }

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

    let Some(mut instance_guard) = SingleInstanceGuard::try_acquire() else {
        log::info!("Hangiee is already running; activated existing instance.");
        return;
    };

    let mut builder = EventLoop::<AppEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activation_policy(ActivationPolicy::Accessory);
    }

    let event_loop = builder.build().expect("failed to build winit event loop");
    let proxy = event_loop.create_proxy();
    let activate_proxy = proxy.clone();
    instance_guard.listen_for_activation(move || {
        let _ = activate_proxy.send_event(AppEvent::ActivateExisting);
    });
    let mut app = HangieeApp::new(proxy);
    if let Err(err) = event_loop.run_app(&mut app) {
        log::error!("event loop exited with error: {err}");
    }
}

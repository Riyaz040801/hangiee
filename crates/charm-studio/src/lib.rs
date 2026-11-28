//! On-demand `egui` Customizer Studio window that unloads completely when closed.

use charm_physics::{AnchorMode, CharmPhysics, GrabTarget, PhysicsConfig};
use charm_render::{
    ChainStyle, CharmAppearance, CharmSceneRenderer, ClaspStyle, RenderError,
    generate_starter_evil_eye_charm, suggest_anchor_point,
};
use glam::Vec2;
use image::RgbaImage;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

const PREVIEW_LOGICAL_WIDTH: f32 = 340.0;
const PREVIEW_LOGICAL_HEIGHT: f32 = 430.0;
const ANCHOR_EDITOR_BOX: f32 = 176.0;

/// Which asset slot an imported file targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportTarget {
    CharmPng,
    CustomLinkPng,
    CharmPack,
}

/// Summary of a profile displayed in the Studio profile switcher.
#[derive(Debug, Clone)]
pub struct StudioProfileSummary {
    pub id: String,
    pub name: String,
}

/// Summary of an installed or starter `.charm` pack shown in Studio.
#[derive(Debug, Clone)]
pub struct StudioPackSummary {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub source_label: String,
    pub path: PathBuf,
}

/// Summary of a charm instance in the active profile.
#[derive(Debug, Clone)]
pub struct StudioCharmSummary {
    pub name: String,
    pub monitor_index: usize,
    pub anchor_mode: AnchorMode,
    pub sfx_enabled: bool,
    pub mass: f32,
    pub damping: f32,
    pub breeze_sensitivity: f32,
    pub max_swing_deg: f32,
}

/// Read/write snapshot passed from `charm-app` to `StudioWindow` for multi-charm,
/// profile, and comfort settings.
#[derive(Debug, Clone)]
pub struct StudioWorkspaceState {
    pub profiles: Vec<StudioProfileSummary>,
    pub active_profile_id: String,
    pub packs: Vec<StudioPackSummary>,
    pub charms: Vec<StudioCharmSummary>,
    pub selected_charm: usize,
    pub selected_runtime_id: u64,
    pub monitor_labels: Vec<String>,
    pub fullscreen_auto_hide: bool,
    pub launch_on_startup: bool,
}

/// High-level workspace/profile actions requested by the user inside Studio.
#[derive(Debug, Clone)]
pub enum StudioCommand {
    SelectProfile(String),
    NewProfile(String),
    DuplicateProfile,
    DeleteProfile(String),
    SelectCharm(usize),
    AddCharm,
    DuplicateCharm,
    RemoveCharm(usize),
    RenameSelectedCharm(u64, String),
    SetSelectedMonitor(usize),
    SetSelectedAnchorMode(AnchorMode),
    SetSelectedSfx(bool),
    SetFullscreenAutoHide(bool),
    SetLaunchOnStartup(bool),
    ApplyPack(PathBuf),
    InstallPack(PathBuf),
    RefreshPacks,
}

/// Result emitted by `StudioWindow` for `charm-app` to synchronize the desktop overlay.
#[derive(Debug, Default)]
pub struct StudioOutcome {
    /// `true` if any charm appearance slider, chain style, or anchor changed.
    pub appearance_changed: bool,
    /// `true` if the charm or custom-link PNG texture itself changed.
    pub textures_changed: bool,
    /// Runtime ID of the charm that an import/reset targets (if different or async).
    pub imported_target_id: Option<u64>,
    /// Newly imported charm PNG path (for `profiles.json` persistence).
    pub imported_charm_path: Option<Option<PathBuf>>,
    /// Newly imported custom link PNG path (for `profiles.json` persistence).
    pub imported_link_path: Option<Option<PathBuf>>,
    /// Completed async file picker selection `(target_charm_id, import_target, path)`.
    pub picked_file: Option<(u64, ImportTarget, PathBuf)>,
    /// Profile, multi-charm, or comfort commands issued during this frame.
    pub commands: Vec<StudioCommand>,
    /// `true` if the user closed the Studio window (caller should drop `StudioWindow`).
    pub should_close: bool,
}

struct PendingFilePick {
    target_charm_id: u64,
    target: ImportTarget,
    future: Pin<Box<dyn Future<Output = Option<rfd::FileHandle>>>>,
}

struct WakeProxy(Arc<dyn Fn() + Send + Sync>);

impl Wake for WakeProxy {
    fn wake(self: Arc<Self>) {
        (self.0)();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        (self.0)();
    }
}

/// Self-contained on-demand Customizer Studio window and GPU/egui state.
///
/// Dropping this struct releases the `winit::Window`, `egui::Context`, `egui_wgpu::Renderer`,
/// offscreen preview target, and `wgpu::Device` completely.
pub struct StudioWindow {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    max_texture_dim: u32,
    egui_ctx: egui::Context,
    egui_winit: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
    scene_renderer: CharmSceneRenderer,
    preview_view: wgpu::TextureView,
    preview_tex_id: egui::TextureId,
    preview_scale: f32,
    anchor_texture: egui::TextureHandle,
    preview_physics: CharmPhysics,
    last_preview_tick: Instant,
    next_repaint_deadline: Option<Instant>,
    drop_mode: ImportTarget,
    hovered_drop_file: bool,
    pending_pick: Option<PendingFilePick>,
    wake_cb: Arc<dyn Fn() + Send + Sync>,
    new_profile_name: String,
    charm_name_buf: String,
    last_synced_runtime_id: u64,
    selected_pack_id: Option<String>,
    status_message: Option<String>,
}

impl StudioWindow {
    /// Creates and opens the on-demand Customizer Studio window.
    pub fn open(
        event_loop: &ActiveEventLoop,
        appearance: &CharmAppearance,
        wake_cb: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, RenderError> {
        let attrs = Window::default_attributes()
            .with_title("Hangiee — Customization Studio")
            .with_inner_size(LogicalSize::new(980.0, 680.0))
            .with_min_inner_size(LogicalSize::new(800.0, 560.0));
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(RenderError::CreateWindow)?,
        );

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window.clone())
            .map_err(RenderError::CreateSurface)?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            ..Default::default()
        }))
        .map_err(RenderError::RequestAdapter)?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("hangiee-studio-device"),
            required_features: wgpu::Features::empty(),
            required_limits:
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(RenderError::RequestDevice)?;

        let max_texture_dim = device.limits().max_texture_dimension_2d.max(256);
        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or(RenderError::NoCompatibleSurface)?;
        let alpha_mode = caps
            .alpha_modes
            .first()
            .copied()
            .ok_or(RenderError::NoCompatibleSurface)?;

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let egui_ctx = egui::Context::default();
        let repaint_wake = wake_cb.clone();
        let repaint_win = Arc::downgrade(&window);
        egui_ctx.set_request_repaint_callback(move |info| {
            if info.delay.is_zero() {
                if let Some(w) = repaint_win.upgrade() {
                    w.request_redraw();
                }
                repaint_wake();
            }
        });

        let egui_winit = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(max_texture_dim as usize),
        );
        let mut egui_renderer = egui_wgpu::Renderer::new(
            &device,
            format,
            egui_wgpu::RendererOptions {
                msaa_samples: 1,
                ..Default::default()
            },
        );

        let preview_scale = (window.scale_factor() as f32).clamp(1.0, 4.0);
        let preview_format = wgpu::TextureFormat::Rgba8Unorm;
        let preview_view = create_preview_view(&device, preview_format, preview_scale);
        let preview_tex_id =
            egui_renderer.register_native_texture(&device, &preview_view, wgpu::FilterMode::Linear);

        let scene_renderer = CharmSceneRenderer::new(&device, &queue, preview_format, appearance);
        let anchor_texture =
            load_egui_rgba_texture(&egui_ctx, "studio-anchor", &appearance.charm_image);

        let mut preview_physics = CharmPhysics::new(PhysicsConfig {
            anchor: Vec2::new(PREVIEW_LOGICAL_WIDTH * 0.5, 16.0),
            link_count: appearance.chain_links,
            link_length: preview_link_length(appearance.chain_links),
            charm_hook_offset: appearance.charm_hook_offset(),
            ..Default::default()
        });
        preview_physics.reset();

        window.focus_window();
        window.request_redraw();

        Ok(Self {
            window,
            surface,
            device,
            queue,
            config,
            max_texture_dim,
            egui_ctx,
            egui_winit,
            egui_renderer,
            scene_renderer,
            preview_view,
            preview_tex_id,
            preview_scale,
            anchor_texture,
            preview_physics,
            last_preview_tick: Instant::now(),
            next_repaint_deadline: None,
            drop_mode: ImportTarget::CharmPng,
            hovered_drop_file: false,
            pending_pick: None,
            wake_cb,
            new_profile_name: String::new(),
            charm_name_buf: String::new(),
            last_synced_runtime_id: 0,
            selected_pack_id: None,
            status_message: Some(
                "Drop a .charm pack or transparent PNG onto this window to customize your charm."
                    .to_string(),
            ),
        })
    }

    /// Returns the `WindowId` of this Studio window for event routing.
    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    /// Returns the underlying `winit::window::Window` reference (used for fullscreen ignore list).
    pub fn window(&self) -> &Window {
        &self.window
    }

    /// Returns the GPU `max_texture_dimension_2d` limit for PNG validation.
    pub fn max_texture_dim(&self) -> u32 {
        self.max_texture_dim
    }

    /// Brings an existing Studio window out of minimized state and focuses it.
    pub fn bring_to_front(&self) {
        self.window.set_minimized(false);
        self.window.focus_window();
        self.window.request_redraw();
    }

    /// Requests a repaint of the Studio window.
    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    /// Updates Studio's internal textures & preview physics after switching charms or profiles.
    pub fn sync_selected_charm(&mut self, appearance: &CharmAppearance) {
        self.anchor_texture =
            load_egui_rgba_texture(&self.egui_ctx, "studio-anchor", &appearance.charm_image);
        self.scene_renderer
            .set_charm_image(&self.device, &self.queue, &appearance.charm_image);
        self.scene_renderer.set_custom_link_image(
            &self.device,
            &self.queue,
            appearance.custom_segment_image.as_deref(),
        );
        self.sync_preview_physics(appearance);
        self.last_synced_runtime_id = 0;
        self.window.request_redraw();
    }

    /// Surfaces an informational or error status message in Studio's bottom status bar.
    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = Some(msg.into());
        self.window.request_redraw();
    }

    /// Returns the earliest deadline at which Studio needs a redraw (for `ControlFlow::WaitUntil`).
    pub fn next_repaint_deadline(&self) -> Option<Instant> {
        self.next_repaint_deadline
    }

    /// Polls any pending non-blocking file picker dialog and requests a redraw if due.
    pub fn poll_background(&mut self) -> StudioOutcome {
        let mut outcome = StudioOutcome::default();

        if let Some(mut pick) = self.pending_pick.take() {
            let waker = Waker::from(Arc::new(WakeProxy(self.wake_cb.clone())));
            let mut cx = Context::from_waker(&waker);
            match pick.future.as_mut().poll(&mut cx) {
                Poll::Ready(Some(handle)) => {
                    let path = handle.path().to_path_buf();
                    outcome.picked_file = Some((pick.target_charm_id, pick.target, path));
                    self.window.request_redraw();
                }
                Poll::Ready(None) => {
                    self.status_message = Some(
                        "File dialog closed (or unavailable — drag & drop a PNG anytime)."
                            .to_string(),
                    );
                    self.window.request_redraw();
                }
                Poll::Pending => {
                    self.pending_pick = Some(pick);
                }
            }
        }

        if let Some(deadline) = self.next_repaint_deadline
            && Instant::now() >= deadline
        {
            self.next_repaint_deadline = None;
            self.window.request_redraw();
        }

        outcome
    }

    /// Handles a `winit` `WindowEvent` targeted at the Studio window.
    pub fn handle_event(
        &mut self,
        event: &WindowEvent,
        appearance: &mut CharmAppearance,
        workspace: &StudioWorkspaceState,
    ) -> StudioOutcome {
        let mut outcome = StudioOutcome::default();
        let response = self.egui_winit.on_window_event(&self.window, event);
        if response.repaint {
            self.window.request_redraw();
        }

        match event {
            WindowEvent::CloseRequested => {
                outcome.should_close = true;
            }
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    self.config.width = size.width;
                    self.config.height = size.height;
                    self.surface.configure(&self.device, &self.config);
                    self.rebuild_preview_if_scale_changed();
                    self.window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.rebuild_preview_if_scale_changed();
                self.window.request_redraw();
            }
            WindowEvent::HoveredFile(_) => {
                self.hovered_drop_file = true;
                self.window.request_redraw();
            }
            WindowEvent::HoveredFileCancelled => {
                self.hovered_drop_file = false;
                self.window.request_redraw();
            }
            WindowEvent::DroppedFile(path) => {
                self.hovered_drop_file = false;
                let is_pack_ext = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    e.eq_ignore_ascii_case("charm") || e.eq_ignore_ascii_case("zip")
                });
                if is_pack_ext || path.is_dir() {
                    if path.is_dir() && !path.join("manifest.json").is_file() {
                        self.status_message = Some(
                            "Dropped folder does not contain a manifest.json charm pack."
                                .to_string(),
                        );
                    } else {
                        outcome
                            .commands
                            .push(StudioCommand::InstallPack(path.to_path_buf()));
                    }
                } else if self.import_png_path(
                    path,
                    self.drop_mode,
                    workspace.selected_runtime_id,
                    appearance,
                    &mut outcome,
                ) {
                    outcome.appearance_changed = true;
                    outcome.textures_changed = true;
                }
                self.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let frame_out = self.render_frame(appearance, workspace);
                outcome.appearance_changed |= frame_out.appearance_changed;
                outcome.textures_changed |= frame_out.textures_changed;
                outcome.commands.extend(frame_out.commands);
                if frame_out.imported_target_id.is_some() {
                    outcome.imported_target_id = frame_out.imported_target_id;
                }
                if frame_out.imported_charm_path.is_some() {
                    outcome.imported_charm_path = frame_out.imported_charm_path;
                }
                if frame_out.imported_link_path.is_some() {
                    outcome.imported_link_path = frame_out.imported_link_path;
                }
            }
            _ => {}
        }

        outcome
    }

    fn rebuild_preview_if_scale_changed(&mut self) {
        let scale = (self.window.scale_factor() as f32).clamp(1.0, 4.0);
        if (scale - self.preview_scale).abs() < 0.01 {
            return;
        }
        self.preview_scale = scale;
        self.preview_view =
            create_preview_view(&self.device, wgpu::TextureFormat::Rgba8Unorm, scale);
        self.egui_renderer.update_egui_texture_from_wgpu_texture(
            &self.device,
            &self.preview_view,
            wgpu::FilterMode::Linear,
            self.preview_tex_id,
        );
    }

    fn start_async_file_pick(&mut self, target_charm_id: u64, target: ImportTarget) {
        if self.pending_pick.is_some() {
            return;
        }
        let dialog = rfd::AsyncFileDialog::new().set_parent(&*self.window);
        let fut = match target {
            ImportTarget::CharmPack => dialog
                .add_filter("Hangiee Charm Pack (.charm / .zip)", &["charm", "zip"])
                .pick_file(),
            ImportTarget::CharmPng | ImportTarget::CustomLinkPng => {
                dialog.add_filter("PNG Image", &["png"]).pick_file()
            }
        };
        self.pending_pick = Some(PendingFilePick {
            target_charm_id,
            target,
            future: Box::pin(fut),
        });
    }

    fn import_png_path(
        &mut self,
        path: &Path,
        mode: ImportTarget,
        target_charm_id: u64,
        appearance: &mut CharmAppearance,
        outcome: &mut StudioOutcome,
    ) -> bool {
        match load_png_rgba(path, self.max_texture_dim) {
            Ok(img) => {
                outcome.imported_target_id = Some(target_charm_id);
                match mode {
                    ImportTarget::CharmPng => {
                        appearance.anchor_point = suggest_anchor_point(&img);
                        let arc = Arc::new(img);
                        self.anchor_texture =
                            load_egui_rgba_texture(&self.egui_ctx, "studio-anchor", &arc);
                        self.scene_renderer
                            .set_charm_image(&self.device, &self.queue, &arc);
                        appearance.charm_image = arc;
                        outcome.imported_charm_path = Some(Some(path.to_path_buf()));
                        self.sync_preview_physics(appearance);
                        self.status_message = Some(format!(
                            "Imported charm PNG: {}",
                            path.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("image.png")
                        ));
                    }
                    ImportTarget::CustomLinkPng => {
                        let arc = Arc::new(img);
                        self.scene_renderer.set_custom_link_image(
                            &self.device,
                            &self.queue,
                            Some(&arc),
                        );
                        appearance.custom_segment_image = Some(arc);
                        appearance.chain_style = ChainStyle::CustomSegment;
                        outcome.imported_link_path = Some(Some(path.to_path_buf()));
                        self.status_message = Some(format!(
                            "Imported custom link PNG: {}",
                            path.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("link.png")
                        ));
                    }
                    ImportTarget::CharmPack => return false,
                }
                true
            }
            Err(err) => {
                self.status_message = Some(format!("Import failed: {err}"));
                false
            }
        }
    }

    fn sync_preview_physics(&mut self, appearance: &CharmAppearance) {
        self.preview_physics.set_link_count(appearance.chain_links);
        self.preview_physics
            .set_link_length(preview_link_length(appearance.chain_links));
        self.preview_physics
            .set_charm_hook_offset(appearance.charm_hook_offset());
    }

    fn render_frame(
        &mut self,
        appearance: &mut CharmAppearance,
        workspace: &StudioWorkspaceState,
    ) -> StudioOutcome {
        let mut outcome = StudioOutcome::default();

        let now = Instant::now();
        let dt = (now - self.last_preview_tick).as_secs_f32();
        self.last_preview_tick = now;
        let preview_active = self.preview_physics.step(dt);

        let raw_input = self.egui_winit.take_egui_input(&self.window);
        let mut request_pick: Option<ImportTarget> = None;
        let mut reset_default_charm = false;
        let mut auto_detect_anchor = false;
        let mut clear_custom_link = false;
        let mut test_nudge = false;

        let full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            egui::Panel::bottom("studio_status").show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(msg) = &self.status_message {
                        ui.label(msg);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label("Changes auto-save to profiles.json");
                    });
                });
            });

            egui::Panel::right("studio_preview_panel")
                .resizable(false)
                .exact_size(370.0)
                .show(ui, |ui| {
                    ui.heading("Live Preview");
                    ui.label("Shared wgpu pipeline preview:");
                    ui.add_space(6.0);

                    let preview_size = egui::vec2(PREVIEW_LOGICAL_WIDTH, PREVIEW_LOGICAL_HEIGHT);
                    let (rect, response) =
                        ui.allocate_exact_size(preview_size, egui::Sense::click_and_drag());
                    ui.painter().image(
                        self.preview_tex_id,
                        rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );

                    if response.drag_started()
                        && let Some(pos) = response.interact_pointer_pos()
                    {
                        let local = Vec2::new(pos.x - rect.left(), pos.y - rect.top());
                        self.preview_physics.begin_grab(local, GrabTarget::Charm);
                    }
                    if response.dragged()
                        && let Some(pos) = response.interact_pointer_pos()
                    {
                        let local = Vec2::new(pos.x - rect.left(), pos.y - rect.top());
                        self.preview_physics.move_grab(local, dt.max(1.0 / 120.0));
                    }
                    if response.drag_stopped() {
                        self.preview_physics.end_grab();
                    }

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Nudge Charm").clicked() {
                            test_nudge = true;
                        }
                        ui.label("Tip: drag the charm in the preview!");
                    });

                    ui.separator();
                    ui.heading("Comfort & App");
                    let mut auto_hide = workspace.fullscreen_auto_hide;
                    if ui
                        .checkbox(&mut auto_hide, "Auto-hide in Fullscreen apps & games")
                        .changed()
                    {
                        outcome
                            .commands
                            .push(StudioCommand::SetFullscreenAutoHide(auto_hide));
                    }
                    let mut autostart = workspace.launch_on_startup;
                    if ui.checkbox(&mut autostart, "Launch on Startup").changed() {
                        outcome
                            .commands
                            .push(StudioCommand::SetLaunchOnStartup(autostart));
                    }
                });

            egui::CentralPanel::default().show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    // Profiles & Multi-Charm section
                    ui.heading("Profiles & Active Charms");
                    ui.horizontal(|ui| {
                        let active_name = workspace
                            .profiles
                            .iter()
                            .find(|p| p.id == workspace.active_profile_id)
                            .map(|p| p.name.as_str())
                            .unwrap_or("Default");
                        egui::ComboBox::from_id_salt("profile_combo")
                            .selected_text(active_name)
                            .show_ui(ui, |ui| {
                                for p in &workspace.profiles {
                                    if ui
                                        .selectable_label(
                                            p.id == workspace.active_profile_id,
                                            &p.name,
                                        )
                                        .clicked()
                                        && p.id != workspace.active_profile_id
                                    {
                                        outcome
                                            .commands
                                            .push(StudioCommand::SelectProfile(p.id.clone()));
                                    }
                                }
                            });
                        if ui.button("Duplicate").clicked() {
                            outcome.commands.push(StudioCommand::DuplicateProfile);
                        }
                        if workspace.profiles.len() > 1 && ui.button("Delete").clicked() {
                            outcome.commands.push(StudioCommand::DeleteProfile(
                                workspace.active_profile_id.clone(),
                            ));
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.new_profile_name)
                                .hint_text("New profile name...")
                                .desired_width(160.0),
                        );
                        let can_save_new = !self.new_profile_name.trim().is_empty();
                        if ui
                            .add_enabled(can_save_new, egui::Button::new("+ Save as New Profile"))
                            .clicked()
                        {
                            let name = std::mem::take(&mut self.new_profile_name);
                            outcome.commands.push(StudioCommand::NewProfile(name));
                        }
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let selected_label = workspace
                            .charms
                            .get(workspace.selected_charm)
                            .map(|c| format!("{}: {}", workspace.selected_charm + 1, c.name))
                            .unwrap_or_else(|| "Charm 1".to_string());
                        egui::ComboBox::from_label("Editing Charm")
                            .selected_text(selected_label)
                            .show_ui(ui, |ui| {
                                for (idx, c) in workspace.charms.iter().enumerate() {
                                    if ui
                                        .selectable_label(
                                            idx == workspace.selected_charm,
                                            format!("{}: {}", idx + 1, c.name),
                                        )
                                        .clicked()
                                        && idx != workspace.selected_charm
                                    {
                                        outcome.commands.push(StudioCommand::SelectCharm(idx));
                                    }
                                }
                            });
                        if ui.button("+ Add Charm").clicked() {
                            outcome.commands.push(StudioCommand::AddCharm);
                        }
                        if ui.button("Duplicate").clicked() {
                            outcome.commands.push(StudioCommand::DuplicateCharm);
                        }
                        if workspace.charms.len() > 1 && ui.button("Remove").clicked() {
                            outcome
                                .commands
                                .push(StudioCommand::RemoveCharm(workspace.selected_charm));
                        }
                    });

                    if let Some(sel) = workspace.charms.get(workspace.selected_charm) {
                        let cfg = self.preview_physics.config();
                        if (cfg.charm_mass - sel.mass).abs() > 1e-4
                            || (cfg.damping - sel.damping).abs() > 1e-4
                            || (cfg.breeze_sensitivity - sel.breeze_sensitivity).abs() > 1e-4
                            || (cfg.max_swing_deg - sel.max_swing_deg).abs() > 1e-3
                        {
                            self.preview_physics.set_tuning(
                                sel.mass,
                                sel.damping,
                                sel.breeze_sensitivity,
                                sel.max_swing_deg,
                            );
                        }
                        if self.last_synced_runtime_id != workspace.selected_runtime_id {
                            self.charm_name_buf = sel.name.clone();
                            self.last_synced_runtime_id = workspace.selected_runtime_id;
                        }
                        ui.horizontal(|ui| {
                            ui.label("Charm Name:");
                            let name_resp = ui.add(
                                egui::TextEdit::singleline(&mut self.charm_name_buf)
                                    .desired_width(180.0),
                            );
                            let enter_pressed = name_resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if (name_resp.lost_focus() || enter_pressed)
                                && self.charm_name_buf.trim() != sel.name
                            {
                                let trimmed = self.charm_name_buf.trim().to_string();
                                if trimmed.is_empty() {
                                    self.charm_name_buf = sel.name.clone();
                                } else {
                                    self.charm_name_buf = trimmed.clone();
                                    outcome.commands.push(StudioCommand::RenameSelectedCharm(
                                        workspace.selected_runtime_id,
                                        trimmed,
                                    ));
                                }
                            }
                        });

                        ui.horizontal(|ui| {
                            let mon_label = workspace
                                .monitor_labels
                                .get(sel.monitor_index)
                                .cloned()
                                .unwrap_or_else(|| format!("Monitor {}", sel.monitor_index + 1));
                            egui::ComboBox::from_label("Monitor")
                                .selected_text(mon_label)
                                .show_ui(ui, |ui| {
                                    for (idx, label) in workspace.monitor_labels.iter().enumerate()
                                    {
                                        if ui
                                            .selectable_label(idx == sel.monitor_index, label)
                                            .clicked()
                                            && idx != sel.monitor_index
                                        {
                                            outcome
                                                .commands
                                                .push(StudioCommand::SetSelectedMonitor(idx));
                                        }
                                    }
                                });

                            let mut mode = sel.anchor_mode;
                            ui.label("Placement:");
                            if ui
                                .selectable_value(&mut mode, AnchorMode::TopEdge, "Top Edge")
                                .clicked()
                                && mode != sel.anchor_mode
                            {
                                outcome
                                    .commands
                                    .push(StudioCommand::SetSelectedAnchorMode(mode));
                            }
                            if ui
                                .selectable_value(
                                    &mut mode,
                                    AnchorMode::PinAnywhere,
                                    "Pin Anywhere",
                                )
                                .clicked()
                                && mode != sel.anchor_mode
                            {
                                outcome
                                    .commands
                                    .push(StudioCommand::SetSelectedAnchorMode(mode));
                            }
                        });

                        let mut sfx = sel.sfx_enabled;
                        if ui
                            .checkbox(&mut sfx, "Subtle Clink / Chime SFX (per charm)")
                            .changed()
                        {
                            outcome.commands.push(StudioCommand::SetSelectedSfx(sfx));
                        }
                    }

                    ui.separator();
                    ui.heading("Starter & Installed .charm Packs");
                    if !workspace.packs.is_empty() {
                        let selected_idx = self
                            .selected_pack_id
                            .as_ref()
                            .and_then(|id| workspace.packs.iter().position(|p| &p.id == id))
                            .unwrap_or(0);
                        let cur_pack = &workspace.packs[selected_idx];
                        if self.selected_pack_id.as_deref() != Some(cur_pack.id.as_str()) {
                            self.selected_pack_id = Some(cur_pack.id.clone());
                        }
                        let cur_label = format!(
                            "{} — by {} [{}]",
                            cur_pack.name, cur_pack.author, cur_pack.source_label
                        );
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("charm_pack_combo")
                                .selected_text(cur_label)
                                .show_ui(ui, |ui| {
                                    for p in &workspace.packs {
                                        let label = format!(
                                            "{} — by {} [{} v{}]",
                                            p.name, p.author, p.source_label, p.version
                                        );
                                        if ui
                                            .selectable_label(
                                                self.selected_pack_id.as_deref()
                                                    == Some(p.id.as_str()),
                                                label,
                                            )
                                            .clicked()
                                        {
                                            self.selected_pack_id = Some(p.id.clone());
                                        }
                                    }
                                });
                            if ui.button("Apply Pack").clicked() {
                                outcome
                                    .commands
                                    .push(StudioCommand::ApplyPack(cur_pack.path.clone()));
                            }
                        });
                    } else {
                        ui.label("No .charm packs discovered yet.");
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Install .charm Pack...").clicked() {
                            request_pick = Some(ImportTarget::CharmPack);
                        }
                        if ui.button("Refresh Packs").clicked() {
                            outcome.commands.push(StudioCommand::RefreshPacks);
                        }
                    });

                    ui.separator();
                    ui.heading("Charm Importer & Hook Anchor");
                    if self.hovered_drop_file {
                        ui.colored_label(
                            egui::Color32::LIGHT_BLUE,
                            "Release file to import PNG or install .charm pack...",
                        );
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Import Charm PNG...").clicked() {
                            request_pick = Some(ImportTarget::CharmPng);
                        }
                        if ui.button("Reset to Evil Eye").clicked() {
                            reset_default_charm = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Drag & drop target:");
                        ui.selectable_value(
                            &mut self.drop_mode,
                            ImportTarget::CharmPng,
                            "Charm PNG",
                        );
                        ui.selectable_value(
                            &mut self.drop_mode,
                            ImportTarget::CustomLinkPng,
                            "Custom Link PNG",
                        );
                    });

                    ui.add_space(6.0);
                    ui.label("Click or drag on the charm below to set the keyring/hook point:");

                    let editor_size = egui::vec2(ANCHOR_EDITOR_BOX, ANCHOR_EDITOR_BOX);
                    let (ed_rect, ed_resp) =
                        ui.allocate_exact_size(editor_size, egui::Sense::click_and_drag());
                    draw_checkerboard(ui.painter(), ed_rect);

                    let img_rect = fit_aspect_rect(ed_rect, appearance.charm_image.dimensions());
                    ui.painter().image(
                        self.anchor_texture.id(),
                        img_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );

                    if (ed_resp.drag_started()
                        || ed_resp.dragged()
                        || ed_resp.clicked()
                        || ed_resp.is_pointer_button_down_on())
                        && let Some(pos) = ed_resp.interact_pointer_pos()
                    {
                        let nx = ((pos.x - img_rect.left()) / img_rect.width()).clamp(0.0, 1.0);
                        let ny = ((pos.y - img_rect.top()) / img_rect.height()).clamp(0.0, 1.0);
                        appearance.anchor_point = Vec2::new(nx, ny);
                        outcome.appearance_changed = true;
                    }

                    let ax = img_rect.left() + appearance.anchor_point.x * img_rect.width();
                    let ay = img_rect.top() + appearance.anchor_point.y * img_rect.height();
                    let center = egui::pos2(ax, ay);
                    ui.painter().circle_stroke(
                        center,
                        7.0,
                        egui::Stroke::new(2.0, egui::Color32::GOLD),
                    );
                    ui.painter().line_segment(
                        [egui::pos2(ax - 11.0, ay), egui::pos2(ax + 11.0, ay)],
                        egui::Stroke::new(1.5, egui::Color32::WHITE),
                    );
                    ui.painter().line_segment(
                        [egui::pos2(ax, ay - 11.0), egui::pos2(ax, ay + 11.0)],
                        egui::Stroke::new(1.5, egui::Color32::WHITE),
                    );

                    ui.horizontal(|ui| {
                        ui.label(format!(
                            "Anchor: ({:.2}, {:.2})",
                            appearance.anchor_point.x, appearance.anchor_point.y
                        ));
                        if ui.button("Auto-Detect Hook").clicked() {
                            auto_detect_anchor = true;
                        }
                        if ui.button("Copy Coords").clicked() {
                            let coords = format!(
                                r#""anchorPoint": {{ "x": {:.2}, "y": {:.2} }}"#,
                                appearance.anchor_point.x, appearance.anchor_point.y
                            );
                            ui.ctx().copy_text(coords);
                            self.status_message = Some(
                                "Copied anchorPoint JSON coordinates to clipboard.".to_string(),
                            );
                        }
                    });

                    ui.separator();
                    ui.heading("Chain & Clasp");

                    egui::ComboBox::from_label("Chain Style")
                        .selected_text(appearance.chain_style.label())
                        .show_ui(ui, |ui| {
                            for style in ChainStyle::ALL {
                                if ui
                                    .selectable_value(
                                        &mut appearance.chain_style,
                                        style,
                                        style.label(),
                                    )
                                    .changed()
                                {
                                    outcome.appearance_changed = true;
                                }
                            }
                        });

                    if appearance.chain_style == ChainStyle::CustomSegment {
                        ui.horizontal(|ui| {
                            if ui.button("Import Link PNG...").clicked() {
                                request_pick = Some(ImportTarget::CustomLinkPng);
                            }
                            if appearance.custom_segment_image.is_some()
                                && ui.button("Clear Link PNG").clicked()
                            {
                                clear_custom_link = true;
                            }
                        });
                        if ui
                            .checkbox(&mut appearance.tint_custom_segment, "Tint Custom Link")
                            .changed()
                        {
                            outcome.appearance_changed = true;
                        }
                        if appearance.custom_segment_image.is_none() {
                            ui.colored_label(
                                egui::Color32::YELLOW,
                                "No custom link PNG loaded yet (showing fallback metal links).",
                            );
                        }
                    }

                    egui::ComboBox::from_label("Clasp Style")
                        .selected_text(appearance.clasp_style.label())
                        .show_ui(ui, |ui| {
                            for clasp in ClaspStyle::ALL {
                                if ui
                                    .selectable_value(
                                        &mut appearance.clasp_style,
                                        clasp,
                                        clasp.label(),
                                    )
                                    .changed()
                                {
                                    outcome.appearance_changed = true;
                                }
                            }
                        });

                    let mut links = appearance.chain_links as u32;
                    if ui
                        .add(egui::Slider::new(&mut links, 2..=24).text("Chain Length (links)"))
                        .changed()
                    {
                        appearance.chain_links = links as usize;
                        outcome.appearance_changed = true;
                    }

                    if ui
                        .add(
                            egui::Slider::new(&mut appearance.chain_thickness, 0.4..=2.5)
                                .text("Thickness"),
                        )
                        .changed()
                    {
                        outcome.appearance_changed = true;
                    }

                    ui.horizontal(|ui| {
                        ui.label("Color Tint:");
                        let mut srgba = egui::Color32::from_rgba_unmultiplied(
                            (appearance.chain_color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                            (appearance.chain_color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                            (appearance.chain_color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                            (appearance.chain_color[3].clamp(0.0, 1.0) * 255.0).round() as u8,
                        );
                        if egui::color_picker::color_edit_button_srgba(
                            ui,
                            &mut srgba,
                            egui::color_picker::Alpha::OnlyBlend,
                        )
                        .changed()
                        {
                            appearance.chain_color = [
                                srgba.r() as f32 / 255.0,
                                srgba.g() as f32 / 255.0,
                                srgba.b() as f32 / 255.0,
                                srgba.a() as f32 / 255.0,
                            ];
                            outcome.appearance_changed = true;
                        }
                    });

                    ui.separator();
                    ui.heading("Charm Visuals");

                    if ui
                        .add(
                            egui::Slider::new(&mut appearance.scale, 0.25..=3.0)
                                .text("Charm Scale"),
                        )
                        .changed()
                    {
                        outcome.appearance_changed = true;
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut appearance.drop_shadow, 0.0..=1.0)
                                .text("Soft Drop Shadow"),
                        )
                        .changed()
                    {
                        outcome.appearance_changed = true;
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut appearance.sheen, 0.0..=1.0).text("Gloss Sheen"),
                        )
                        .changed()
                    {
                        outcome.appearance_changed = true;
                    }
                });
            });
        });

        if let Some(target) = request_pick {
            self.start_async_file_pick(workspace.selected_runtime_id, target);
        }
        if auto_detect_anchor {
            appearance.anchor_point = suggest_anchor_point(&appearance.charm_image);
            outcome.appearance_changed = true;
        }
        if reset_default_charm {
            let starter = Arc::new(generate_starter_evil_eye_charm());
            appearance.charm_image = starter.clone();
            appearance.anchor_point = Vec2::new(0.5, 0.14);
            self.anchor_texture = load_egui_rgba_texture(&self.egui_ctx, "studio-anchor", &starter);
            self.scene_renderer
                .set_charm_image(&self.device, &self.queue, &starter);
            outcome.imported_target_id = Some(workspace.selected_runtime_id);
            outcome.imported_charm_path = Some(None);
            outcome.appearance_changed = true;
            outcome.textures_changed = true;
            self.status_message = Some("Reset charm to starter Evil Eye.".to_string());
        }
        if clear_custom_link {
            appearance.custom_segment_image = None;
            self.scene_renderer
                .set_custom_link_image(&self.device, &self.queue, None);
            outcome.imported_target_id = Some(workspace.selected_runtime_id);
            outcome.imported_link_path = Some(None);
            outcome.appearance_changed = true;
            outcome.textures_changed = true;
        }
        if test_nudge {
            let center = self.preview_physics.charm_center();
            self.preview_physics
                .apply_breeze(center, Vec2::new(55.0, -5.0), 1.0 / 60.0);
        }
        if outcome.appearance_changed {
            self.sync_preview_physics(appearance);
        }

        let egui_delay = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);
        let preview_still_active = !self.preview_physics.is_settled();
        if preview_active || preview_still_active || test_nudge {
            self.next_repaint_deadline = Some(Instant::now() + Duration::from_millis(16));
        } else if egui_delay.is_zero() {
            self.next_repaint_deadline = Some(Instant::now());
        } else if egui_delay < Duration::from_secs(60) {
            self.next_repaint_deadline = Some(Instant::now() + egui_delay);
        } else {
            self.next_repaint_deadline = None;
        }

        self.egui_winit
            .handle_platform_output(&self.window, full_output.platform_output);

        let paint_jobs = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let screen_desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point: full_output.pixels_per_point,
        };

        for (id, deltas) in &full_output.textures_delta.set {
            for delta in deltas {
                self.egui_renderer
                    .update_texture(&self.device, &self.queue, *id, delta);
            }
        }

        let acquire = self.surface.get_current_texture();
        match acquire {
            wgpu::CurrentSurfaceTexture::Success(output) => {
                self.submit_studio_frame(output, false, appearance, &paint_jobs, &screen_desc);
            }
            wgpu::CurrentSurfaceTexture::Suboptimal(output) => {
                self.submit_studio_frame(output, true, appearance, &paint_jobs, &screen_desc);
            }
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                self.window.request_redraw();
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {}
            wgpu::CurrentSurfaceTexture::Validation => {
                log::warn!("studio surface validation error");
            }
        }

        for id in &full_output.textures_delta.free {
            self.egui_renderer.free_texture(id);
        }

        outcome
    }

    fn submit_studio_frame(
        &mut self,
        output: wgpu::SurfaceTexture,
        suboptimal: bool,
        appearance: &CharmAppearance,
        paint_jobs: &[egui::epaint::ClippedPrimitive],
        screen_desc: &egui_wgpu::ScreenDescriptor,
    ) {
        let swapchain_view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("studio-render-encoder"),
            });

        self.scene_renderer.render_to_view(
            &self.device,
            &self.queue,
            &mut encoder,
            &self.preview_view,
            wgpu::Color {
                r: 0.094,
                g: 0.106,
                b: 0.141,
                a: 1.0,
            },
            Vec2::new(PREVIEW_LOGICAL_WIDTH, PREVIEW_LOGICAL_HEIGHT),
            &self.preview_physics,
            appearance,
        );

        let extra_cmds = self.egui_renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut encoder,
            paint_jobs,
            screen_desc,
        );

        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("studio-egui-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &swapchain_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut pass = pass.forget_lifetime();
            self.egui_renderer
                .render(&mut pass, paint_jobs, screen_desc);
        }

        drop(swapchain_view);
        let mut submits = extra_cmds;
        submits.push(encoder.finish());
        self.queue.submit(submits);
        self.queue.present(output);
        if suboptimal {
            self.surface.configure(&self.device, &self.config);
        }
    }
}

fn create_preview_view(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    scale: f32,
) -> wgpu::TextureView {
    let width = ((PREVIEW_LOGICAL_WIDTH * scale).round() as u32).max(1);
    let height = ((PREVIEW_LOGICAL_HEIGHT * scale).round() as u32).max(1);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("studio-preview-rt"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn preview_link_length(link_count: usize) -> f32 {
    let total_budget = 210.0f32;
    (total_budget / link_count.max(1) as f32).clamp(8.5, 16.0)
}

fn fit_aspect_rect(bounds: egui::Rect, (w, h): (u32, u32)) -> egui::Rect {
    let iw = w.max(1) as f32;
    let ih = h.max(1) as f32;
    let scale = (bounds.width() / iw).min(bounds.height() / ih);
    let size = egui::vec2(iw * scale, ih * scale);
    egui::Rect::from_center_size(bounds.center(), size)
}

/// Decodes an image file (PNG) into a validated `RgbaImage` within `max_dim`.
pub fn load_png_rgba(path: &Path, max_dim: u32) -> Result<RgbaImage, String> {
    let limit = max_dim.clamp(1, 4096);
    let mut reader = image::ImageReader::open(path)
        .map_err(|e| format!("unable to open {}: {e}", path.display()))?
        .with_guessed_format()
        .map_err(|e| format!("unrecognized image format: {e}"))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(limit);
    limits.max_image_height = Some(limit);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);

    let dyn_img = reader
        .decode()
        .map_err(|e| format!("unable to decode image: {e}"))?;
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err("image has zero dimensions".to_string());
    }
    if w > limit || h > limit {
        return Err(format!("image too large ({w}x{h}; max {limit}x{limit})"));
    }
    Ok(rgba)
}

fn load_egui_rgba_texture(ctx: &egui::Context, name: &str, img: &RgbaImage) -> egui::TextureHandle {
    let (w, h) = img.dimensions();
    let color_img =
        egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    ctx.load_texture(name, color_img, egui::TextureOptions::LINEAR)
}

fn draw_checkerboard(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect, 6.0, egui::Color32::from_rgb(38, 41, 48));
    let cell = 16.0;
    let cols = (rect.width() / cell).ceil() as i32;
    let rows = (rect.height() / cell).ceil() as i32;
    let light = egui::Color32::from_rgb(56, 60, 70);
    for r in 0..rows {
        for c in 0..cols {
            if (r + c) % 2 == 0 {
                let min = egui::pos2(rect.left() + c as f32 * cell, rect.top() + r as f32 * cell);
                let max = egui::pos2(
                    (min.x + cell).min(rect.right()),
                    (min.y + cell).min(rect.bottom()),
                );
                painter.rect_filled(egui::Rect::from_min_max(min, max), 0.0, light);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_png_rgba_rejects_missing_file() {
        let err = load_png_rgba(Path::new("does_not_exist_hangiee.png"), 2048).unwrap_err();
        assert!(err.contains("unable to open"));
    }

    #[test]
    fn load_png_rgba_roundtrips_valid_png() {
        let temp_path = std::env::temp_dir().join("hangiee_studio_test_charm.png");
        let img = RgbaImage::from_pixel(16, 16, image::Rgba([12, 34, 56, 255]));
        img.save(&temp_path).expect("write temp png");
        let loaded = load_png_rgba(&temp_path, 2048).expect("decode temp png");
        let _ = std::fs::remove_file(&temp_path);
        assert_eq!(loaded.dimensions(), (16, 16));
        assert_eq!(loaded.get_pixel(0, 0).0, [12, 34, 56, 255]);
    }

    #[test]
    fn fit_aspect_rect_preserves_non_square_aspect_ratio() {
        let box_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(176.0, 176.0));
        let fitted = fit_aspect_rect(box_rect, (200, 100));
        assert!((fitted.width() - 176.0).abs() < 1e-4);
        assert!((fitted.height() - 88.0).abs() < 1e-4);
    }
}

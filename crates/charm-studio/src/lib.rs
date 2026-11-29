//! On-demand `egui` Customizer Studio window that unloads completely when closed.

use charm_physics::{AnchorMode, CharmPhysics, GrabTarget, PhysicsConfig};
use charm_render::{
    ChainStyle, CharmAppearance, CharmSceneRenderer, ClaspStyle, RenderError, SharedGpuContext,
    chain_link_length_scaled, generate_starter_evil_eye_charm, suggest_anchor_point,
};
use glam::Vec2;
use image::{RgbaImage, imageops::FilterType};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

const PREVIEW_LOGICAL_WIDTH: f32 = 340.0;
const PREVIEW_LOGICAL_HEIGHT: f32 = 430.0;
const ANCHOR_EDITOR_BOX: f32 = 176.0;
const MIN_STUDIO_FRAME_INTERVAL: Duration = Duration::from_millis(16);
const APP_LOGO_PNG: &[u8] = include_bytes!("../../../assets/logo/hangiee-logo.png");

fn decode_logo_rgba(target_size: Option<u32>) -> Option<RgbaImage> {
    let img = image::load_from_memory_with_format(APP_LOGO_PNG, image::ImageFormat::Png).ok()?;
    Some(match target_size {
        Some(sz) => img.resize_exact(sz, sz, FilterType::Lanczos3).to_rgba8(),
        None => img.to_rgba8(),
    })
}

/// Decodes the bundled Hangiee logo PNG resized cleanly to `size` x `size` RGBA bytes.
pub fn app_logo_rgba(size: u32) -> Option<Vec<u8>> {
    let size = size.max(1);
    decode_logo_rgba(Some(size)).map(RgbaImage::into_raw)
}

fn load_studio_window_icon() -> Option<winit::window::Icon> {
    let rgba = app_logo_rgba(64)?;
    winit::window::Icon::from_rgba(rgba, 64, 64).ok()
}

/// Which asset slot an imported file targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportTarget {
    CharmPng,
    CustomLinkPng,
    CustomClaspPng,
    CharmPack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnectionTab {
    CharmHook,
    ClaspJoin,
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
    SetSelectedAnchorMode(AnchorMode),
    SetSelectedSfx(bool),
    SetFullscreenAutoHide(bool),
    SetLaunchOnStartup(bool),
    ApplyPack(PathBuf),
    InstallPack(PathBuf),
    SaveSelectedToLibrary(u64, String),
    RefreshPacks,
}

/// Result emitted by `StudioWindow` for `charm-app` to synchronize the desktop overlay.
#[derive(Debug, Default)]
pub struct StudioOutcome {
    /// `true` if any charm appearance slider, chain style, or anchor changed.
    pub appearance_changed: bool,
    /// `true` if the charm, custom-link, or custom-clasp PNG texture itself changed.
    pub textures_changed: bool,
    /// Runtime ID of the charm that an import/reset targets (if different or async).
    pub imported_target_id: Option<u64>,
    /// Newly imported charm PNG path (for `profiles.json` persistence).
    pub imported_charm_path: Option<Option<PathBuf>>,
    /// Newly imported custom link PNG path (for `profiles.json` persistence).
    pub imported_link_path: Option<Option<PathBuf>>,
    /// Newly imported custom clasp PNG path (for `profiles.json` persistence).
    pub imported_clasp_path: Option<Option<PathBuf>>,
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
    logo_texture: Option<egui::TextureHandle>,
    anchor_texture: egui::TextureHandle,
    clasp_texture: Option<egui::TextureHandle>,
    connection_tab: ConnectionTab,
    preview_physics: CharmPhysics,
    last_preview_tick: Instant,
    last_frame_presented: Instant,
    next_repaint_deadline: Option<Instant>,
    awaiting_redraw: bool,
    minimized: bool,
    occluded: bool,
    redraw_pending_since: Option<Instant>,
    egui_immediate_pending: Arc<AtomicBool>,
    in_egui_run: Arc<AtomicBool>,
    surface_retry_count: u8,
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
    /// Opens the Studio customization window with a dedicated GPU context.
    pub fn open(
        event_loop: &ActiveEventLoop,
        appearance: &CharmAppearance,
        wake_cb: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, RenderError> {
        Self::open_with_gpu(event_loop, appearance, wake_cb, None)
    }

    /// Opens the Studio customization window, reusing `shared_gpu` when compatible to avoid
    /// duplicate GPU device initialization and memory overhead.
    pub fn open_with_gpu(
        event_loop: &ActiveEventLoop,
        appearance: &CharmAppearance,
        wake_cb: Arc<dyn Fn() + Send + Sync>,
        shared_gpu: Option<&SharedGpuContext>,
    ) -> Result<Self, RenderError> {
        let mut attrs = Window::default_attributes()
            .with_title("Hangiee — Customization Studio")
            .with_inner_size(LogicalSize::new(1040.0, 720.0))
            .with_min_inner_size(LogicalSize::new(860.0, 600.0));
        if let Some(icon) = load_studio_window_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(RenderError::CreateWindow)?,
        );

        let (gpu, surface) = SharedGpuContext::attach_window(shared_gpu, window.clone())?;
        let SharedGpuContext {
            adapter,
            device,
            queue,
            ..
        } = gpu;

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

        let present_mode = [
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::AutoVsync,
        ]
        .into_iter()
        .find(|m| caps.present_modes.contains(m))
        .unwrap_or(wgpu::PresentMode::AutoVsync);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
        };
        surface.configure(&device, &config);

        let egui_ctx = egui::Context::default();
        configure_studio_theme(&egui_ctx);
        let egui_immediate_pending = Arc::new(AtomicBool::new(false));
        let in_egui_run = Arc::new(AtomicBool::new(false));
        let repaint_pending = egui_immediate_pending.clone();
        let repaint_in_run = in_egui_run.clone();
        let repaint_wake = wake_cb.clone();
        egui_ctx.set_request_repaint_callback(move |info| {
            // Do not bypass frame throttling when egui schedules a repaint during `run_ui`;
            // `viewport_output.repaint_delay` handles in-frame scheduling at <= 60 FPS.
            if info.delay.is_zero() && !repaint_in_run.load(Ordering::Acquire) {
                repaint_pending.store(true, Ordering::Release);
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
        let logo_texture = decode_logo_rgba(Some(96))
            .map(|img| load_egui_rgba_texture(&egui_ctx, "studio-app-logo", &img));
        let anchor_texture =
            load_egui_rgba_texture(&egui_ctx, "studio-anchor", &appearance.charm_image);
        let clasp_texture = appearance
            .custom_clasp_image
            .as_deref()
            .map(|img| load_egui_rgba_texture(&egui_ctx, "studio-clasp", img));

        let mut preview_physics = CharmPhysics::new(PhysicsConfig {
            anchor: Vec2::new(PREVIEW_LOGICAL_WIDTH * 0.5, 4.0),
            link_count: appearance.chain_links,
            link_length: chain_link_length_scaled(appearance.scale, appearance.chain_length_scale),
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
            logo_texture,
            anchor_texture,
            clasp_texture,
            connection_tab: ConnectionTab::CharmHook,
            preview_physics,
            last_preview_tick: Instant::now(),
            last_frame_presented: Instant::now() - MIN_STUDIO_FRAME_INTERVAL,
            next_repaint_deadline: None,
            awaiting_redraw: true,
            minimized: false,
            occluded: false,
            redraw_pending_since: None,
            egui_immediate_pending,
            in_egui_run,
            surface_retry_count: 0,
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
    pub fn bring_to_front(&mut self) {
        self.minimized = false;
        self.occluded = false;
        self.window.set_minimized(false);
        self.window.set_visible(true);
        self.window.focus_window();
        self.queue_redraw();
        self.request_redraw();
    }

    fn is_minimized(&self) -> bool {
        self.minimized
            || self.window.is_minimized().unwrap_or(false)
            || self.config.width == 0
            || self.config.height == 0
    }

    fn is_paused_hidden(&self) -> bool {
        self.occluded || self.is_minimized()
    }

    /// Marks Studio as needing a redraw on the next cooperative scheduler turn.
    pub fn request_redraw(&self) {
        self.egui_immediate_pending.store(true, Ordering::Release);
        (self.wake_cb)();
    }

    /// Flags a pending redraw synchronously inside `&mut self` event handlers.
    pub fn queue_redraw(&mut self) {
        if self.redraw_pending_since.is_none() {
            self.redraw_pending_since = Some(Instant::now());
        }
    }

    /// Returns true when Studio has a redraw waiting past the fairness threshold.
    pub fn is_redraw_overdue(&self, now: Instant) -> bool {
        self.redraw_pending_since
            .is_some_and(|since| now.duration_since(since) >= Duration::from_millis(32))
    }

    /// Updates Studio's internal textures & preview physics after switching charms or profiles.
    pub fn sync_selected_charm(&mut self, appearance: &CharmAppearance) {
        self.anchor_texture =
            load_egui_rgba_texture(&self.egui_ctx, "studio-anchor", &appearance.charm_image);
        self.clasp_texture = appearance
            .custom_clasp_image
            .as_deref()
            .map(|img| load_egui_rgba_texture(&self.egui_ctx, "studio-clasp", img));
        self.scene_renderer
            .set_charm_image(&self.device, &self.queue, &appearance.charm_image);
        self.scene_renderer.set_custom_link_image(
            &self.device,
            &self.queue,
            appearance.custom_segment_image.as_deref(),
        );
        self.scene_renderer.set_custom_clasp_image(
            &self.device,
            &self.queue,
            appearance.custom_clasp_image.as_deref(),
        );
        self.sync_preview_physics(appearance);
        self.last_synced_runtime_id = 0;
        self.queue_redraw();
    }

    /// Surfaces an informational or error status message in Studio's bottom status bar.
    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = Some(msg.into());
        self.queue_redraw();
    }

    /// Returns the earliest deadline at which Studio needs a redraw (for `ControlFlow::WaitUntil`).
    pub fn next_repaint_deadline(&self) -> Option<Instant> {
        self.next_repaint_deadline
    }

    /// Polls any pending non-blocking file picker dialog and requests a redraw if due.
    ///
    /// When `defer_redraw` is true (e.g. a desktop overlay has a `RedrawRequested` in flight),
    /// pending Studio redraws remain queued instead of flooding `WM_PAINT`.
    pub fn poll_background(&mut self, defer_redraw: bool) -> StudioOutcome {
        let mut outcome = StudioOutcome::default();

        if let Some(mut pick) = self.pending_pick.take() {
            let waker = Waker::from(Arc::new(WakeProxy(self.wake_cb.clone())));
            let mut cx = Context::from_waker(&waker);
            match pick.future.as_mut().poll(&mut cx) {
                Poll::Ready(Some(handle)) => {
                    let path = handle.path().to_path_buf();
                    outcome.picked_file = Some((pick.target_charm_id, pick.target, path));
                    self.queue_redraw();
                }
                Poll::Ready(None) => {
                    self.status_message = Some(
                        "File dialog closed (or unavailable — drag & drop a PNG anytime)."
                            .to_string(),
                    );
                    self.queue_redraw();
                }
                Poll::Pending => {
                    self.pending_pick = Some(pick);
                }
            }
        }

        if self.is_paused_hidden() {
            self.next_repaint_deadline = None;
            self.redraw_pending_since = None;
            self.egui_immediate_pending.store(false, Ordering::Release);
            return outcome;
        }

        let now = Instant::now();
        if self.egui_immediate_pending.swap(false, Ordering::AcqRel) {
            self.queue_redraw();
        }

        if let Some(deadline) = self.next_repaint_deadline
            && now >= deadline
        {
            self.next_repaint_deadline = None;
            self.queue_redraw();
        }

        let next_slot = self.last_frame_presented + MIN_STUDIO_FRAME_INTERVAL;
        if !defer_redraw && !self.awaiting_redraw && self.redraw_pending_since.is_some() {
            if now >= next_slot {
                self.redraw_pending_since = None;
                self.awaiting_redraw = true;
                self.window.request_redraw();
            } else {
                self.next_repaint_deadline = Some(
                    self.next_repaint_deadline
                        .map_or(next_slot, |d| d.min(next_slot)),
                );
            }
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
            self.queue_redraw();
        }

        match event {
            WindowEvent::CloseRequested => {
                outcome.should_close = true;
            }
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    self.minimized = false;
                    self.occluded = false;
                    self.surface_retry_count = 0;
                    self.config.width = size.width;
                    self.config.height = size.height;
                    self.surface.configure(&self.device, &self.config);
                    self.rebuild_preview_if_scale_changed();
                    self.queue_redraw();
                } else {
                    self.minimized = true;
                    self.next_repaint_deadline = None;
                    self.redraw_pending_since = None;
                    self.awaiting_redraw = false;
                    self.egui_immediate_pending.store(false, Ordering::Release);
                }
            }
            WindowEvent::Occluded(occluded) => {
                self.occluded = *occluded;
                if *occluded {
                    self.next_repaint_deadline = None;
                    self.redraw_pending_since = None;
                    self.egui_immediate_pending.store(false, Ordering::Release);
                } else if !self.is_minimized() {
                    self.queue_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.rebuild_preview_if_scale_changed();
                self.queue_redraw();
            }
            WindowEvent::HoveredFile(_) => {
                self.hovered_drop_file = true;
                self.queue_redraw();
            }
            WindowEvent::HoveredFileCancelled => {
                self.hovered_drop_file = false;
                self.queue_redraw();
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
                self.queue_redraw();
            }
            WindowEvent::RedrawRequested => {
                self.awaiting_redraw = false;
                if self.is_paused_hidden() {
                    self.next_repaint_deadline = None;
                    self.redraw_pending_since = None;
                    self.egui_immediate_pending.store(false, Ordering::Release);
                    return outcome;
                }
                self.last_frame_presented = Instant::now();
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
                if frame_out.imported_clasp_path.is_some() {
                    outcome.imported_clasp_path = frame_out.imported_clasp_path;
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
            ImportTarget::CharmPng | ImportTarget::CustomLinkPng | ImportTarget::CustomClaspPng => {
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
                            "Imported custom chain PNG: {}",
                            path.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("link.png")
                        ));
                    }
                    ImportTarget::CustomClaspPng => {
                        let arc = Arc::new(img);
                        self.clasp_texture =
                            Some(load_egui_rgba_texture(&self.egui_ctx, "studio-clasp", &arc));
                        self.scene_renderer.set_custom_clasp_image(
                            &self.device,
                            &self.queue,
                            Some(&arc),
                        );
                        appearance.custom_clasp_image = Some(arc);
                        appearance.clasp_style = ClaspStyle::CustomImage;
                        outcome.imported_clasp_path = Some(Some(path.to_path_buf()));
                        self.status_message = Some(format!(
                            "Imported custom clasp PNG: {}",
                            path.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("clasp.png")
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
            .set_link_length(chain_link_length_scaled(
                appearance.scale,
                appearance.chain_length_scale,
            ));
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
        let mut clear_custom_clasp = false;
        let mut test_nudge = false;

        self.in_egui_run.store(true, Ordering::Release);
        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            egui::Panel::bottom("studio_status")
                .frame(
                    egui::Frame::side_top_panel(ui.style())
                        .fill(egui::Color32::from_rgb(13, 14, 17))
                        .stroke(egui::Stroke::new(
                            1.0,
                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                        ))
                        .inner_margin(egui::Margin::symmetric(16, 6)),
                )
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if let Some(msg) = &self.status_message {
                            ui.label(
                                egui::RichText::new(msg)
                                    .small()
                                    .color(egui::Color32::from_rgb(212, 216, 224)),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new("Auto-saves to profiles.json")
                                    .small()
                                    .color(egui::Color32::from_rgb(142, 147, 158)),
                            );
                        });
                    });
                });

            egui::Panel::right("studio_preview_panel")
                .resizable(false)
                .exact_size(388.0)
                .frame(
                    egui::Frame::side_top_panel(ui.style())
                        .fill(egui::Color32::from_rgb(11, 12, 15))
                        .stroke(egui::Stroke::new(
                            1.0,
                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                        ))
                        .inner_margin(egui::Margin::symmetric(16, 14)),
                )
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new("Live Preview")
                            .strong()
                            .size(16.0)
                            .color(egui::Color32::from_rgb(245, 246, 248)),
                    );
                    ui.label(
                        egui::RichText::new("Drag the clasp or charm to test swing & proportions")
                            .small()
                            .color(egui::Color32::from_rgb(152, 157, 168)),
                    );
                    ui.add_space(10.0);

                    let preview_size = egui::vec2(PREVIEW_LOGICAL_WIDTH, PREVIEW_LOGICAL_HEIGHT);
                    let (rect, response) =
                        ui.allocate_exact_size(preview_size, egui::Sense::click_and_drag());
                    ui.painter().image(
                        self.preview_tex_id,
                        rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                    ui.painter().rect_stroke(
                        rect,
                        14.0,
                        egui::Stroke::new(
                            1.0,
                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 34),
                        ),
                        egui::StrokeKind::Inside,
                    );

                    if response.drag_started()
                        && let Some(pos) = response.interact_pointer_pos()
                    {
                        let local = Vec2::new(pos.x - rect.left(), pos.y - rect.top());
                        let target = if local.distance(self.preview_physics.anchor() + Vec2::new(0.0, 8.0)) <= 20.0 {
                            GrabTarget::Anchor
                        } else {
                            GrabTarget::Charm
                        };
                        self.preview_physics.begin_grab(local, target);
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

                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Nudge Charm").clicked() {
                            test_nudge = true;
                        }
                        ui.label(
                            egui::RichText::new("Drag the charm in the preview to test physics.")
                                .small()
                                .weak(),
                        );
                    });

                    ui.add_space(10.0);
                    section_card(ui, "Comfort & App", |ui| {
                        let mut auto_hide = workspace.fullscreen_auto_hide;
                        if ui
                            .checkbox(&mut auto_hide, "Auto-hide in fullscreen apps & games")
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
                });

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::central_panel(ui.style())
                        .fill(egui::Color32::from_rgb(9, 10, 12))
                        .inner_margin(egui::Margin::symmetric(16, 14)),
                )
                .show(ui, |ui| {
                    let panel_rect = ui.max_rect();
                    ui.painter().circle_filled(
                        egui::pos2(panel_rect.left() + 140.0, panel_rect.top() + 90.0),
                        240.0,
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 6),
                    );
                    ui.painter().circle_filled(
                        egui::pos2(panel_rect.right() - 80.0, panel_rect.bottom() - 120.0),
                        260.0,
                        egui::Color32::from_rgba_unmultiplied(210, 215, 225, 5),
                    );
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if let Some(logo) = &self.logo_texture {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Image::new((logo.id(), egui::vec2(34.0, 34.0)))
                                            .corner_radius(17.0),
                                    );
                                    ui.add_space(6.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new("Hangiee Studio")
                                                .strong()
                                                .size(16.0)
                                                .color(egui::Color32::from_rgb(245, 246, 248)),
                                        );
                                        ui.label(
                                            egui::RichText::new(
                                                "Desktop charm physics, chains & pack editor",
                                            )
                                            .small()
                                            .color(egui::Color32::from_rgb(152, 157, 168)),
                                        );
                                    });
                                });
                                ui.add_space(8.0);
                            }
                            section_card(ui, "Profiles & Active Charm", |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("Profile:");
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
                                                    outcome.commands.push(
                                                        StudioCommand::SelectProfile(p.id.clone()),
                                                    );
                                                }
                                            }
                                        });
                                    if ui.button("Duplicate").clicked() {
                                        outcome.commands.push(StudioCommand::DuplicateProfile);
                                    }
                                    if workspace.profiles.len() > 1 && ui.button("Delete").clicked()
                                    {
                                        outcome.commands.push(StudioCommand::DeleteProfile(
                                            workspace.active_profile_id.clone(),
                                        ));
                                    }
                                });

                                ui.horizontal_wrapped(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.new_profile_name)
                                            .hint_text("New profile name...")
                                            .desired_width(180.0),
                                    );
                                    let can_save_new = !self.new_profile_name.trim().is_empty();
                                    if ui
                                        .add_enabled(
                                            can_save_new,
                                            egui::Button::new("+ Save as New Profile"),
                                        )
                                        .clicked()
                                    {
                                        let name = std::mem::take(&mut self.new_profile_name);
                                        outcome.commands.push(StudioCommand::NewProfile(name));
                                    }
                                });

                                ui.add_space(4.0);
                                ui.separator();
                                ui.add_space(4.0);

                                ui.horizontal_wrapped(|ui| {
                                    ui.label("Editing Charm:");
                                    let selected_label = workspace
                                        .charms
                                        .get(workspace.selected_charm)
                                        .map(|c| {
                                            format!("{}: {}", workspace.selected_charm + 1, c.name)
                                        })
                                        .unwrap_or_else(|| "Charm 1".to_string());
                                    egui::ComboBox::from_id_salt("editing_charm_combo")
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
                                                    outcome
                                                        .commands
                                                        .push(StudioCommand::SelectCharm(idx));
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
                                        outcome.commands.push(StudioCommand::RemoveCharm(
                                            workspace.selected_charm,
                                        ));
                                    }
                                });

                                if let Some(sel) = workspace.charms.get(workspace.selected_charm) {
                                    let cfg = self.preview_physics.config();
                                    if (cfg.charm_mass - sel.mass).abs() > 1e-4
                                        || (cfg.damping - sel.damping).abs() > 1e-4
                                        || (cfg.breeze_sensitivity - sel.breeze_sensitivity).abs()
                                            > 1e-4
                                        || (cfg.max_swing_deg - sel.max_swing_deg).abs() > 1e-3
                                    {
                                        self.preview_physics.set_tuning(
                                            sel.mass,
                                            sel.damping,
                                            sel.breeze_sensitivity,
                                            sel.max_swing_deg,
                                        );
                                    }
                                    if self.last_synced_runtime_id != workspace.selected_runtime_id
                                    {
                                        self.charm_name_buf = sel.name.clone();
                                        self.last_synced_runtime_id = workspace.selected_runtime_id;
                                    }
                                    ui.horizontal_wrapped(|ui| {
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
                                                outcome.commands.push(
                                                    StudioCommand::RenameSelectedCharm(
                                                        workspace.selected_runtime_id,
                                                        trimmed,
                                                    ),
                                                );
                                            }
                                        }
                                    });

                                    ui.horizontal_wrapped(|ui| {
                                        let mut mode = sel.anchor_mode;
                                        ui.label("Placement:");
                                        if ui
                                            .selectable_value(
                                                &mut mode,
                                                AnchorMode::TopEdge,
                                                "Top Edge",
                                            )
                                            .clicked()
                                            && mode != sel.anchor_mode
                                        {
                                            outcome.commands.push(
                                                StudioCommand::SetSelectedAnchorMode(mode),
                                            );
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
                                            outcome.commands.push(
                                                StudioCommand::SetSelectedAnchorMode(mode),
                                            );
                                        }
                                        if workspace.monitor_labels.len() > 1 {
                                            let mon_label = workspace
                                                .monitor_labels
                                                .get(sel.monitor_index)
                                                .map(|s| s.as_str())
                                                .unwrap_or("Monitor");
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "• {mon_label} (drag charm across screens to move)"
                                                ))
                                                .small()
                                                .weak(),
                                            );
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
                            });

                            ui.add_space(10.0);
                            section_card(ui, "Charm Library (Default & Saved)", |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    if !workspace.packs.is_empty() {
                                        let selected_idx = self
                                            .selected_pack_id
                                            .as_ref()
                                            .and_then(|id| {
                                                workspace.packs.iter().position(|p| &p.id == id)
                                            })
                                            .unwrap_or(0);
                                        let cur_pack = &workspace.packs[selected_idx];
                                        if self.selected_pack_id.as_deref()
                                            != Some(cur_pack.id.as_str())
                                        {
                                            self.selected_pack_id = Some(cur_pack.id.clone());
                                        }
                                        let cur_label = format!(
                                            "{}  •  {}",
                                            cur_pack.name, cur_pack.source_label
                                        );
                                        egui::ComboBox::from_id_salt("charm_pack_combo")
                                            .selected_text(cur_label)
                                            .show_ui(ui, |ui| {
                                                for p in &workspace.packs {
                                                    let label = format!(
                                                        "{} — by {} [{}]",
                                                        p.name, p.author, p.source_label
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
                                        if ui.button("Apply Charm").clicked() {
                                            outcome.commands.push(StudioCommand::ApplyPack(
                                                cur_pack.path.clone(),
                                            ));
                                        }
                                    } else {
                                        ui.label("No charms in library yet.");
                                    }
                                    if ui.button("Save Current to Library").clicked() {
                                        let save_name = workspace
                                            .charms
                                            .get(workspace.selected_charm)
                                            .map(|c| c.name.clone())
                                            .unwrap_or_else(|| "Custom Charm".to_string());
                                        outcome.commands.push(
                                            StudioCommand::SaveSelectedToLibrary(
                                                workspace.selected_runtime_id,
                                                save_name,
                                            ),
                                        );
                                    }
                                    if ui.button("Install Pack...").clicked() {
                                        request_pick = Some(ImportTarget::CharmPack);
                                    }
                                    if ui.button("Refresh").clicked() {
                                        outcome.commands.push(StudioCommand::RefreshPacks);
                                    }
                                });
                            });

                            ui.add_space(10.0);
                            section_card(ui, "PNG Importer & Connection Editor", |ui| {
                                if self.hovered_drop_file {
                                    ui.colored_label(
                                        egui::Color32::WHITE,
                                        "Release file to import PNG or install .charm pack...",
                                    );
                                }
                                ui.horizontal_wrapped(|ui| {
                                    if ui.button("Import Charm PNG...").clicked() {
                                        request_pick = Some(ImportTarget::CharmPng);
                                    }
                                    if ui.button("Import Chain PNG...").clicked() {
                                        request_pick = Some(ImportTarget::CustomLinkPng);
                                    }
                                    if ui.button("Import Clasp PNG...").clicked() {
                                        request_pick = Some(ImportTarget::CustomClaspPng);
                                    }
                                    if ui.button("Reset to Evil Eye").clicked() {
                                        reset_default_charm = true;
                                    }
                                });

                                ui.horizontal_wrapped(|ui| {
                                    ui.label("Drop target:");
                                    ui.selectable_value(
                                        &mut self.drop_mode,
                                        ImportTarget::CharmPng,
                                        "Charm PNG",
                                    );
                                    ui.selectable_value(
                                        &mut self.drop_mode,
                                        ImportTarget::CustomLinkPng,
                                        "Chain PNG",
                                    );
                                    ui.selectable_value(
                                        &mut self.drop_mode,
                                        ImportTarget::CustomClaspPng,
                                        "Clasp PNG",
                                    );
                                });

                                ui.horizontal_wrapped(|ui| {
                                    ui.label("Edit Connection:");
                                    ui.selectable_value(
                                        &mut self.connection_tab,
                                        ConnectionTab::CharmHook,
                                        "Charm Hook (Bottom)",
                                    );
                                    ui.selectable_value(
                                        &mut self.connection_tab,
                                        ConnectionTab::ClaspJoin,
                                        "Clasp Join (Top)",
                                    );
                                });

                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    let editor_size =
                                        egui::vec2(ANCHOR_EDITOR_BOX, ANCHOR_EDITOR_BOX);
                                    let (ed_rect, ed_resp) = ui.allocate_exact_size(
                                        editor_size,
                                        egui::Sense::click_and_drag(),
                                    );
                                    draw_checkerboard(ui.painter(), ed_rect);
                                    ui.painter().rect_stroke(
                                        ed_rect,
                                        10.0,
                                        egui::Stroke::new(
                                            1.0,
                                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 36),
                                        ),
                                        egui::StrokeKind::Inside,
                                    );

                                    match self.connection_tab {
                                        ConnectionTab::CharmHook => {
                                            let img_rect = fit_aspect_rect(
                                                ed_rect,
                                                appearance.charm_image.dimensions(),
                                            );
                                            ui.painter().image(
                                                self.anchor_texture.id(),
                                                img_rect,
                                                egui::Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                egui::Color32::WHITE,
                                            );

                                            if (ed_resp.drag_started()
                                                || ed_resp.dragged()
                                                || ed_resp.clicked()
                                                || ed_resp.is_pointer_button_down_on())
                                                && let Some(pos) = ed_resp.interact_pointer_pos()
                                            {
                                                let nx = ((pos.x - img_rect.left())
                                                    / img_rect.width())
                                                .clamp(0.0, 1.0);
                                                let ny = ((pos.y - img_rect.top())
                                                    / img_rect.height())
                                                .clamp(0.0, 1.0);
                                                appearance.anchor_point = Vec2::new(nx, ny);
                                                outcome.appearance_changed = true;
                                            }

                                            let ax = img_rect.left()
                                                + appearance.anchor_point.x * img_rect.width();
                                            let ay = img_rect.top()
                                                + appearance.anchor_point.y * img_rect.height();
                                            let center = egui::pos2(ax, ay);
                                            let stub_top = (ay - 18.0).max(ed_rect.top());
                                            if ay > stub_top + 1.0 {
                                                ui.painter().line_segment(
                                                    [egui::pos2(ax, stub_top), center],
                                                    egui::Stroke::new(2.0, egui::Color32::WHITE),
                                                );
                                            }
                                            ui.painter().circle_stroke(
                                                center,
                                                7.0,
                                                egui::Stroke::new(2.5, egui::Color32::BLACK),
                                            );
                                            ui.painter().circle_stroke(
                                                center,
                                                6.0,
                                                egui::Stroke::new(1.5, egui::Color32::WHITE),
                                            );
                                            ui.painter().line_segment(
                                                [egui::pos2(ax - 9.0, ay), egui::pos2(ax + 9.0, ay)],
                                                egui::Stroke::new(1.5, egui::Color32::WHITE),
                                            );
                                            ui.painter().line_segment(
                                                [egui::pos2(ax, ay - 9.0), egui::pos2(ax, ay + 9.0)],
                                                egui::Stroke::new(1.5, egui::Color32::WHITE),
                                            );
                                        }
                                        ConnectionTab::ClaspJoin => {
                                            if let (Some(clasp_tex), Some(clasp_img)) = (
                                                &self.clasp_texture,
                                                &appearance.custom_clasp_image,
                                            ) {
                                                let img_rect = fit_aspect_rect(
                                                    ed_rect,
                                                    clasp_img.dimensions(),
                                                );
                                                ui.painter().image(
                                                    clasp_tex.id(),
                                                    img_rect,
                                                    egui::Rect::from_min_max(
                                                        egui::pos2(0.0, 0.0),
                                                        egui::pos2(1.0, 1.0),
                                                    ),
                                                    egui::Color32::WHITE,
                                                );

                                                if (ed_resp.drag_started()
                                                    || ed_resp.dragged()
                                                    || ed_resp.clicked()
                                                    || ed_resp.is_pointer_button_down_on())
                                                    && let Some(pos) =
                                                        ed_resp.interact_pointer_pos()
                                                {
                                                    let nx = ((pos.x - img_rect.left())
                                                        / img_rect.width())
                                                    .clamp(0.0, 1.0);
                                                    let ny = ((pos.y - img_rect.top())
                                                        / img_rect.height())
                                                    .clamp(0.0, 1.0);
                                                    appearance.clasp_anchor_point =
                                                        Vec2::new(nx, ny);
                                                    outcome.appearance_changed = true;
                                                }

                                                let jx = img_rect.left()
                                                    + appearance.clasp_anchor_point.x
                                                        * img_rect.width();
                                                let jy = img_rect.top()
                                                    + appearance.clasp_anchor_point.y
                                                        * img_rect.height();
                                                let center = egui::pos2(jx, jy);
                                                let stub_bot = (jy + 18.0).min(ed_rect.bottom());
                                                if stub_bot > jy + 1.0 {
                                                    ui.painter().line_segment(
                                                        [center, egui::pos2(jx, stub_bot)],
                                                        egui::Stroke::new(2.0, egui::Color32::WHITE),
                                                    );
                                                }
                                                ui.painter().circle_stroke(
                                                    center,
                                                    7.0,
                                                    egui::Stroke::new(2.5, egui::Color32::BLACK),
                                                );
                                                ui.painter().circle_stroke(
                                                    center,
                                                    6.0,
                                                    egui::Stroke::new(1.5, egui::Color32::WHITE),
                                                );
                                            } else {
                                                ui.painter().text(
                                                    ed_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    "No custom clasp PNG\n(using built-in clasp)",
                                                    egui::FontId::proportional(12.5),
                                                    egui::Color32::from_rgb(175, 180, 190),
                                                );
                                            }
                                        }
                                    }

                                    ui.add_space(12.0);
                                    ui.vertical(|ui| {
                                        let disp = appearance.charm_display_size();
                                        match self.connection_tab {
                                            ConnectionTab::CharmHook => {
                                                ui.label(
                                                    egui::RichText::new(
                                                        "Click or drag to place where the chain hooks onto your charm PNG.",
                                                    )
                                                    .color(egui::Color32::from_rgb(162, 167, 178)),
                                                );
                                                ui.add_space(4.0);
                                                ui.label(format!(
                                                    "Hook: ({:.2}, {:.2})  •  Size: {:.0}×{:.0} px",
                                                    appearance.anchor_point.x,
                                                    appearance.anchor_point.y,
                                                    disp.x,
                                                    disp.y,
                                                ));
                                                ui.add_space(4.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    if ui.button("Auto-Detect").clicked() {
                                                        auto_detect_anchor = true;
                                                    }
                                                    if ui.button("Center X").clicked() {
                                                        appearance.anchor_point.x = 0.5;
                                                        outcome.appearance_changed = true;
                                                    }
                                                    if ui.button("Copy Coords").clicked() {
                                                        let coords = format!(
                                                            r#""anchorPoint": {{ "x": {:.2}, "y": {:.2} }}"#,
                                                            appearance.anchor_point.x,
                                                            appearance.anchor_point.y
                                                        );
                                                        ui.ctx().copy_text(coords);
                                                        self.status_message = Some(
                                                            "Copied anchorPoint JSON coordinates."
                                                                .to_string(),
                                                        );
                                                    }
                                                });
                                            }
                                            ConnectionTab::ClaspJoin => {
                                                ui.label(
                                                    egui::RichText::new(
                                                        "Click or drag on your clasp PNG where the chain begins.",
                                                    )
                                                    .color(egui::Color32::from_rgb(162, 167, 178)),
                                                );
                                                ui.add_space(4.0);
                                                ui.label(format!(
                                                    "Clasp Join: ({:.2}, {:.2})",
                                                    appearance.clasp_anchor_point.x,
                                                    appearance.clasp_anchor_point.y,
                                                ));
                                                ui.add_space(4.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    if ui.button("Import Clasp PNG...").clicked() {
                                                        request_pick =
                                                            Some(ImportTarget::CustomClaspPng);
                                                    }
                                                    if ui.button("Default Join").clicked() {
                                                        appearance.clasp_anchor_point =
                                                            Vec2::new(0.5, 0.85);
                                                        outcome.appearance_changed = true;
                                                    }
                                                });
                                            }
                                        }

                                        ui.add_space(8.0);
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
                                                egui::Slider::new(
                                                    &mut appearance.drop_shadow,
                                                    0.0..=1.0,
                                                )
                                                .text("Drop Shadow"),
                                            )
                                            .changed()
                                        {
                                            outcome.appearance_changed = true;
                                        }
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut appearance.sheen, 0.0..=1.0)
                                                    .text("Gloss Sheen"),
                                            )
                                            .changed()
                                        {
                                            outcome.appearance_changed = true;
                                        }
                                    });
                                });
                            });

                            ui.add_space(10.0);
                            section_card(ui, "Chain, Length & Clasp", |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("Chain Style:");
                                    egui::ComboBox::from_id_salt("chain_style_combo")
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

                                    ui.label("Clasp Style:");
                                    egui::ComboBox::from_id_salt("clasp_style_combo")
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
                                });

                                if appearance.chain_style == ChainStyle::CustomSegment {
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.button("Import Chain PNG...").clicked() {
                                            request_pick = Some(ImportTarget::CustomLinkPng);
                                        }
                                        if appearance.custom_segment_image.is_some()
                                            && ui.button("Clear Chain PNG").clicked()
                                        {
                                            clear_custom_link = true;
                                        }
                                        if ui
                                            .checkbox(
                                                &mut appearance.tint_custom_segment,
                                                "Tint Custom Chain",
                                            )
                                            .changed()
                                        {
                                            outcome.appearance_changed = true;
                                        }
                                    });
                                    if appearance.custom_segment_image.is_none() {
                                        ui.label(
                                            egui::RichText::new(
                                                "No custom chain PNG loaded yet (falling back to metal links).",
                                            )
                                            .small()
                                            .color(egui::Color32::from_rgb(198, 202, 210)),
                                        );
                                    }
                                }

                                if appearance.clasp_style == ClaspStyle::CustomImage {
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.button("Import Clasp PNG...").clicked() {
                                            request_pick = Some(ImportTarget::CustomClaspPng);
                                        }
                                        if appearance.custom_clasp_image.is_some()
                                            && ui.button("Clear Clasp PNG").clicked()
                                        {
                                            clear_custom_clasp = true;
                                        }
                                        if ui
                                            .checkbox(
                                                &mut appearance.tint_custom_clasp,
                                                "Tint Custom Clasp",
                                            )
                                            .changed()
                                        {
                                            outcome.appearance_changed = true;
                                        }
                                    });
                                    if appearance.custom_clasp_image.is_none() {
                                        ui.label(
                                            egui::RichText::new(
                                                "No custom clasp PNG loaded yet (direct chain pin).",
                                            )
                                            .small()
                                            .color(egui::Color32::from_rgb(198, 202, 210)),
                                        );
                                    }
                                }

                                let mut links = appearance.chain_links as u32;
                                if ui
                                    .add(
                                        egui::Slider::new(&mut links, 2..=24)
                                            .text("Chain Links"),
                                    )
                                    .changed()
                                {
                                    appearance.chain_links = links as usize;
                                    outcome.appearance_changed = true;
                                }

                                if ui
                                    .add(
                                        egui::Slider::new(
                                            &mut appearance.chain_length_scale,
                                            0.5..=2.0,
                                        )
                                        .text("Chain Drop Length"),
                                    )
                                    .changed()
                                {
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
                                        (appearance.chain_color[0].clamp(0.0, 1.0) * 255.0).round()
                                            as u8,
                                        (appearance.chain_color[1].clamp(0.0, 1.0) * 255.0).round()
                                            as u8,
                                        (appearance.chain_color[2].clamp(0.0, 1.0) * 255.0).round()
                                            as u8,
                                        (appearance.chain_color[3].clamp(0.0, 1.0) * 255.0).round()
                                            as u8,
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
                            });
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
        if clear_custom_clasp {
            appearance.custom_clasp_image = None;
            self.clasp_texture = None;
            self.scene_renderer
                .set_custom_clasp_image(&self.device, &self.queue, None);
            outcome.imported_target_id = Some(workspace.selected_runtime_id);
            outcome.imported_clasp_path = Some(None);
            outcome.appearance_changed = true;
            outcome.textures_changed = true;
        }
        if test_nudge {
            self.preview_physics.apply_impulse(Vec2::new(260.0, -15.0));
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
            self.next_repaint_deadline = Some(Instant::now() + MIN_STUDIO_FRAME_INTERVAL);
        } else if egui_delay.is_zero() {
            // Cap any continuous egui widget animation at 60 FPS so it never starves overlays or spins CPU.
            self.next_repaint_deadline = Some(Instant::now() + MIN_STUDIO_FRAME_INTERVAL);
        } else if egui_delay < Duration::from_secs(60) {
            self.next_repaint_deadline =
                Some(Instant::now() + egui_delay.max(MIN_STUDIO_FRAME_INTERVAL));
        } else {
            self.next_repaint_deadline = None;
        }

        self.in_egui_run.store(false, Ordering::Release);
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
                self.surface_retry_count = 0;
                self.submit_studio_frame(output, false, appearance, &paint_jobs, &screen_desc);
            }
            wgpu::CurrentSurfaceTexture::Suboptimal(output) => {
                self.surface_retry_count = 0;
                self.submit_studio_frame(output, true, appearance, &paint_jobs, &screen_desc);
            }
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                if self.surface_retry_count < 3 {
                    self.surface_retry_count += 1;
                    self.queue_redraw();
                }
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {}
            wgpu::CurrentSurfaceTexture::Validation => {
                log::warn!("studio surface validation error");
            }
        }

        for id in &full_output.textures_delta.free {
            self.egui_renderer.free_texture(id);
        }
        full_output.textures_delta.clear();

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
                r: 0.052,
                g: 0.056,
                b: 0.068,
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
    painter.rect_filled(rect, 10.0, egui::Color32::from_rgb(20, 21, 25));
    let cell = 16.0;
    let cols = (rect.width() / cell).ceil() as i32;
    let rows = (rect.height() / cell).ceil() as i32;
    let light = egui::Color32::from_rgb(31, 33, 38);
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

fn load_modern_system_font_bytes() -> Option<Vec<u8>> {
    #[cfg(target_os = "windows")]
    let candidates = [
        r"C:\Windows\Fonts\SegUIVar.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\calibri.ttf",
    ];
    #[cfg(target_os = "macos")]
    let candidates = [
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/HelveticaNeue.ttc",
    ];
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let candidates = [
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];

    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            return Some(bytes);
        }
    }
    None
}

fn configure_studio_theme(ctx: &egui::Context) {
    if let Some(bytes) = load_modern_system_font_bytes() {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "hangiee-modern".to_string(),
            egui::FontData::from_owned(bytes).into(),
        );
        if let Some(prop) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            prop.insert(0, "hangiee-modern".to_string());
        }
        ctx.set_fonts(fonts);
    }

    ctx.set_theme(egui::Theme::Dark);
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.slider_width = 165.0;

    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = egui::Color32::from_rgb(9, 10, 12);
    visuals.panel_fill = egui::Color32::from_rgb(9, 10, 12);
    visuals.faint_bg_color = egui::Color32::from_rgb(20, 22, 26);
    visuals.extreme_bg_color = egui::Color32::from_rgb(13, 14, 18);

    visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgba_unmultiplied(28, 30, 35, 195);
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(
        1.0,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 24),
    );
    visuals.widgets.noninteractive.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(232, 235, 240));
    visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(10);

    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18);
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(
        1.0,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 34),
    );
    visuals.widgets.inactive.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(242, 244, 248));
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(10);

    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 36);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(
        1.0,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 90),
    );
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.2, egui::Color32::WHITE);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(10);

    visuals.widgets.active.bg_fill = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 58);
    visuals.widgets.active.bg_stroke = egui::Stroke::new(
        1.2,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 145),
    );
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.5, egui::Color32::WHITE);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(10);

    visuals.selection.bg_fill = egui::Color32::from_rgb(242, 244, 248);
    visuals.selection.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(12, 13, 16));
    style.visuals = visuals;
    ctx.set_style_of(egui::Theme::Dark, style);
}

fn section_card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    let resp = egui::Frame::new()
        .fill(egui::Color32::from_rgba_unmultiplied(24, 26, 31, 200))
        .stroke(egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 34),
        ))
        .corner_radius(egui::CornerRadius::same(16))
        .inner_margin(egui::Margin::same(15))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new(title)
                    .strong()
                    .size(15.5)
                    .color(egui::Color32::from_rgb(246, 248, 252)),
            );
            ui.add_space(7.0);
            add_contents(ui);
        });

    // Subtle specular liquid-glass rim highlight along the top edge of the card.
    let top_rect = resp.response.rect;
    let y = top_rect.top() + 1.0;
    if top_rect.width() > 36.0 {
        ui.painter().line_segment(
            [
                egui::pos2(top_rect.left() + 14.0, y),
                egui::pos2(top_rect.right() - 14.0, y),
            ],
            egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 68),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_fonts_are_loaded_in_egui_context() {
        assert!(
            !egui::FontDefinitions::default().font_data.is_empty(),
            "egui default_fonts feature must populate FontDefinitions::default()"
        );
        let ctx = egui::Context::default();
        configure_studio_theme(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label("Hangiee Studio");
        });
        assert!(
            !output.textures_delta.set.is_empty(),
            "expected font atlas upload on first UI frame"
        );
        output.textures_delta.clear();
        let font_count = ctx.fonts(|f| f.definitions().font_data.len());
        assert!(
            font_count > 0,
            "egui default_fonts feature must be enabled so UI text never renders as tofu boxes"
        );
    }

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

    #[test]
    fn app_logo_decodes_cleanly_with_transparent_corners() {
        let rgba = app_logo_rgba(32).expect("bundled app logo should decode");
        assert_eq!(rgba.len(), 32 * 32 * 4);
        // Corner pixels outside the circular badge must remain transparent.
        assert_eq!(rgba[3], 0);
        // Center pixel inside the badge must be opaque.
        let center_idx = ((16 * 32 + 16) * 4) + 3;
        assert_eq!(rgba[center_idx], 255);
    }
}

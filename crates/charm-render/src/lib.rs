//! Shared `wgpu` renderer, chain/clasp styles, appearance model, and alpha hit-test mask
//! used identically by both the desktop overlay and the Studio live preview.

use bytemuck::{Pod, Zeroable};
use charm_physics::{CharmPhysics, rotate_vec2};
use glam::Vec2;
use image::RgbaImage;
use image::imageops::FilterType;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use wgpu::util::DeviceExt;
use winit::window::Window;

/// Base logical size (along the charm's major axis) at `scale = 1.0`.
pub const BASE_CHARM_LOGICAL_SIZE: f32 = 96.0;

/// Errors that can occur while initializing or rendering with `CharmRenderer` or `StudioWindow`.
#[derive(Debug)]
pub enum RenderError {
    CreateWindow(winit::error::OsError),
    CreateSurface(wgpu::CreateSurfaceError),
    RequestAdapter(wgpu::RequestAdapterError),
    RequestDevice(wgpu::RequestDeviceError),
    NoCompatibleSurface,
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CreateWindow(e) => write!(f, "failed to create window: {e}"),
            Self::CreateSurface(e) => write!(f, "failed to create wgpu surface: {e}"),
            Self::RequestAdapter(e) => write!(f, "failed to find compatible GPU adapter: {e}"),
            Self::RequestDevice(e) => write!(f, "failed to create wgpu device: {e}"),
            Self::NoCompatibleSurface => {
                write!(f, "surface reported no compatible formats or alpha modes")
            }
        }
    }
}

impl std::error::Error for RenderError {}

/// Chain styles supported in Hangiee: classic metal chain, themed web/flower chains, and custom PNG links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ChainStyle {
    MetalCurbLinks,
    SpiderWeb,
    VenomWeb,
    ChainWeb,
    FlowerString,
    CustomSegment,
}

impl<'de> Deserialize<'de> for ChainStyle {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "SpiderWeb" => Self::SpiderWeb,
            "VenomWeb" => Self::VenomWeb,
            "ChainWeb" => Self::ChainWeb,
            "FlowerString" => Self::FlowerString,
            "CustomSegment" => Self::CustomSegment,
            _ => Self::MetalCurbLinks,
        })
    }
}

impl ChainStyle {
    /// All selectable chain styles in UI display order.
    pub const ALL: [Self; 6] = [
        Self::MetalCurbLinks,
        Self::SpiderWeb,
        Self::VenomWeb,
        Self::ChainWeb,
        Self::FlowerString,
        Self::CustomSegment,
    ];

    /// Human-readable label for Studio UI and pack inspection.
    pub fn label(self) -> &'static str {
        match self {
            Self::MetalCurbLinks => "Chain (Metal Links)",
            Self::SpiderWeb => "Spider Web",
            Self::VenomWeb => "Venom Web",
            Self::ChainWeb => "Chain Web",
            Self::FlowerString => "Flower String",
            Self::CustomSegment => "Custom Chain PNG",
        }
    }

    fn shader_mode(self) -> f32 {
        match self {
            Self::MetalCurbLinks => 1.0,
            Self::SpiderWeb => 13.0,
            Self::VenomWeb => 14.0,
            Self::ChainWeb => 15.0,
            Self::FlowerString => 16.0,
            Self::CustomSegment => 7.0,
        }
    }
}

/// Top attachment style: direct chain pin (no procedural head) or a user-imported PNG clasp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum ClaspStyle {
    #[default]
    None,
    CustomImage,
}

impl<'de> Deserialize<'de> for ClaspStyle {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "CustomImage" => Self::CustomImage,
            _ => Self::None,
        })
    }
}

impl ClaspStyle {
    /// All selectable clasp styles in UI display order.
    pub const ALL: [Self; 2] = [Self::None, Self::CustomImage];

    /// Human-readable label for Studio UI.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Direct Chain (No Head)",
            Self::CustomImage => "Custom Clasp PNG",
        }
    }

    fn shader_mode(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::CustomImage => 17.0,
        }
    }
}

/// Live visual & structural configuration of a charm and its chain.
#[derive(Debug, Clone)]
pub struct CharmAppearance {
    /// RGBA charm texture (starter Evil Eye or user-imported PNG).
    pub charm_image: Arc<RgbaImage>,
    /// Normalized `[0.0, 1.0]` keyring/hook anchor inside `charm_image`.
    pub anchor_point: Vec2,
    /// Visual display scale multiplier (`0.4..=2.2`).
    pub scale: f32,
    /// Soft drop shadow opacity (`0.0..=1.0`).
    pub drop_shadow: f32,
    /// Diagonal gloss sheen intensity (`0.0..=1.0`).
    pub sheen: f32,
    /// Chain visual style.
    pub chain_style: ChainStyle,
    /// Number of links (`2..=24`).
    pub chain_links: usize,
    /// Chain length spacing multiplier (`0.5..=2.0`, edits total chain drop length).
    pub chain_length_scale: f32,
    /// Chain thickness multiplier (`0.5..=2.2`).
    pub chain_thickness: f32,
    /// sRGB RGBA tint color for the chain and clasp.
    pub chain_color: [f32; 4],
    /// Top anchor clasp style.
    pub clasp_style: ClaspStyle,
    /// Optional repeating link segment RGBA image used when `chain_style == ChainStyle::CustomSegment`.
    pub custom_segment_image: Option<Arc<RgbaImage>>,
    /// Whether to apply `chain_color` tinting to custom link PNGs (`false` preserves original colors).
    pub tint_custom_segment: bool,
    /// Optional custom top clasp RGBA image used when `clasp_style == ClaspStyle::CustomImage`.
    pub custom_clasp_image: Option<Arc<RgbaImage>>,
    /// Whether to apply `chain_color` tinting to custom clasp PNGs (`false` preserves original colors).
    pub tint_custom_clasp: bool,
    /// Normalized `[0.0, 1.0]` point inside the custom clasp PNG where Link 0 connects.
    pub clasp_anchor_point: Vec2,
}

impl Default for CharmAppearance {
    fn default() -> Self {
        Self {
            charm_image: Arc::new(generate_starter_evil_eye_charm()),
            anchor_point: Vec2::new(0.5, 0.14),
            scale: 1.0,
            drop_shadow: 0.45,
            sheen: 0.25,
            chain_style: ChainStyle::MetalCurbLinks,
            chain_links: 8,
            chain_length_scale: 1.0,
            chain_thickness: 1.0,
            chain_color: [0.96, 0.78, 0.34, 1.0],
            clasp_style: ClaspStyle::None,
            custom_segment_image: None,
            tint_custom_segment: false,
            custom_clasp_image: None,
            tint_custom_clasp: false,
            clasp_anchor_point: Vec2::new(0.5, 0.85),
        }
    }
}

impl CharmAppearance {
    /// Logical display size in pixels, preserving the imported image's aspect ratio.
    pub fn charm_display_size(&self) -> Vec2 {
        let (w, h) = self.charm_image.dimensions();
        let w = w.max(1) as f32;
        let h = h.max(1) as f32;
        let max_dim = w.max(h);
        let target = BASE_CHARM_LOGICAL_SIZE * self.scale.clamp(0.25, 3.0);
        Vec2::new(target * (w / max_dim), target * (h / max_dim))
    }

    /// Logical display size of the top clasp (preserving aspect ratio for custom clasp PNGs).
    pub fn clasp_display_size(&self) -> Vec2 {
        let base = 15.0 * self.chain_thickness.clamp(0.75, 1.4);
        if self.clasp_style == ClaspStyle::CustomImage
            && let Some(img) = &self.custom_clasp_image
        {
            let (w, h) = img.dimensions();
            let w = w.max(1) as f32;
            let h = h.max(1) as f32;
            let max_dim = w.max(h);
            let target = (base * 1.45).clamp(14.0, 36.0);
            return Vec2::new(target * (w / max_dim), target * (h / max_dim));
        }
        Vec2::splat(base)
    }

    /// Local offset from the charm center to the keyring/hook attachment point in logical pixels.
    pub fn charm_hook_offset(&self) -> Vec2 {
        let size = self.charm_display_size();
        let clamped = self.anchor_point.clamp(Vec2::ZERO, Vec2::ONE);
        (clamped - Vec2::splat(0.5)) * size
    }

    /// Effective chain segment length in logical pixels for this appearance.
    pub fn effective_link_length(&self) -> f32 {
        chain_link_length_scaled(self.scale, self.chain_length_scale)
    }
}

/// Returns the proportional logical length of each chain segment for a given charm scale.
///
/// Shared identically by both the desktop overlay and Studio live preview so chain-to-charm
/// proportions stay consistent everywhere.
pub fn chain_link_length(charm_scale: f32) -> f32 {
    chain_link_length_scaled(charm_scale, 1.0)
}

/// Proportional chain segment length scaled by both `charm_scale` and `chain_length_scale`.
pub fn chain_link_length_scaled(charm_scale: f32, chain_length_scale: f32) -> f32 {
    (14.0 * charm_scale.clamp(0.4, 2.5).powf(0.35) * chain_length_scale.clamp(0.5, 2.0))
        .clamp(6.0, 38.0)
}

/// Suggests an initial normalized `[0.0, 1.0]` keyring/hook anchor near the top opaque edge
/// of a newly imported transparent PNG using proportions of the opaque silhouette rather than
/// a fixed pixel offset.
pub fn suggest_anchor_point(img: &RgbaImage) -> Vec2 {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Vec2::new(0.5, 0.12);
    }
    let mut min_y: Option<u32> = None;
    let mut max_y = 0u32;
    for y in 0..h {
        let row_has_opaque = (0..w).any(|x| img.get_pixel(x, y).0[3] >= 48);
        if row_has_opaque {
            if min_y.is_none() {
                min_y = Some(y);
            }
            max_y = y;
        }
    }
    let Some(top_y) = min_y else {
        return Vec2::new(0.5, 0.12);
    };

    let opaque_h = (max_y - top_y + 1) as f32;
    let sample_rows = ((opaque_h * 0.04).ceil() as u32).clamp(1, 16);
    let end_y = (top_y + sample_rows).min(h);
    let mut sum_x = 0.0f32;
    let mut count = 0u32;
    for y in top_y..end_y {
        for x in 0..w {
            if img.get_pixel(x, y).0[3] >= 48 {
                sum_x += x as f32 + 0.5;
                count += 1;
            }
        }
    }
    let norm_x = if count > 0 {
        (sum_x / count as f32) / w as f32
    } else {
        0.5
    };
    let norm_y = ((top_y as f32 + opaque_h * 0.055) / h as f32).clamp(0.03, 0.9);
    Vec2::new(norm_x.clamp(0.05, 0.95), norm_y)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    screen_size: [f32; 2],
    encode_srgb: f32,
    _pad: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    params: [f32; 4],
}

impl Vertex {
    const ATTRIBS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        0 => Float32x2,
        1 => Float32x2,
        2 => Float32x4,
        3 => Float32x4,
    ];

    fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBS,
        }
    }
}

/// Per-pixel alpha hit-test mask for a charm texture and its chain.
#[derive(Debug, Clone)]
pub struct CharmHitMask {
    width: u32,
    height: u32,
    alpha: Vec<u8>,
    logical_size: Vec2,
    chain_hit_radius: f32,
}

impl CharmHitMask {
    /// Builds a hit-test mask directly from a `CharmAppearance`.
    pub fn from_appearance(appearance: &CharmAppearance) -> Self {
        Self::from_image_and_thickness(
            &appearance.charm_image,
            appearance.charm_display_size(),
            appearance.chain_thickness,
        )
    }

    /// Builds a hit-test mask from an RGBA charm image and its target logical display size.
    pub fn from_image(img: &RgbaImage, logical_size: Vec2) -> Self {
        Self::from_image_and_thickness(img, logical_size, 1.0)
    }

    /// Builds a hit-test mask with explicit chain thickness scaling.
    pub fn from_image_and_thickness(
        img: &RgbaImage,
        logical_size: Vec2,
        chain_thickness: f32,
    ) -> Self {
        let (width, height) = img.dimensions();
        let alpha = img.pixels().map(|p| p.0[3]).collect();
        Self {
            width,
            height,
            alpha,
            logical_size,
            chain_hit_radius: (8.0 * chain_thickness.clamp(0.5, 2.5)).max(6.0),
        }
    }

    /// Logical display size of the charm quad in logical pixels.
    pub fn logical_size(&self) -> Vec2 {
        self.logical_size
    }

    /// Returns `true` if `point` (in logical window coordinates) hits an opaque pixel of the
    /// charm body, any chain segment, or the top anchor clasp.
    pub fn hit_test(&self, point: Vec2, physics: &CharmPhysics) -> bool {
        if self.hit_test_anchor(point, physics) || self.hit_test_chain(point, physics) {
            return true;
        }
        self.hit_test_charm(point, physics.charm_center(), physics.angle())
    }

    /// Returns `true` if `point` is over the draggable top anchor clasp.
    pub fn hit_test_anchor(&self, point: Vec2, physics: &CharmPhysics) -> bool {
        point.distance(physics.anchor() + Vec2::new(0.0, 8.0)) <= 18.0
    }

    fn hit_test_chain(&self, point: Vec2, physics: &CharmPhysics) -> bool {
        let nodes = physics.nodes();
        for pair in nodes.windows(2) {
            if dist_to_segment(point, pair[0], pair[1]) <= self.chain_hit_radius {
                return true;
            }
        }
        false
    }

    fn hit_test_charm(&self, point: Vec2, center: Vec2, angle: f32) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        let local = rotate_vec2(point - center, -angle);
        let half = self.logical_size * 0.5;
        if local.x < -half.x || local.x > half.x || local.y < -half.y || local.y > half.y {
            return false;
        }
        let u = (local.x + half.x) / self.logical_size.x;
        let v = (local.y + half.y) / self.logical_size.y;
        let px = ((u * self.width as f32) as u32).min(self.width - 1);
        let py = ((v * self.height as f32) as u32).min(self.height - 1);
        let alpha = self.alpha[(py * self.width + px) as usize];
        alpha >= 24
    }
}

/// Generates a clean, copyright-safe procedural Evil-Eye starter charm RGBA image (`192x192`).
pub fn generate_starter_evil_eye_charm() -> RgbaImage {
    let size = 192u32;
    let mut img = RgbaImage::new(size, size);
    let cx = size as f32 * 0.5;
    let cy = size as f32 * 0.56;

    for y in 0..size {
        for x in 0..size {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let mut color = [0.0f32, 0.0, 0.0, 0.0];

            // Top metallic gold keyring loop.
            let ring_center = Vec2::new(cx, cy - 68.0);
            let ring_dist = (p.distance(ring_center) - 13.0).abs();
            if ring_dist < 5.2 {
                let aa = ((5.2 - ring_dist) / 1.5).clamp(0.0, 1.0);
                color = blend_over(color, [0.96, 0.78, 0.34, aa]);
            }

            // Outer gold bezel + cobalt/azure Evil Eye medallion.
            let d = p.distance(Vec2::new(cx, cy));
            if d < 62.0 {
                let edge_aa = (62.0 - d).clamp(0.0, 1.5) / 1.5;
                let base = if d > 55.5 {
                    [0.95, 0.77, 0.33, edge_aa]
                } else if d > 36.0 {
                    [0.09, 0.25, 0.62, edge_aa]
                } else if d > 22.0 {
                    [0.97, 0.98, 1.0, edge_aa]
                } else if d > 11.5 {
                    [0.24, 0.68, 0.95, edge_aa]
                } else {
                    [0.06, 0.08, 0.14, edge_aa]
                };
                color = blend_over(color, base);

                let spec_d = p.distance(Vec2::new(cx - 14.0, cy - 16.0));
                if spec_d < 10.0 && d < 54.0 {
                    let s_alpha = ((10.0 - spec_d) / 10.0).powi(2) * 0.55;
                    color = blend_over(color, [1.0, 1.0, 1.0, s_alpha]);
                }
            }

            img.put_pixel(
                x,
                y,
                image::Rgba([
                    (color[0].clamp(0.0, 1.0) * 255.0) as u8,
                    (color[1].clamp(0.0, 1.0) * 255.0) as u8,
                    (color[2].clamp(0.0, 1.0) * 255.0) as u8,
                    (color[3].clamp(0.0, 1.0) * 255.0) as u8,
                ]),
            );
        }
    }
    img
}

struct CharmTextureSet {
    charm_bind_group: wgpu::BindGroup,
    link_bind_group: wgpu::BindGroup,
    clasp_bind_group: wgpu::BindGroup,
}

/// Core shared `wgpu` rendering pipeline for chains, clasps, shadows, and charms.
///
/// Used directly by both `CharmRenderer` (desktop overlay) and `charm-studio` (live preview),
/// and supports rendering multiple independent charms in a single render pass.
pub struct CharmSceneRenderer {
    target_format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
    texture_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: HashMap<u64, CharmTextureSet>,
    fallback_link_image: RgbaImage,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    vertex_scratch: Vec<Vertex>,
    draw_ranges_scratch: Vec<(u64, u32, u32)>,
}

impl CharmSceneRenderer {
    /// Creates the shared `CharmSceneRenderer` pipeline targeting `target_format`,
    /// optionally pre-uploading an initial charm slot (`id = 0`) for Studio preview.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        appearance: &CharmAppearance,
    ) -> Self {
        let mut s = Self::new_empty(device, target_format);
        s.sync_charm_textures(device, queue, 0, appearance);
        s
    }

    /// Creates a `CharmSceneRenderer` pipeline without pre-uploading slot `0` (for multi-charm overlays).
    pub fn new_empty(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("charm-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let uniforms = Uniforms {
            screen_size: [1280.0, 720.0],
            encode_srgb: if target_format.is_srgb() { 0.0 } else { 1.0 },
            _pad: 0.0,
        };
        let uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("uniform-buffer"),
            contents: bytemuck::bytes_of(&uniforms),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("uniform-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("uniform-bg"),
            layout: &uniform_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let texture_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("charm-tex-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("charm-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let fallback_link_image = RgbaImage::from_pixel(2, 2, image::Rgba([255, 255, 255, 255]));

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("charm-pipeline-layout"),
            bind_group_layouts: &[
                Some(&uniform_bgl),
                Some(&texture_bgl),
                Some(&texture_bgl),
                Some(&texture_bgl),
            ],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("charm-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(Vertex::layout())],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let vertex_capacity = 1024;
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("charm-vertices"),
            size: (vertex_capacity * std::mem::size_of::<Vertex>()) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            target_format,
            pipeline,
            uniform_buffer,
            uniform_bind_group,
            texture_bgl,
            sampler,
            textures: HashMap::new(),
            fallback_link_image,
            vertex_buffer,
            vertex_capacity,
            vertex_scratch: Vec::with_capacity(vertex_capacity),
            draw_ranges_scratch: Vec::with_capacity(8),
        }
    }

    /// Uploads a new charm RGBA texture for the default charm slot (`id = 0`).
    pub fn set_charm_image(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, img: &RgbaImage) {
        let charm_bg = create_texture_bind_group(
            device,
            queue,
            &self.texture_bgl,
            &self.sampler,
            "charm-tex-0",
            img,
        );
        if let Some(entry) = self.textures.get_mut(&0) {
            entry.charm_bind_group = charm_bg;
        } else {
            let link_bg = create_texture_bind_group(
                device,
                queue,
                &self.texture_bgl,
                &self.sampler,
                "link-tex-0",
                &self.fallback_link_image,
            );
            let clasp_bg = create_texture_bind_group(
                device,
                queue,
                &self.texture_bgl,
                &self.sampler,
                "clasp-tex-0",
                &self.fallback_link_image,
            );
            self.textures.insert(
                0,
                CharmTextureSet {
                    charm_bind_group: charm_bg,
                    link_bind_group: link_bg,
                    clasp_bind_group: clasp_bg,
                },
            );
        }
    }

    /// Uploads a new custom repeating chain-link PNG for the default charm slot (`id = 0`).
    pub fn set_custom_link_image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        img: Option<&RgbaImage>,
    ) {
        let src = img.unwrap_or(&self.fallback_link_image);
        let link_bg = create_texture_bind_group(
            device,
            queue,
            &self.texture_bgl,
            &self.sampler,
            "link-tex-0",
            src,
        );
        if let Some(entry) = self.textures.get_mut(&0) {
            entry.link_bind_group = link_bg;
        } else {
            let charm_bg = create_texture_bind_group(
                device,
                queue,
                &self.texture_bgl,
                &self.sampler,
                "charm-tex-0",
                &self.fallback_link_image,
            );
            let clasp_bg = create_texture_bind_group(
                device,
                queue,
                &self.texture_bgl,
                &self.sampler,
                "clasp-tex-0",
                &self.fallback_link_image,
            );
            self.textures.insert(
                0,
                CharmTextureSet {
                    charm_bind_group: charm_bg,
                    link_bind_group: link_bg,
                    clasp_bind_group: clasp_bg,
                },
            );
        }
    }

    /// Uploads a new custom clasp PNG for the default charm slot (`id = 0`).
    pub fn set_custom_clasp_image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        img: Option<&RgbaImage>,
    ) {
        let src = img.unwrap_or(&self.fallback_link_image);
        let clasp_bg = create_texture_bind_group(
            device,
            queue,
            &self.texture_bgl,
            &self.sampler,
            "clasp-tex-0",
            src,
        );
        if let Some(entry) = self.textures.get_mut(&0) {
            entry.clasp_bind_group = clasp_bg;
        } else {
            let charm_bg = create_texture_bind_group(
                device,
                queue,
                &self.texture_bgl,
                &self.sampler,
                "charm-tex-0",
                &self.fallback_link_image,
            );
            let link_bg = create_texture_bind_group(
                device,
                queue,
                &self.texture_bgl,
                &self.sampler,
                "link-tex-0",
                &self.fallback_link_image,
            );
            self.textures.insert(
                0,
                CharmTextureSet {
                    charm_bind_group: charm_bg,
                    link_bind_group: link_bg,
                    clasp_bind_group: clasp_bg,
                },
            );
        }
    }

    /// Uploads charm, custom-link, and custom-clasp textures for a specific charm runtime `id`.
    pub fn sync_charm_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: u64,
        appearance: &CharmAppearance,
    ) {
        let charm_bg = create_texture_bind_group(
            device,
            queue,
            &self.texture_bgl,
            &self.sampler,
            "charm-tex",
            &appearance.charm_image,
        );
        let link_bg = create_texture_bind_group(
            device,
            queue,
            &self.texture_bgl,
            &self.sampler,
            "link-tex",
            appearance
                .custom_segment_image
                .as_deref()
                .unwrap_or(&self.fallback_link_image),
        );
        let clasp_bg = create_texture_bind_group(
            device,
            queue,
            &self.texture_bgl,
            &self.sampler,
            "clasp-tex",
            appearance
                .custom_clasp_image
                .as_deref()
                .unwrap_or(&self.fallback_link_image),
        );
        self.textures.insert(
            id,
            CharmTextureSet {
                charm_bind_group: charm_bg,
                link_bind_group: link_bg,
                clasp_bind_group: clasp_bg,
            },
        );
    }

    /// Returns `true` if GPU textures for `id` are already uploaded.
    pub fn has_charm_textures(&self, id: u64) -> bool {
        self.textures.contains_key(&id)
    }

    /// Releases cached GPU bind groups for charms no longer active on this surface.
    pub fn prune_unused(&mut self, active_ids: &[u64]) {
        let keep: HashSet<u64> = active_ids.iter().copied().collect();
        self.textures.retain(|id, _| keep.contains(id));
    }

    /// Encodes a render pass drawing a single charm (`id = 0`) onto `target_view`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_to_view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        clear_color: wgpu::Color,
        logical_size: Vec2,
        physics: &CharmPhysics,
        appearance: &CharmAppearance,
    ) {
        self.render_charms_to_view(
            device,
            queue,
            encoder,
            target_view,
            clear_color,
            logical_size,
            &[(0, physics, appearance)],
        );
    }

    /// Encodes a single render pass drawing one or more independent charms onto `target_view`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_charms_to_view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        clear_color: wgpu::Color,
        logical_size: Vec2,
        items: &[(u64, &CharmPhysics, &CharmAppearance)],
    ) {
        let uniforms = Uniforms {
            screen_size: [logical_size.x.max(1.0), logical_size.y.max(1.0)],
            encode_srgb: if self.target_format.is_srgb() {
                0.0
            } else {
                1.0
            },
            _pad: 0.0,
        };
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        for (id, _, appearance) in items {
            if !self.textures.contains_key(id) {
                self.sync_charm_textures(device, queue, *id, appearance);
            }
        }

        self.vertex_scratch.clear();
        self.draw_ranges_scratch.clear();
        for (id, physics, appearance) in items {
            let start = self.vertex_scratch.len() as u32;
            build_scene_vertices_into(&mut self.vertex_scratch, physics, appearance);
            let end = self.vertex_scratch.len() as u32;
            self.draw_ranges_scratch.push((*id, start, end));
        }

        if self.vertex_scratch.len() > self.vertex_capacity {
            self.vertex_capacity = self.vertex_scratch.len().next_power_of_two();
            self.vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("charm-vertices"),
                size: (self.vertex_capacity * std::mem::size_of::<Vertex>()) as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !self.vertex_scratch.is_empty() {
            queue.write_buffer(
                &self.vertex_buffer,
                0,
                bytemuck::cast_slice(&self.vertex_scratch),
            );
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("charm-render-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.uniform_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));

        for &(id, start, end) in &self.draw_ranges_scratch {
            if start < end
                && let Some(tex) = self.textures.get(&id)
            {
                pass.set_bind_group(1, &tex.charm_bind_group, &[]);
                pass.set_bind_group(2, &tex.link_bind_group, &[]);
                pass.set_bind_group(3, &tex.clasp_bind_group, &[]);
                pass.draw(start..end, 0..1);
            }
        }
    }
}

/// Desktop transparent overlay `wgpu` renderer owning the window surface and GPU device.
/// Result of attempting to render and present a single overlay frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameStatus {
    /// Frame was rendered and presented normally.
    Presented,
    /// Swapchain was lost or outdated and reconfigured; caller should redraw once recovered.
    RetryNeeded,
    /// Surface was occluded, timed out, or skipped; do not spin in an immediate redraw loop.
    Skipped,
}

/// Shared `wgpu` instance, adapter, device, and queue reused across windows to minimize RAM/VRAM
/// usage and eliminate redundant GPU device creation stalls.
#[derive(Clone)]
pub struct SharedGpuContext {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl SharedGpuContext {
    /// Selects an adapter & device compatible with `surface` on a newly created `wgpu::Instance`.
    fn for_window(window: Arc<Window>) -> Result<(Self, wgpu::Surface<'static>), RenderError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window)
            .map_err(RenderError::CreateSurface)?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            ..Default::default()
        }))
        .map_err(RenderError::RequestAdapter)?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("hangiee-device"),
            required_features: wgpu::Features::empty(),
            required_limits:
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(RenderError::RequestDevice)?;

        Ok((
            Self {
                instance,
                adapter,
                device,
                queue,
            },
            surface,
        ))
    }

    /// Creates a surface on `window` reusing this GPU context if compatible, or initializes a
    /// dedicated context as fallback.
    pub fn attach_window(
        shared: Option<&Self>,
        window: Arc<Window>,
    ) -> Result<(Self, wgpu::Surface<'static>), RenderError> {
        if let Some(ctx) = shared
            && let Ok(surface) = ctx.instance.create_surface(window.clone())
            && ctx.adapter.is_surface_supported(&surface)
        {
            return Ok((ctx.clone(), surface));
        }
        Self::for_window(window)
    }
}

/// GPU renderer for a single monitor's transparent overlay window.
pub struct CharmRenderer {
    surface: wgpu::Surface<'static>,
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    scale_factor: f32,
    scene: CharmSceneRenderer,
}

impl CharmRenderer {
    /// Initializes `wgpu` on the given window without pre-uploading slot `0` textures.
    pub fn new(window: Arc<Window>, appearance: &CharmAppearance) -> Result<Self, RenderError> {
        Self::new_with_shared(window, appearance, None)
    }

    /// Initializes an overlay renderer, reusing `shared` GPU state when compatible.
    pub fn new_with_shared(
        window: Arc<Window>,
        _appearance: &CharmAppearance,
        shared: Option<&SharedGpuContext>,
    ) -> Result<Self, RenderError> {
        let (gpu, surface) = SharedGpuContext::attach_window(shared, window.clone())?;
        let SharedGpuContext {
            instance,
            adapter,
            device,
            queue,
        } = gpu;

        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);
        let scale_factor = window.scale_factor() as f32;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or(RenderError::NoCompatibleSurface)?;

        let alpha_mode = [
            wgpu::CompositeAlphaMode::PreMultiplied,
            wgpu::CompositeAlphaMode::Inherit,
            wgpu::CompositeAlphaMode::Auto,
            wgpu::CompositeAlphaMode::PostMultiplied,
        ]
        .into_iter()
        .find(|m| caps.alpha_modes.contains(m))
        .or_else(|| caps.alpha_modes.first().copied())
        .ok_or(RenderError::NoCompatibleSurface)?;

        log::info!("wgpu surface configured: format={format:?}, alpha_mode={alpha_mode:?}");

        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::AutoVsync
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width,
            height,
            present_mode,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
        };
        surface.configure(&device, &config);

        let scene = CharmSceneRenderer::new_empty(&device, format);

        Ok(Self {
            surface,
            instance,
            adapter,
            device,
            queue,
            config,
            scale_factor,
            scene,
        })
    }

    /// Returns a clonable handle to this renderer's `wgpu` instance, adapter, device, and queue.
    pub fn gpu_context(&self) -> SharedGpuContext {
        SharedGpuContext {
            instance: self.instance.clone(),
            adapter: self.adapter.clone(),
            device: self.device.clone(),
            queue: self.queue.clone(),
        }
    }

    /// Returns `true` if GPU textures for `id` are already cached on this renderer.
    pub fn has_charm_textures(&self, id: u64) -> bool {
        self.scene.has_charm_textures(id)
    }

    /// Uploads updated charm & custom-link textures for the default slot (`id = 0`).
    pub fn sync_textures(&mut self, appearance: &CharmAppearance) {
        self.sync_charm_textures(0, appearance);
    }

    /// Uploads updated charm & custom-link textures for a specific charm runtime `id`.
    pub fn sync_charm_textures(&mut self, id: u64, appearance: &CharmAppearance) {
        self.scene
            .sync_charm_textures(&self.device, &self.queue, id, appearance);
    }

    /// Releases cached GPU bind groups for charms no longer on this monitor overlay.
    pub fn prune_charms(&mut self, active_ids: &[u64]) {
        self.scene.prune_unused(active_ids);
    }

    /// Resizes the `wgpu` surface and updates logical screen dimensions.
    pub fn resize(&mut self, width: u32, height: u32, scale_factor: f32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.scale_factor = scale_factor.max(0.5);
        self.surface.configure(&self.device, &self.config);
    }

    /// Renders a single charm (`id = 0`) onto a transparent background.
    pub fn render(&mut self, physics: &CharmPhysics, appearance: &CharmAppearance) -> bool {
        self.render_many(&[(0, physics, appearance)])
    }

    /// Outcome of attempting to render & present a frame onto a surface.
    pub fn render_many(&mut self, items: &[(u64, &CharmPhysics, &CharmAppearance)]) -> bool {
        self.render_many_status(items) == FrameStatus::Presented
    }

    /// Renders multiple independent charms onto a transparent background and reports whether
    /// presentation succeeded, needs a retry after swapchain recovery, or was skipped (occluded/timeout).
    pub fn render_many_status(
        &mut self,
        items: &[(u64, &CharmPhysics, &CharmAppearance)],
    ) -> FrameStatus {
        let (output, suboptimal) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => (tex, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => (tex, true),
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                return FrameStatus::RetryNeeded;
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return FrameStatus::Skipped;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                log::warn!("surface validation error while acquiring frame");
                return FrameStatus::Skipped;
            }
        };

        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("charm-render-encoder"),
            });

        let logical_size = Vec2::new(
            self.config.width as f32 / self.scale_factor,
            self.config.height as f32 / self.scale_factor,
        );

        self.scene.render_charms_to_view(
            &self.device,
            &self.queue,
            &mut encoder,
            &view,
            wgpu::Color::TRANSPARENT,
            logical_size,
            items,
        );

        drop(view);
        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(output);
        if suboptimal {
            self.surface.configure(&self.device, &self.config);
        }
        FrameStatus::Presented
    }
}

fn clamp_image_to_device_limit(img: &RgbaImage, max_dim: u32) -> std::borrow::Cow<'_, RgbaImage> {
    let (w, h) = img.dimensions();
    if w <= max_dim && h <= max_dim {
        return std::borrow::Cow::Borrowed(img);
    }
    let scale = (max_dim as f32 / w as f32).min(max_dim as f32 / h as f32);
    let nw = ((w as f32 * scale) as u32).max(1);
    let nh = ((h as f32 * scale) as u32).max(1);
    std::borrow::Cow::Owned(image::imageops::resize(img, nw, nh, FilterType::Triangle))
}

fn create_texture_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    label: &str,
    raw_img: &RgbaImage,
) -> wgpu::BindGroup {
    let max_dim = device.limits().max_texture_dimension_2d.max(256);
    let img = clamp_image_to_device_limit(raw_img, max_dim);
    let (width, height) = img.dimensions();
    let tex_size = wgpu::Extent3d {
        width: width.max(1),
        height: height.max(1),
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: tex_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        img.as_raw(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * width),
            rows_per_image: Some(height),
        },
        tex_size,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn build_scene_vertices_into(
    verts: &mut Vec<Vertex>,
    physics: &CharmPhysics,
    appearance: &CharmAppearance,
) {
    let nodes = physics.nodes();
    let needed = nodes.len() * 6 + 18;
    if verts.capacity() < verts.len() + needed {
        verts.reserve(needed);
    }
    let to_linear = |c: [f32; 4]| {
        [
            srgb_to_linear(c[0]),
            srgb_to_linear(c[1]),
            srgb_to_linear(c[2]),
            c[3],
        ]
    };

    let charm_size = appearance.charm_display_size();
    let charm_aspect = (charm_size.x / charm_size.y.max(1.0)).clamp(0.1, 10.0);
    let center = physics.charm_center();
    let angle = physics.angle();

    // 1. Soft blurred drop shadow underneath the charm with padded UVs to avoid edge clipping.
    if appearance.drop_shadow > 0.01 {
        let pad = 0.06f32;
        push_rotated_quad_uv(
            verts,
            center + Vec2::new(4.0, 7.0) * appearance.scale.max(0.5),
            charm_size * (1.0 + 2.0 * pad),
            angle,
            [0.0, 0.0, 0.0, appearance.drop_shadow.clamp(0.0, 1.0) * 0.65],
            [12.0, 0.0, 0.0, 0.0],
            [
                [-pad, -pad],
                [1.0 + pad, -pad],
                [1.0 + pad, 1.0 + pad],
                [-pad, 1.0 + pad],
            ],
        );
    }

    // 2. Chain segments along Verlet nodes.
    let base_tint = appearance.chain_color;
    let thickness = appearance.chain_thickness.clamp(0.4, 2.5);
    let clasp_size = appearance.clasp_display_size();
    let custom_clasp_img = if appearance.clasp_style == ClaspStyle::CustomImage {
        appearance.custom_clasp_image.as_deref()
    } else {
        None
    };
    let clasp_center = physics.anchor() + Vec2::new(0.0, clasp_size.y * 0.5 + 1.0);
    let custom_clasp_join = clasp_center
        + (appearance.clasp_anchor_point.clamp(Vec2::ZERO, Vec2::ONE) - Vec2::splat(0.5))
            * clasp_size;
    let custom_link_img = if appearance.chain_style == ChainStyle::CustomSegment {
        appearance.custom_segment_image.as_deref()
    } else {
        None
    };
    let effective_style = if custom_link_img.is_some() {
        ChainStyle::CustomSegment
    } else if appearance.chain_style == ChainStyle::CustomSegment {
        ChainStyle::MetalCurbLinks
    } else {
        appearance.chain_style
    };
    let chain_mode = effective_style.shader_mode();

    let seg_count = nodes.len().saturating_sub(1);
    for (i, pair) in nodes.windows(2).enumerate() {
        let raw_a = pair[0];
        let raw_b = pair[1];
        let raw_delta = raw_b - raw_a;
        let raw_len = raw_delta.length();
        let dir = if raw_len > 1e-4 {
            raw_delta / raw_len
        } else {
            Vec2::Y
        };
        // Start Link 0 cleanly at the custom clasp attachment point (or flush at `anchor`
        // when no clasp image is used) and end the final link right on `hook_pos`.
        let seg_a = if i == 0 {
            if custom_clasp_img.is_some() {
                custom_clasp_join
            } else {
                raw_a + dir * 1.0
            }
        } else {
            raw_a - dir * 1.5
        };
        let seg_b = if i + 1 == seg_count {
            raw_b + dir * 1.0
        } else {
            raw_b + dir * 1.5
        };
        let delta = seg_b - seg_a;
        let mid = (seg_a + seg_b) * 0.5;
        let seg_angle = delta.y.atan2(delta.x);
        let len = delta.length().max(4.0);

        if let Some(link_img) = custom_link_img {
            // Upright link convention: segment runs along local +X (seg_angle), so map PNG
            // vertical V axis along +X (TL=[0,0] at `a`-left, TR=[0,1] at `b`-left, etc.)
            // and preserve the custom link PNG's aspect ratio.
            let (lw, lh) = link_img.dimensions();
            let aspect = (lw.max(1) as f32 / lh.max(1) as f32).clamp(0.2, 4.0);
            let width = (len * aspect * thickness).clamp(4.0, 48.0);
            let tint = if appearance.tint_custom_segment {
                to_linear(base_tint)
            } else {
                [1.0, 1.0, 1.0, base_tint[3]]
            };
            push_rotated_quad_uv(
                verts,
                mid,
                Vec2::new(len, width),
                seg_angle,
                tint,
                [chain_mode, i as f32, thickness, 0.0],
                [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]],
            );
        } else {
            let base_w = match effective_style {
                ChainStyle::MetalCurbLinks => {
                    if i % 2 == 0 {
                        10.5
                    } else {
                        8.2
                    }
                }
                ChainStyle::SpiderWeb => 14.5,
                ChainStyle::VenomWeb => 12.5,
                ChainStyle::ChainWeb => 12.5,
                ChainStyle::FlowerString => 15.0,
                ChainStyle::CustomSegment => 14.0,
            };
            let shade = match effective_style {
                ChainStyle::MetalCurbLinks | ChainStyle::ChainWeb if i % 2 == 1 => 0.86,
                _ => 1.0,
            };
            let seg_color = to_linear([
                (base_tint[0] * shade).clamp(0.0, 1.0),
                (base_tint[1] * shade).clamp(0.0, 1.0),
                (base_tint[2] * shade).clamp(0.0, 1.0),
                base_tint[3],
            ]);
            push_rotated_quad(
                verts,
                mid,
                Vec2::new(len, base_w * thickness),
                seg_angle,
                seg_color,
                [chain_mode, i as f32, thickness, 0.0],
            );
        }
    }

    // 3. Custom PNG clasp at `anchor` when configured (no procedural head/bow when None).
    if custom_clasp_img.is_some() {
        let clasp_tint = if appearance.tint_custom_clasp {
            to_linear(base_tint)
        } else {
            [1.0, 1.0, 1.0, base_tint[3]]
        };
        push_rotated_quad(
            verts,
            clasp_center,
            clasp_size,
            0.0,
            clasp_tint,
            [ClaspStyle::CustomImage.shader_mode(), 0.0, thickness, 0.0],
        );
    }

    // 4. Main charm texture quad with world-space gloss sheen.
    push_rotated_quad(
        verts,
        center,
        charm_size,
        angle,
        [1.0; 4],
        [0.0, appearance.sheen.clamp(0.0, 1.0), angle, charm_aspect],
    );
}

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn push_rotated_quad(
    out: &mut Vec<Vertex>,
    center: Vec2,
    size: Vec2,
    angle: f32,
    color: [f32; 4],
    params: [f32; 4],
) {
    push_rotated_quad_uv(
        out,
        center,
        size,
        angle,
        color,
        params,
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
    );
}

fn push_rotated_quad_uv(
    out: &mut Vec<Vertex>,
    center: Vec2,
    size: Vec2,
    angle: f32,
    color: [f32; 4],
    params: [f32; 4],
    uvs: [[f32; 2]; 4],
) {
    let hw = size.x * 0.5;
    let hh = size.y * 0.5;
    let tl = center + rotate_vec2(Vec2::new(-hw, -hh), angle);
    let tr = center + rotate_vec2(Vec2::new(hw, -hh), angle);
    let br = center + rotate_vec2(Vec2::new(hw, hh), angle);
    let bl = center + rotate_vec2(Vec2::new(-hw, hh), angle);

    let v_tl = Vertex {
        pos: [tl.x, tl.y],
        uv: uvs[0],
        color,
        params,
    };
    let v_tr = Vertex {
        pos: [tr.x, tr.y],
        uv: uvs[1],
        color,
        params,
    };
    let v_br = Vertex {
        pos: [br.x, br.y],
        uv: uvs[2],
        color,
        params,
    };
    let v_bl = Vertex {
        pos: [bl.x, bl.y],
        uv: uvs[3],
        color,
        params,
    };

    out.extend_from_slice(&[v_tl, v_tr, v_br, v_tl, v_br, v_bl]);
}

#[inline]
fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq <= 1e-6 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

#[inline]
fn blend_over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let out_a = src[3] + dst[3] * (1.0 - src[3]);
    if out_a <= 1e-6 {
        return [0.0; 4];
    }
    let r = (src[0] * src[3] + dst[0] * dst[3] * (1.0 - src[3])) / out_a;
    let g = (src[1] * src[3] + dst[1] * dst[3] * (1.0 - src[3])) / out_a;
    let b = (src[2] * src[3] + dst[2] * dst[3] * (1.0 - src[3])) / out_a;
    [r, g, b, out_a]
}

#[cfg(test)]
mod tests {
    use super::*;
    use charm_physics::PhysicsConfig;

    #[test]
    fn starter_charm_has_transparent_corners_and_opaque_center() {
        let img = generate_starter_evil_eye_charm();
        assert_eq!(img.dimensions(), (192, 192));
        assert_eq!(img.get_pixel(0, 0).0[3], 0);
        assert!(img.get_pixel(96, 108).0[3] > 200);
    }

    #[test]
    fn hit_mask_distinguishes_opaque_charm_from_transparent_background() {
        let img = generate_starter_evil_eye_charm();
        let mask = CharmHitMask::from_image(&img, Vec2::new(96.0, 96.0));
        let physics = CharmPhysics::new(PhysicsConfig::default());

        assert!(mask.hit_test(physics.charm_center(), &physics));
        assert!(mask.hit_test(physics.anchor() + Vec2::new(0.0, 8.0), &physics));
        assert!(!mask.hit_test(Vec2::new(10.0, 10.0), &physics));
    }

    #[test]
    fn appearance_preserves_aspect_ratio_and_computes_hook_offset() {
        let wide = RgbaImage::from_pixel(200, 100, image::Rgba([255, 0, 0, 255]));
        let app = CharmAppearance {
            charm_image: Arc::new(wide),
            anchor_point: Vec2::new(0.5, 0.1),
            scale: 1.0,
            ..Default::default()
        };
        assert_eq!(app.charm_display_size(), Vec2::new(96.0, 48.0));
        assert_eq!(app.charm_hook_offset(), Vec2::new(0.0, -19.2));
    }

    #[test]
    fn suggest_anchor_point_finds_top_opaque_pixel() {
        let mut img = RgbaImage::new(64, 64);
        img.put_pixel(32, 8, image::Rgba([255, 255, 255, 255]));
        let suggested = suggest_anchor_point(&img);
        assert!((suggested.x - 0.5).abs() < 0.05);
        assert!(suggested.y > 0.1 && suggested.y < 0.25);
    }

    #[test]
    fn suggest_anchor_point_scales_proportionally_across_resolutions() {
        let mut small = RgbaImage::new(100, 100);
        let mut large = RgbaImage::new(1000, 1000);
        for y in 10..90 {
            for x in 30..70 {
                small.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        for y in 100..900 {
            for x in 300..700 {
                large.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let a_small = suggest_anchor_point(&small);
        let a_large = suggest_anchor_point(&large);
        assert!((a_small.x - a_large.x).abs() < 0.01);
        assert!((a_small.y - a_large.y).abs() < 0.01);
    }

    #[test]
    fn chain_link_length_matches_default_at_unit_scale() {
        assert!((chain_link_length(1.0) - 14.0).abs() < 1e-4);
        assert!(chain_link_length(2.0) > chain_link_length(1.0));
        assert!(chain_link_length(0.5) < chain_link_length(1.0));
    }

    #[test]
    fn srgb_to_linear_handles_endpoints_and_gamma_curve() {
        assert_eq!(srgb_to_linear(0.0), 0.0);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-5);
        assert!(srgb_to_linear(0.5) < 0.25);
    }

    #[test]
    fn clamp_image_to_device_limit_downscales_oversized_images() {
        let big = RgbaImage::from_pixel(4096, 2048, image::Rgba([255, 0, 0, 255]));
        let clamped = clamp_image_to_device_limit(&big, 2048);
        assert_eq!(clamped.dimensions(), (2048, 1024));
    }
}

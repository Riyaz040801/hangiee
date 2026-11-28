//! Shared wgpu renderer and alpha hit-test mask for Hangiee charms and chains.

use bytemuck::{Pod, Zeroable};
use charm_physics::{CharmPhysics, rotate_vec2};
use glam::Vec2;
use image::RgbaImage;
use std::sync::Arc;
use wgpu::util::DeviceExt;
use winit::window::Window;

/// Errors that can occur while initializing or rendering with `CharmRenderer`.
#[derive(Debug)]
pub enum RenderError {
    CreateSurface(wgpu::CreateSurfaceError),
    RequestAdapter(wgpu::RequestAdapterError),
    RequestDevice(wgpu::RequestDeviceError),
    NoCompatibleSurface,
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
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

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    screen_size: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    mode: f32,
}

impl Vertex {
    const ATTRIBS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        0 => Float32x2,
        1 => Float32x2,
        2 => Float32x4,
        3 => Float32,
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
}

impl CharmHitMask {
    /// Builds a hit-test mask from an RGBA charm image and its target logical display size.
    pub fn from_image(img: &RgbaImage, logical_size: Vec2) -> Self {
        let (width, height) = img.dimensions();
        let alpha = img.pixels().map(|p| p.0[3]).collect();
        Self {
            width,
            height,
            alpha,
            logical_size,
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
        point.distance(physics.anchor() + Vec2::new(0.0, 7.0)) <= 13.0
    }

    fn hit_test_chain(&self, point: Vec2, physics: &CharmPhysics) -> bool {
        let nodes = physics.nodes();
        for pair in nodes.windows(2) {
            if dist_to_segment(point, pair[0], pair[1]) <= 8.0 {
                return true;
            }
        }
        false
    }

    fn hit_test_charm(&self, point: Vec2, center: Vec2, angle: f32) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        // Transform point from world coordinates into local unrotated charm space.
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
                    [0.95, 0.77, 0.33, edge_aa] // Gold rim
                } else if d > 36.0 {
                    [0.09, 0.25, 0.62, edge_aa] // Deep cobalt blue
                } else if d > 22.0 {
                    [0.97, 0.98, 1.0, edge_aa] // Crisp white ring
                } else if d > 11.5 {
                    [0.24, 0.68, 0.95, edge_aa] // Cerulean iris
                } else {
                    [0.06, 0.08, 0.14, edge_aa] // Dark pupil
                };
                color = blend_over(color, base);

                // Subtle specular gloss highlight in upper-left.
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

/// Shared `wgpu` overlay renderer for chains and charms.
pub struct CharmRenderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
    charm_bind_group: wgpu::BindGroup,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    scale_factor: f32,
}

impl CharmRenderer {
    /// Initializes `wgpu` on the given window and uploads the initial charm texture.
    pub fn new(window: Arc<Window>, charm_image: &RgbaImage) -> Result<Self, RenderError> {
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
            label: Some("hangiee-device"),
            required_features: wgpu::Features::empty(),
            required_limits:
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(RenderError::RequestDevice)?;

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

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width,
            height,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("charm-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let uniforms = Uniforms {
            screen_size: [width as f32 / scale_factor, height as f32 / scale_factor],
            _pad: [0.0; 2],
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
                visibility: wgpu::ShaderStages::VERTEX,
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

        let charm_bind_group = create_charm_bind_group(&device, &queue, &texture_bgl, charm_image);

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("charm-pipeline-layout"),
            bind_group_layouts: &[Some(&uniform_bgl), Some(&texture_bgl)],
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
                    format: config.format,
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

        let vertex_capacity = 512;
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("charm-vertices"),
            size: (vertex_capacity * std::mem::size_of::<Vertex>()) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            surface,
            device,
            queue,
            config,
            pipeline,
            uniform_buffer,
            uniform_bind_group,
            charm_bind_group,
            vertex_buffer,
            vertex_capacity,
            scale_factor,
        })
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
        let uniforms = Uniforms {
            screen_size: [
                width as f32 / self.scale_factor,
                height as f32 / self.scale_factor,
            ],
            _pad: [0.0; 2],
        };
        self.queue
            .write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
    }

    /// Renders the hanging chain, clasp, shadow, and rotated charm onto a transparent background.
    ///
    /// Returns `true` if a frame was submitted and presented, or `false` if skipped.
    pub fn render(&mut self, physics: &CharmPhysics, charm_size: Vec2) -> bool {
        let vertices = build_scene_vertices(physics, charm_size, self.config.format.is_srgb());
        if vertices.len() > self.vertex_capacity {
            self.vertex_capacity = vertices.len().next_power_of_two();
            self.vertex_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("charm-vertices"),
                size: (self.vertex_capacity * std::mem::size_of::<Vertex>()) as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        self.queue
            .write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&vertices));

        let (output, suboptimal) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => (tex, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => (tex, true),
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                return false;
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return false;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                log::warn!("surface validation error while acquiring frame");
                return false;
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

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("charm-render-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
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
            pass.set_bind_group(1, &self.charm_bind_group, &[]);
            pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
            pass.draw(0..vertices.len() as u32, 0..1);
        }

        drop(view);
        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(output);
        if suboptimal {
            self.surface.configure(&self.device, &self.config);
        }
        true
    }
}

fn create_charm_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    img: &RgbaImage,
) -> wgpu::BindGroup {
    let (width, height) = img.dimensions();
    let tex_size = wgpu::Extent3d {
        width: width.max(1),
        height: height.max(1),
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("charm-texture"),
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
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("charm-sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });

    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("charm-tex-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    })
}

fn build_scene_vertices(
    physics: &CharmPhysics,
    charm_size: Vec2,
    srgb_target: bool,
) -> Vec<Vertex> {
    let nodes = physics.nodes();
    let mut verts = Vec::with_capacity(nodes.len() * 6 + 18);
    let to_target = |c: [f32; 4]| {
        if srgb_target {
            [
                srgb_to_linear(c[0]),
                srgb_to_linear(c[1]),
                srgb_to_linear(c[2]),
                c[3],
            ]
        } else {
            c
        }
    };

    // 1. Soft drop shadow underneath the charm.
    let center = physics.charm_center();
    let angle = physics.angle();
    push_rotated_quad(
        &mut verts,
        center + Vec2::new(4.0, 7.0),
        charm_size,
        angle,
        [0.0, 0.0, 0.0, 0.28],
        0.0,
    );

    // 2. Chain links along Verlet segments.
    for (i, pair) in nodes.windows(2).enumerate() {
        let a = pair[0];
        let b = pair[1];
        let mid = (a + b) * 0.5;
        let delta = b - a;
        let seg_angle = delta.y.atan2(delta.x);
        let len = delta.length().max(4.0) + 4.0;
        let width = if i % 2 == 0 { 10.0 } else { 7.5 };
        let tint = to_target(if i % 2 == 0 {
            [0.98, 0.80, 0.36, 1.0]
        } else {
            [0.86, 0.67, 0.25, 1.0]
        });
        push_rotated_quad(&mut verts, mid, Vec2::new(len, width), seg_angle, tint, 1.0);
    }

    // 3. Top clasp disc pinned to the monitor top edge.
    push_rotated_quad(
        &mut verts,
        physics.anchor() + Vec2::new(0.0, 5.0),
        Vec2::new(15.0, 15.0),
        0.0,
        to_target([0.95, 0.77, 0.34, 1.0]),
        2.0,
    );

    // 4. Main charm texture quad.
    push_rotated_quad(&mut verts, center, charm_size, angle, [1.0; 4], 0.0);

    verts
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
    mode: f32,
) {
    let hw = size.x * 0.5;
    let hh = size.y * 0.5;
    let tl = center + rotate_vec2(Vec2::new(-hw, -hh), angle);
    let tr = center + rotate_vec2(Vec2::new(hw, -hh), angle);
    let br = center + rotate_vec2(Vec2::new(hw, hh), angle);
    let bl = center + rotate_vec2(Vec2::new(-hw, hh), angle);

    let v_tl = Vertex {
        pos: [tl.x, tl.y],
        uv: [0.0, 0.0],
        color,
        mode,
    };
    let v_tr = Vertex {
        pos: [tr.x, tr.y],
        uv: [1.0, 0.0],
        color,
        mode,
    };
    let v_br = Vertex {
        pos: [br.x, br.y],
        uv: [1.0, 1.0],
        color,
        mode,
    };
    let v_bl = Vertex {
        pos: [bl.x, bl.y],
        uv: [0.0, 1.0],
        color,
        mode,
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
        assert!(mask.hit_test(physics.anchor() + Vec2::new(0.0, 6.0), &physics));
        assert!(!mask.hit_test(Vec2::new(10.0, 10.0), &physics));
    }

    #[test]
    fn srgb_to_linear_handles_endpoints_and_gamma_curve() {
        assert_eq!(srgb_to_linear(0.0), 0.0);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-5);
        assert!(srgb_to_linear(0.5) < 0.25);
    }
}

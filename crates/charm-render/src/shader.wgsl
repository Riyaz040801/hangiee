struct Uniforms {
    screen_size: vec2<f32>,
    encode_srgb: f32,
    _pad: f32,
};

@group(0) @binding(0)
var<uniform> uniforms: Uniforms;

@group(1) @binding(0)
var t_charm: texture_2d<f32>;

@group(1) @binding(1)
var s_charm: sampler;

@group(2) @binding(0)
var t_link: texture_2d<f32>;

@group(2) @binding(1)
var s_link: sampler;

@group(3) @binding(0)
var t_clasp: texture_2d<f32>;

@group(3) @binding(1)
var s_clasp: sampler;

struct VertexInput {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) params: vec4<f32>, // x = mode, y = aux0, z = aux1, w = aux2
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) params: vec4<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let ndc_x = (in.pos.x / uniforms.screen_size.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (in.pos.y / uniforms.screen_size.y) * 2.0;
    out.clip_position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    out.params = in.params;
    return out;
}

fn linear_to_srgb_chan(c: f32) -> f32 {
    if c <= 0.0031308 {
        return c * 12.92;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

fn premul(rgb_in: vec3<f32>, alpha_in: f32) -> vec4<f32> {
    let a = clamp(alpha_in, 0.0, 1.0);
    var rgb = clamp(rgb_in, vec3<f32>(0.0), vec3<f32>(1.0));
    if uniforms.encode_srgb > 0.5 {
        rgb = vec3<f32>(
            linear_to_srgb_chan(rgb.r),
            linear_to_srgb_chan(rgb.g),
            linear_to_srgb_chan(rgb.b),
        );
    }
    return vec4<f32>(rgb * a, a);
}

fn sample_charm_alpha(uv: vec2<f32>) -> f32 {
    let a = textureSample(t_charm, s_charm, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0))).a;
    let inside = step(0.0, uv.x) * step(uv.x, 1.0) * step(0.0, uv.y) * step(uv.y, 1.0);
    return a * inside;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let mode = i32(round(in.params.x));

    if mode == 0 {
        // Textured charm quad with world-space diagonal gloss sheen.
        let tex = textureSample(t_charm, s_charm, in.uv);
        let alpha = tex.a * in.color.a;
        let sheen_strength = in.params.y;
        let tilt = in.params.z;
        let aspect = max(in.params.w, 0.1);
        let centered = (in.uv - vec2<f32>(0.5, 0.5)) * vec2<f32>(aspect, 1.0);
        let light_angle = 0.65 - tilt;
        let diag = centered.x * cos(light_angle) + centered.y * sin(light_angle);
        let band = exp(-pow((diag + 0.12) * 5.2, 2.0));
        let rgb = tex.rgb * in.color.rgb + vec3<f32>(band * sheen_strength * 0.65);
        return premul(rgb, alpha);
    }

    if mode == 12 {
        // Soft multi-tap blurred alpha shadow silhouette of the charm texture.
        let r = 0.026;
        var a_sum = sample_charm_alpha(in.uv) * 0.28;
        a_sum += sample_charm_alpha(in.uv + vec2<f32>(r, 0.0)) * 0.12;
        a_sum += sample_charm_alpha(in.uv + vec2<f32>(-r, 0.0)) * 0.12;
        a_sum += sample_charm_alpha(in.uv + vec2<f32>(0.0, r)) * 0.12;
        a_sum += sample_charm_alpha(in.uv + vec2<f32>(0.0, -r)) * 0.12;
        a_sum += sample_charm_alpha(in.uv + vec2<f32>(r * 0.7, r * 0.7)) * 0.06;
        a_sum += sample_charm_alpha(in.uv + vec2<f32>(-r * 0.7, r * 0.7)) * 0.06;
        a_sum += sample_charm_alpha(in.uv + vec2<f32>(r * 0.7, -r * 0.7)) * 0.06;
        a_sum += sample_charm_alpha(in.uv + vec2<f32>(-r * 0.7, -r * 0.7)) * 0.06;
        return premul(in.color.rgb, a_sum * in.color.a);
    }

    if mode == 7 {
        // Custom repeating link PNG segment (in.uv oriented upright along segment).
        let tex = textureSample(t_link, s_link, in.uv);
        return premul(tex.rgb * in.color.rgb, tex.a * in.color.a);
    }

    if mode == 17 {
        // Custom imported PNG clasp image.
        let tex = textureSample(t_clasp, s_clasp, in.uv);
        return premul(tex.rgb * in.color.rgb, tex.a * in.color.a);
    }

    let p = in.uv * 2.0 - vec2<f32>(1.0, 1.0);

    if mode == 13 {
        // Spider Web: delicate silk spine with radial web cross-threads and dew highlights.
        let spine = 1.0 - smoothstep(0.06, 0.16, abs(p.y));
        let u_rep = fract(in.uv.x * 2.0) * 2.0 - 1.0;
        let spoke = 1.0 - smoothstep(0.05, 0.13, abs(abs(p.y) - (1.0 - abs(u_rep)) * 0.78));
        let arch = 1.0 - smoothstep(0.05, 0.13, abs(abs(p.y) - (0.36 + 0.18 * cos(u_rep * 2.6))));
        let node = 1.0 - smoothstep(0.14, 0.24, length(vec2<f32>(u_rep, p.y)));
        let mask = max(max(spine, spoke * 0.85), max(arch * 0.78, node * 0.9));
        let silk_rgb = mix(in.color.rgb, vec3<f32>(0.96, 0.98, 1.0), 0.55);
        return premul(silk_rgb, in.color.a * mask);
    }

    if mode == 14 {
        // Venom Web: glossy dark organic symbiote strands with branching tendrils.
        let wave = sin(in.uv.x * 6.28318 + in.params.y * 1.7) * 0.20;
        let core = 1.0 - smoothstep(0.22, 0.42, abs(p.y - wave));
        let tendril_y = sin(in.uv.x * 12.5663 - in.params.y * 2.3) * 0.62;
        let tendril = 1.0 - smoothstep(0.08, 0.22, abs(p.y - tendril_y));
        let mask = max(core, tendril * 0.88);
        let dark_base = mix(vec3<f32>(0.04, 0.04, 0.06), in.color.rgb * 0.28, 0.35);
        let wet_spec = (1.0 - smoothstep(0.04, 0.16, abs(p.y - wave + 0.10))) * core * 0.58;
        return premul(dark_base + vec3<f32>(wet_spec), in.color.a * mask);
    }

    if mode == 15 {
        // Chain Web: interlocked metallic links bridged with fine cross-webbing.
        let q = vec2<f32>(abs(p.x), abs(p.y));
        let outer = length(vec2<f32>(max(q.x - 0.35, 0.0), q.y));
        let ring = abs(outer - 0.38);
        let metal = 1.0 - smoothstep(0.14, 0.25, ring);
        let web_x = 1.0 - smoothstep(0.04, 0.12, abs(abs(p.y) - abs(p.x) * 0.75)) * step(abs(p.x), 0.85);
        let web_mid = (1.0 - smoothstep(0.04, 0.11, abs(p.y))) * 0.65;
        let mask = max(metal, max(web_x * 0.75, web_mid));
        let hi = smoothstep(0.55, -0.55, p.y) * 0.24 * metal;
        let rgb = mix(vec3<f32>(0.90, 0.92, 0.96), in.color.rgb + vec3<f32>(hi), metal);
        return premul(rgb, in.color.a * mask);
    }

    if mode == 16 {
        // Flower String: delicate vine thread with 5-petal blossoms along each segment.
        let stem = 1.0 - smoothstep(0.06, 0.15, abs(p.y));
        let fc = vec2<f32>(p.x * 1.15, p.y);
        let r = length(fc);
        let a = atan2(fc.y, fc.x);
        let petal_r = 0.44 + 0.24 * cos(a * 5.0 + in.params.y * 1.1);
        let petals = 1.0 - smoothstep(petal_r - 0.10, petal_r + 0.08, r);
        let center_dot = 1.0 - smoothstep(0.13, 0.22, r);
        let mask = max(stem, petals);
        let vine_rgb = vec3<f32>(0.38, 0.56, 0.42);
        let petal_rgb = in.color.rgb + vec3<f32>((1.0 - smoothstep(0.15, 0.45, r)) * 0.14);
        var rgb = mix(vine_rgb, petal_rgb, petals);
        rgb = mix(rgb, vec3<f32>(0.98, 0.90, 0.62), center_dot);
        return premul(rgb, in.color.a * mask);
    }

    if mode == 1 {
        // Metal curb links: beveled oval ring with specular highlight.
        let q = vec2<f32>(abs(p.x), abs(p.y));
        let outer = length(vec2<f32>(max(q.x - 0.35, 0.0), q.y));
        let ring = abs(outer - 0.38);
        let stroke = 1.0 - smoothstep(0.14, 0.25, ring);
        let highlight = smoothstep(0.55, -0.55, p.y) * 0.26;
        return premul(in.color.rgb + vec3<f32>(highlight), in.color.a * stroke);
    }

    if mode == 2 {
        // Ball-bead chain: 3D shaded metallic spheres along segment.
        let u = fract(in.uv.x * 2.0) * 2.0 - 1.0;
        let d = length(vec2<f32>(u * 0.85, p.y));
        let mask = 1.0 - smoothstep(0.68, 0.84, d);
        let shade = clamp(1.0 - d * 0.45, 0.4, 1.0);
        let spec = exp(-pow(length(vec2<f32>(u + 0.22, p.y + 0.26)) * 3.8, 2.0)) * 0.45;
        return premul(in.color.rgb * shade + vec3<f32>(spec), in.color.a * mask);
    }

    if mode == 3 {
        // Pearl / Kandi beads: large smooth glossy beads with soft rim iridescence.
        let d = length(vec2<f32>(p.x * 0.82, p.y * 0.92));
        let mask = 1.0 - smoothstep(0.76, 0.92, d);
        let rim = smoothstep(0.35, 0.85, d) * 0.18;
        let pearl = mix(in.color.rgb, vec3<f32>(0.98, 0.96, 1.0), 0.35 - rim * 0.4);
        let spec = exp(-pow(length(p + vec2<f32>(0.26, 0.28)) * 3.6, 2.0)) * 0.65;
        return premul(pearl + vec3<f32>(spec), in.color.a * mask);
    }

    if mode == 4 {
        // Braided cord: woven diagonal criss-cross fibers.
        let edge = 1.0 - smoothstep(0.52, 0.72, abs(p.y));
        let weave_a = sin((in.uv.x * 16.0 + p.y * 2.2) * 3.14159);
        let weave_b = sin((in.uv.x * 16.0 - p.y * 2.2) * 3.14159);
        let braid = 0.72 + 0.28 * max(weave_a, weave_b);
        return premul(in.color.rgb * braid, in.color.a * edge);
    }

    if mode == 5 {
        // Satin ribbon: crisp flat strip with soft vertical fold sheen.
        let edge = 1.0 - smoothstep(0.68, 0.84, abs(p.y));
        let center_sheen = exp(-pow(p.y * 2.4, 2.0)) * 0.25;
        let selvedge = smoothstep(0.52, 0.75, abs(p.y)) * 0.16;
        return premul(in.color.rgb + vec3<f32>(center_sheen - selvedge), in.color.a * edge);
    }

    if mode == 6 {
        // Neon wire: intense bright core + soft outer bloom halo.
        let dist = abs(p.y);
        let core = 1.0 - smoothstep(0.14, 0.32, dist);
        let glow = exp(-dist * 3.4) * 0.72;
        let alpha = max(core, glow) * in.color.a;
        let rgb = mix(in.color.rgb, vec3<f32>(1.0), core * 0.72);
        return premul(rgb, alpha);
    }

    if mode == 8 {
        // Clasp: Upright hanging lobster clasp with top pin and bottom attachment eye.
        let body_q = vec2<f32>(p.x * 1.45, (p.y + 0.04) * 0.92);
        let ring = abs(length(body_q) - 0.50);
        let body = 1.0 - smoothstep(0.16, 0.28, ring);
        let top_pin = 1.0 - smoothstep(0.18, 0.30, length(p - vec2<f32>(0.0, -0.68)));
        let lever = 1.0 - smoothstep(0.13, 0.24, length(p - vec2<f32>(0.36, -0.10)));
        let mask = max(max(body, top_pin), lever);
        let hi = smoothstep(0.5, -0.5, p.y) * 0.24;
        return premul(in.color.rgb + vec3<f32>(hi), in.color.a * mask);
    }

    if mode == 9 {
        // Clasp: Split ring (double keyring circle).
        let r = length(p);
        let outer = 1.0 - smoothstep(0.08, 0.18, abs(r - 0.68));
        let inner = 1.0 - smoothstep(0.06, 0.15, abs(r - 0.44));
        let mask = max(outer, inner);
        return premul(in.color.rgb + vec3<f32>(0.15), in.color.a * mask);
    }

    if mode == 10 {
        // Clasp: Magnetic barrel cylinder with center seam.
        let rx = 1.0 - smoothstep(0.58, 0.72, abs(p.x));
        let ry = 1.0 - smoothstep(0.70, 0.86, abs(p.y));
        let mask = rx * ry;
        let seam = 1.0 - (1.0 - smoothstep(0.04, 0.12, abs(p.y))) * 0.45;
        let shade = (0.78 + 0.28 * (1.0 - abs(p.x))) * seam;
        return premul(in.color.rgb * shade, in.color.a * mask);
    }

    // Mode 11: Clasp: Ribbon bow.
    let wing_l = length(vec2<f32>((p.x + 0.42) * 1.3, p.y * (1.4 - abs(p.x) * 0.5)));
    let wing_r = length(vec2<f32>((p.x - 0.42) * 1.3, p.y * (1.4 - abs(p.x) * 0.5)));
    let knot = length(p * 2.2);
    let wings = 1.0 - smoothstep(0.45, 0.62, min(wing_l, wing_r));
    let center_knot = 1.0 - smoothstep(0.42, 0.60, knot);
    let mask = max(wings, center_knot);
    return premul(in.color.rgb + vec3<f32>(center_knot * 0.12), in.color.a * mask);
}

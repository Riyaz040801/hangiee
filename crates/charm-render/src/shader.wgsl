struct Uniforms {
    screen_size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> uniforms: Uniforms;

@group(1) @binding(0)
var t_charm: texture_2d<f32>;

@group(1) @binding(1)
var s_charm: sampler;

struct VertexInput {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) mode: f32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) mode: f32,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let ndc_x = (in.pos.x / uniforms.screen_size.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (in.pos.y / uniforms.screen_size.y) * 2.0;
    out.clip_position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    out.mode = in.mode;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if in.mode < 0.5 {
        // Textured charm quad (straight alpha converted to premultiplied output).
        let tex = textureSample(t_charm, s_charm, in.uv);
        let alpha = tex.a * in.color.a;
        return vec4<f32>(tex.rgb * in.color.rgb * alpha, alpha);
    } else if in.mode < 1.5 {
        // Procedural metallic chain link capsule with subtle specular highlight.
        let p = in.uv * 2.0 - vec2<f32>(1.0, 1.0);
        let q = vec2<f32>(abs(p.x), abs(p.y));
        let outer = length(vec2<f32>(max(q.x - 0.35, 0.0), q.y));
        let ring = abs(outer - 0.38);
        let stroke = 1.0 - smoothstep(0.14, 0.24, ring);
        let highlight = smoothstep(0.5, -0.5, p.y) * 0.22;
        let rgb = clamp(in.color.rgb + vec3<f32>(highlight), vec3<f32>(0.0), vec3<f32>(1.0));
        let alpha = in.color.a * stroke;
        return vec4<f32>(rgb * alpha, alpha);
    } else {
        // Soft circular clasp/pin disc.
        let p = in.uv * 2.0 - vec2<f32>(1.0, 1.0);
        let dist = length(p);
        let disc = 1.0 - smoothstep(0.75, 0.95, dist);
        let rim = smoothstep(0.45, 0.72, dist) * 0.15;
        let rgb = clamp(in.color.rgb - vec3<f32>(rim), vec3<f32>(0.0), vec3<f32>(1.0));
        let alpha = in.color.a * disc;
        return vec4<f32>(rgb * alpha, alpha);
    }
}

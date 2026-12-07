// The pause menu's grey, dim backdrop (see `pause_dim.rs`).

@group(0) @binding(0) var screen_texture: texture_2d<f32>;
@group(0) @binding(1) var texture_sampler: sampler;

struct PauseDim {
    desaturate: f32,
    dim: f32,
    _pad: vec2<f32>,
}
@group(0) @binding(2) var<uniform> dim: PauseDim;

struct Input {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@fragment
fn fragment(in: Input) -> @location(0) vec4<f32> {
    let c = textureSample(screen_texture, texture_sampler, in.uv).rgb;
    let luma = dot(c, vec3(0.2126, 0.7152, 0.0722));
    return vec4(mix(c, vec3(luma), dim.desaturate) * dim.dim, 1.0);
}

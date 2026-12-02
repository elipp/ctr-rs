// The start banner's wave (see `banner.rs`): each vertex is moved out of the flat cloth and lit by
// its place along it. `ClothWave` has the wave's shape and how far into its cycle it is.

import bevy_pbr::render::mesh_functions::{get_world_from_local, mesh_position_local_to_world};
import package::view_output::{ViewOutput, view_output};

// `ClothWave` of `banner.rs`.
struct ClothWave {
    ticks: f32,
    amplitude: f32,
    cycle_ticks: f32,
    light_lead: f32,
    light_swing: f32,
    along_scale: f32,
    along_offset: f32,
    unit: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> wave: ClothWave;

struct ClothVertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(5) color: vec4<f32>,
}

const TAU: f32 = 6.283185307179586;

fn angle(at: f32) -> f32 {
    return TAU * (at / 4.0 + wave.ticks) / wave.cycle_ticks;
}

@vertex
fn vertex(in: ClothVertex) -> ViewOutput {
    // In model units, 0 to 255; the outer quarters wave less, toward nothing at the ends.
    let along = in.position.x * wave.along_scale - wave.along_offset;
    let taper = clamp(min(along / 64.0, (256.0 - along) / 64.0), 0.0, 1.0);
    let height = wave.amplitude * sin(angle(along + wave.light_lead)) * taper;
    // Through the display gamma, as `render::mesh::vertex_channel`.
    let light = pow(1.0 + wave.light_swing * sin(angle(along)), 2.2);
    let local = vec3<f32>(in.position.xy, in.position.z + height * wave.unit);
    let world = mesh_position_local_to_world(
        get_world_from_local(in.instance_index),
        vec4<f32>(local, 1.0),
    );
    return view_output(
        in.instance_index,
        world.xyz,
        in.uv,
        in.color * vec4<f32>(light, light, light, 1.0),
    );
}

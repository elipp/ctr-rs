// The sky dome (see `sky.rs`): its vertices are relative to the eye of whichever view draws it, so
// only the view's rotation applies. It sits just in front of the far plane (0, reverse-Z), behind
// everything else and in front of the backdrop (`backdrop.wesl`), which is at 0. Each face is at
// its own depth, from `DOME_DEPTH` up to twice it, nearer the later retail draws it.

import bevy_pbr::render::mesh_view_bindings::view;
import package::view_output::{ViewOutput, view_output};

// Farther than anything of a track can be (a track is about 1000 units across, the near plane is
// 0.1, so 1e-4 at least). A thousand faces are 1e-9 apart, the rounding of a depth here ~1e-13.
const DOME_DEPTH: f32 = 1e-6;

struct SkyVertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
    @location(5) color: vec4<f32>,
    @location(8) layer: f32,
}

@vertex
fn vertex(in: SkyVertex) -> ViewOutput {
    let world = view.world_position + in.position;
    var out = view_output(in.instance_index, world, vec2<f32>(0.0), in.color);
    out.position.z = DOME_DEPTH * (1.0 + in.layer) * out.position.w;
    return out;
}

// The sky dome (see `sky.rs`): its vertices are relative to the eye of whichever view draws it, so
// only the view's rotation applies, and it sits on the far plane (0, reverse-Z), behind everything.

import bevy_pbr::render::mesh_view_bindings::view;
import package::view_output::{ViewOutput, view_output};

struct SkyVertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
    @location(5) color: vec4<f32>,
}

@vertex
fn vertex(in: SkyVertex) -> ViewOutput {
    let world = view.world_position + in.position;
    var out = view_output(in.instance_index, world, vec2<f32>(0.0), in.color);
    out.position.z = 0.0;
    return out;
}

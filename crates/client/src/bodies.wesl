// The body of a kart, posed by the GPU (see `bodies.rs`). The mesh is the same whatever the pose: a
// vertex says which of the model's vertices it is, `frames` has where that is in every frame, and
// the row of `bodies` that the entity's tag gives says which frames to show and how they blend.

import bevy_pbr::render::{
    forward_io::{FragmentOutput, VertexOutput},
    mesh_functions::{get_tag, get_world_from_local, mesh_position_local_to_world},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
};
import package::view_output::{ViewOutput, view_output};

// `BodyState` of `bodies.rs`.
struct BodyState {
    earlier: u32,
    later: u32,
    t: f32,
    held: u32,
    held_weight: f32,
    burnt: u32,
    _pad_a: u32,
    _pad_b: u32,
}

// Three floats a vertex.
@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<storage> frames: array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var<storage> bodies: array<BodyState>;

// The tag of a part: its row, and which side of the water line it is cut to (`bodies.rs`).
const ROW: u32 = 0x3fffffffu;
const OVER: u32 = 0x40000000u;
const UNDER: u32 = 0x80000000u;
// `vehicle::force::WATERLINE_Y` (`bodies.rs` checks that it is this).
const WATERLINE: f32 = 0.0;

struct BodyVertex {
    @builtin(instance_index) instance_index: u32,
    @location(2) uv: vec2<f32>,
    @location(5) color: vec4<f32>,
    @location(8) model_vertex: u32,
}

fn position_in(first: u32, model_vertex: u32) -> vec3<f32> {
    let at = (first + model_vertex) * 3u;
    return vec3<f32>(frames[at], frames[at + 1u], frames[at + 2u]);
}

@vertex
fn vertex(in: BodyVertex) -> ViewOutput {
    let body = bodies[get_tag(in.instance_index) & ROW];
    let earlier = position_in(body.earlier, in.model_vertex);
    let later = position_in(body.later, in.model_vertex);
    let held = position_in(body.held, in.model_vertex);
    let posed = mix(mix(earlier, later, body.t), held, body.held_weight);
    let world = mesh_position_local_to_world(
        get_world_from_local(in.instance_index),
        vec4<f32>(posed, 1.0),
    ).xyz;
    let color = select(in.color, vec4<f32>(0.0, 0.0, 0.0, 1.0), body.burnt != 0u);
    return view_output(in.instance_index, world, in.uv, color);
}

// Bevy's (`pbr.wesl`) for an unlit material, and the cut at the water line.
@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
@if(BODY_CUT) {
    let tag = get_tag(in.instance_index);
    let under = in.world_position.y < WATERLINE;
    if ((tag & OVER) != 0u && under) || ((tag & UNDER) != 0u && !under) {
        discard;
    }
}
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr_input, pbr_input.material.base_color);
    return out;
}

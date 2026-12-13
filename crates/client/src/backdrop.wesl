// What is behind the sky dome (see `sky.rs`), per view: retail's clear colors (`CAM_ClearScreen`),
// the top one above a line that the camera's pitch moves and the bottom one under it, and over
// them the glow bands (`CAM_SkyboxGlow`). Both are in rows of retail's 1P view (216 high, 512
// wide), which a view of ours scales to by its projection, as the dome does. The pitch moves the
// two lines at retail's rates, which are not the projection's: the glow is not fixed to the world.

import bevy_pbr::render::mesh_view_bindings::view;

// `Backdrop` of `sky.rs`: colors as the framebuffer's bytes over 255, mixed as the GPU did.
struct Backdrop {
    top: vec4<f32>,
    bottom: vec4<f32>,
    // Per band: its rows above the horizon (x from, y to); empty where `x == y`.
    rows: array<vec4<f32>, 3>,
    color_from: array<vec4<f32>, 3>,
    color_to: array<vec4<f32>, 3>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> backdrop: Backdrop;

// Retail's 1P view, in rows (up) and columns (right) for a tangent of 1 from its center: a screen
// distance of 256 columns, and 108 rows for the tangent of 0.75 (`scene::setup`'s projection).
const ROWS_PER_TAN: f32 = 144.0;
const COLUMNS_PER_TAN: f32 = 256.0;
const TAU: f32 = 6.2831855;

@vertex
fn vertex(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    // The mesh is one triangle over the whole view, in clip space; at the far plane.
    return vec4<f32>(position.xy, 0.0, 1.0);
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

@fragment
fn fragment(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let viewport = view.viewport;
    let ndc = vec2<f32>(
        (at.x - viewport.x) / viewport.z * 2.0 - 1.0,
        1.0 - (at.y - viewport.y) / viewport.w * 2.0,
    );
    let column = ndc.x / view.clip_from_view[0][0] * COLUMNS_PER_TAN;
    let row = ndc.y / view.clip_from_view[1][1] * ROWS_PER_TAN;

    // The view's pitch in retail's angle units (`rot[0] - 0x800`, up positive) and its roll.
    let forward = -view.world_from_view[2].xyz;
    let pitch = asin(clamp(forward.y, -1.0, 1.0)) * 4096.0 / TAU;
    let roll = atan2(view.world_from_view[0].y, view.world_from_view[1].y);

    // `CAM_ClearScreen`: the split is `pitch >> 3` rows under the middle, not tilted.
    var color = select(backdrop.bottom.rgb, backdrop.top.rgb, row >= -pitch / 8.0);

    // `CAM_SkyboxGlow`: the horizon is `pitch * 0x78 >> 10` rows under the middle, and tilted by
    // half the roll's tangent per column, the way the world's horizon goes. Band 0 over the others.
    let tilt = clamp(tan(roll), -64.0, 64.0) * 0.5;
    let above = row + pitch * 120.0 / 1024.0 + tilt * column;
    for (var i = 2; i >= 0; i--) {
        let start = backdrop.rows[i].x;
        let end = backdrop.rows[i].y;
        if start != end && above <= max(start, end) && above >= min(start, end) {
            let t = (start - above) / (start - end);
            color = mix(backdrop.color_from[i].rgb, backdrop.color_to[i].rgb, t);
        }
    }
    return vec4<f32>(to_linear(color), 1.0);
}

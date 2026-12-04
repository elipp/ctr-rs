// A track select row's badge (`track_badges.rs`). Earned, its picture tinted. Not, an empty
// socket in its shape: a hollow with a rim along its edge, lit from the top left, so the rim's
// upper-left walls are in shade. Within one texel of the menu of the edge is rim.
//
// Every field a vec4 for WebGL2's uniform layout; the samples are in branches, so level 0 by hand.

struct Badge {
    // The badge in the picture: uv min (xy), max (zw).
    rect: vec4<f32>,
    // The rim's width in uv (xy), and 1 for a socket (z).
    rim: vec4<f32>,
    // What an earned badge's picture is multiplied by.
    tint: vec4<f32>,
}

@group(1) @binding(0) var<uniform> badge: Badge;
@group(1) @binding(1) var picture: texture_2d<f32>;
@group(1) @binding(2) var picture_sampler: sampler;

// Linear: on screen the rim is about 0.15 and 0.35 grey.
const HOLLOW: vec4<f32> = vec4(0.0, 0.0, 0.0, 0.8);
const RIM_SHADE: vec4<f32> = vec4(0.02, 0.02, 0.02, 0.95);
const RIM_LIT: vec4<f32> = vec4(0.10, 0.10, 0.10, 0.95);

fn texel(p: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(picture, picture_sampler, p, 0.0);
}

fn inside(p: vec2<f32>) -> bool {
    if any(p < badge.rect.xy) || any(p > badge.rect.zw) {
        return false;
    }
    return texel(p).a >= 0.5;
}

@fragment
fn fragment(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let p = mix(badge.rect.xy, badge.rect.zw, uv);
    if badge.rim.z < 0.5 {
        return texel(p) * badge.tint;
    }
    if !inside(p) {
        return vec4(0.0);
    }
    let r = badge.rim.xy;
    if !inside(p - vec2(r.x, 0.0)) || !inside(p - vec2(0.0, r.y)) || !inside(p - r) {
        return RIM_SHADE;
    }
    if !inside(p + vec2(r.x, 0.0)) || !inside(p + vec2(0.0, r.y)) || !inside(p + r) {
        return RIM_LIT;
    }
    return HOLLOW;
}

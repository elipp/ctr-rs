// A track select row's badge (`track_badges.rs`). Earned, its picture tinted as retail's
// POLY_GT4 shades it: a colour per corner, each of its two triangles (0 1 2, 1 2 3) Gouraud
// between its three, in the PS1's gamma-encoded colour. Not, an empty
// socket in its shape: a hollow with a rim along its edge, lit from the top left, so the rim's
// upper-left walls are in shade. Within one texel of the menu of the edge is rim.
//
// Every field a vec4 for WebGL2's uniform layout; the samples are in branches, so level 0 by hand.

struct Badge {
    // The badge in the picture: uv min (xy), max (zw).
    rect: vec4<f32>,
    // The rim's width in uv (xy), and 1 for a socket (z).
    rim: vec4<f32>,
    // What an earned badge's picture is multiplied by at each corner, sRGB: top left, top right,
    // bottom left, bottom right.
    corners: array<vec4<f32>, 4>,
}

@group(1) @binding(0) var<uniform> badge: Badge;
@group(1) @binding(1) var picture: texture_2d<f32>;
@group(1) @binding(2) var picture_sampler: sampler;

// Linear: on screen the rim is about 0.15 and 0.35 grey.
const HOLLOW: vec4<f32> = vec4(0.0, 0.0, 0.0, 0.8);
const RIM_SHADE: vec4<f32> = vec4(0.02, 0.02, 0.02, 0.95);
const RIM_LIT: vec4<f32> = vec4(0.10, 0.10, 0.10, 0.95);

fn tint(uv: vec2<f32>) -> vec4<f32> {
    let c = badge.corners;
    var t: vec4<f32>;
    if uv.x + uv.y <= 1.0 {
        t = c[0] + (c[1] - c[0]) * uv.x + (c[2] - c[0]) * uv.y;
    } else {
        t = c[3] + (c[2] - c[3]) * (1.0 - uv.x) + (c[1] - c[3]) * (1.0 - uv.y);
    }
    let low = t.rgb / 12.92;
    let high = pow((t.rgb + 0.055) / 1.055, vec3(2.4));
    return vec4(select(high, low, t.rgb <= vec3(0.04045)), t.a);
}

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
        return texel(p) * tint(uv);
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

// A shadow receiver's fragments (receiver.frag): the face's lit colour or its shadowed
// one by the sun's atlas, faded into the fog, then through the frame's dither into the frame.
//
// The atlas is read texel by texel (the Raspberry Pi's GPU does not filter depth): the four round the
// pixel's place are each compared with its depth and weighed by how near they are (2 x 2 PCF, as the
// FPGA's shadow unit). Outside the rect's window a pixel looks in the second rect (the world's far
// cascade) if there is one and it is inside that, and is lit otherwise; a place deeper than the box's far
// side compares as at it (so ground far under a caster is still in its shadow).
#include "push.glsl"
#include "dither.glsl"
layout(set = 1, binding = 0) uniform texture2D atlas_t;
layout(set = 1, binding = 1) uniform sampler atlas_s;
#define atlas sampler2D(atlas_t, atlas_s)
layout(location = 0) flat in vec3 v_col;
layout(location = 1) in float v_clear;
layout(location = 2) flat in vec3 v_shade;
layout(location = 3) in vec3 v_atlas;
layout(location = 4) in vec3 v_far;
layout(location = 0) out vec4 color;
#include "texture.glsl"

bool inside(vec2 at, vec4 window) {
    return all(greaterThanEqual(at, window.xy)) && all(lessThanEqual(at, window.zw + 1.0));
}

float lit() {
    vec3 place = v_atlas;
    vec4 window = pc.window;
    if (!inside(place.xy, window)) {
        place = v_far;
        window = pc.far_window;
        if (window.z <= 0.0 || !inside(place.xy, window)) {
            return 1.0;
        }
    }
    vec2 at = place.xy;
    float depth = min(place.z, 1.0);
    vec2 t = at - 0.5;
    vec2 b = floor(t);
    vec2 f = t - b;
    ivec2 lo = ivec2(window.xy);
    ivec2 hi = ivec2(window.zw);
    ivec2 i = ivec2(b);
    float s00 = step(depth, texelFetch(atlas, clamp(i, lo, hi), 0).r);
    float s10 = step(depth, texelFetch(atlas, clamp(i + ivec2(1, 0), lo, hi), 0).r);
    float s01 = step(depth, texelFetch(atlas, clamp(i + ivec2(0, 1), lo, hi), 0).r);
    float s11 = step(depth, texelFetch(atlas, clamp(i + ivec2(1, 1), lo, hi), 0).r);
    return mix(mix(s00, s10, f.x), mix(s01, s11, f.x), f.y);
}

void main() {
#ifdef OWN
    // (Drawn over pixels already drawn: outside the rect they stay as they are.)
    if (!inside(v_atlas.xy, pc.window)) discard;
#endif
    vec3 rgb = textured(mix(v_shade, v_col, lit()));
    color = dither_out(mix(pc.fog.rgb, rgb, v_clear) * (1.0 + pc.flash), gl_FragCoord, pc.seed, pc.fog.a);
}

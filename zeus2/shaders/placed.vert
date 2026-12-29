#version 450
#extension GL_GOOGLE_include_directive : require
#define LIT
#include "push.glsl"
#include "world.glsl"
#include "placed.glsl"
#include "surface.glsl"
// As lit.vert, the mesh drawn at many places (placed.glsl; scenery): each place has its own share of
// the sun and its own number for the snow, and the draw's space is the world's.
layout(location = 0) in vec3 pos;
layout(location = 1) in vec4 col;   // the face's colour in full sun; a: its material and its number for the snow
layout(location = 2) in vec4 nrm;   // its normal, 0..1 for -1..1; a: how much of the sun it is let have
layout(location = 0) flat out vec3 v_col;
layout(location = 1) out float v_clear;
layout(location = 2) flat out vec3 v_shade;
layout(location = 3) out vec3 v_atlas;
layout(location = 4) out vec3 v_far;

void main() {
    vec4 p = vec4(placed(pos), 1.0);
    gl_Position = pc.clip * p;
    v_clear = clear_of_fog(p.xyz);
    vec2 made = surface_of(col.a);
    surfaced(made.x, pos, nrm.xyz * 2.0 - 1.0, gl_Position.w);
    vec3 n = turned(normalize(nrm.xyz * 2.0 - 1.0));
    float ambient = pc.lit_light.x;
    float k = ambient + pc.lit_light.y * max(dot(n, pc.lit_sun.xyz), 0.0) * nrm.a * par.x * pc.lit_sun.a;
    float under = pc.lit_light.z > 0.0 ? cover(dot(n, pc.lit_up.xyz), min(par.y + 0.18 * made.y, 1.0)) : 0.0;
    vec3 lit = snowed(col.rgb, k, under);
    vec3 shade = snowed(col.rgb, ambient, under);
    if (pc.lit_light.w > 0.0) {
        float y = dot(pc.lit_up.xyz, p.xyz) + pc.lit_up.w;
        lit = misted(lit, y);
        shade = misted(shade, y);
    }
    v_col = mix(lit, pc.lit_glow.rgb, pc.lit_glow.a);
    v_shade = shade;
    v_atlas = vec3(dot(pc.atlas_u, p), dot(pc.atlas_v, p), dot(pc.atlas_d, p));
    v_far = vec3(dot(pc.far_u, p), dot(pc.far_v, p), dot(pc.far_d, p));
}

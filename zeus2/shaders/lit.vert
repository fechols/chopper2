#version 450
#extension GL_GOOGLE_include_directive : require
#define LIT
#include "push.glsl"
#include "world.glsl"
#include "surface.glsl"
// A mesh kept on the GPU as it was made (scenery, units, the cockpit's pieces): each face's colour in
// full sun and its normal, on its provoking vertex. Lit here by the draw's light (Light::face), so no
// vertex is touched as the light, the weather or the mesh's place changes.
layout(location = 0) in vec3 pos;
layout(location = 1) in vec4 col;   // the face's colour in full sun; a: its material and its number for the snow
layout(location = 2) in vec4 nrm;   // its normal, 0..1 for -1..1; a: how much of the sun it is let have
layout(location = 0) flat out vec3 v_col;
layout(location = 1) out float v_clear;
layout(location = 2) flat out vec3 v_shade;
layout(location = 3) out vec3 v_atlas;
layout(location = 4) out vec3 v_far;

void main() {
    vec4 p = vec4(pos, 1.0);
    gl_Position = pc.clip * p;
    v_clear = clear_of_fog(pos);
    vec3 n = nrm.xyz * 2.0 - 1.0;
    v_atlas = vec3(dot(pc.atlas_u, p), dot(pc.atlas_v, p), dot(pc.atlas_d, p));
    v_far = vec3(dot(pc.far_u, p), dot(pc.far_v, p), dot(pc.far_d, p));
    if (dot(n, n) < 0.01) {
        // No normal: the face shines by itself (a lamp), its colour as it is.
        v_col = col.rgb;
        v_shade = col.rgb;
        surfaced(0.0, pos, vec3(0.0, 1.0, 0.0), 0.0);
        return;
    }
    n = normalize(n);
    vec2 made = surface_of(col.a);
    surfaced(made.x, pos, n, gl_Position.w);
    float ambient = pc.lit_light.x;
    float k = ambient + pc.lit_light.y * max(dot(n, pc.lit_sun.xyz), 0.0) * nrm.a * pc.lit_sun.a;
    float under = pc.lit_light.z > 0.0 ? cover(dot(n, pc.lit_up.xyz), made.y) : 0.0;
    vec3 lit = snowed(col.rgb, k, under);
    vec3 shade = snowed(col.rgb, ambient, under);
    if (pc.lit_light.w > 0.0) {
        float y = dot(pc.lit_up.xyz, pos) + pc.lit_up.w;
        lit = misted(lit, y);
        shade = misted(shade, y);
    }
    v_col = mix(lit, pc.lit_glow.rgb, pc.lit_glow.a);
    v_shade = shade;
}

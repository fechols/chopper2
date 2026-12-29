#version 450
#extension GL_GOOGLE_include_directive : require
#define LIT
#include "push.glsl"
#include "world.glsl"
#include "surface.glsl"
// A mesh kept once and drawn as many parts (list::Part; island life): each part an instance with its own
// place (three rows of a matrix), colour and share of the sun. The CPU writes one record a part; every
// vertex is made, placed and lit here.
layout(location = 0) in vec3 pos;
layout(location = 1) in vec4 col;   // the face's colour; a: its material (0: the part's), and 1 if the part's colour tints it (128: as it is)
layout(location = 2) in vec4 nrm;   // its normal, 0..1 for -1..1; a: 1 a taper's side, 0.5 lit as level ground,
                                    //   0.16 turned to face the eye (a tree far off: one triangle)
layout(location = 3) in vec4 m0;    // the part's space to the draw's: the matrix's rows
layout(location = 4) in vec4 m1;
layout(location = 5) in vec4 m2;
layout(location = 6) in vec4 tint;  // the part's colour in full sun; a: its material
layout(location = 7) in vec3 par;   // a taper's far end over its near one; its share of the sun (under 0: it
                                    //   shines by itself, a lamp); for one of the horizon's, how near it
                                    //   gives way to the thing itself: over 0 that share of the dense
                                    //   trees' distance, under 0 so many metres
layout(location = 0) flat out vec3 v_col;
layout(location = 1) out float v_clear;
layout(location = 2) flat out vec3 v_shade;
layout(location = 3) out vec3 v_atlas;
layout(location = 4) out vec3 v_far;

void main() {
    if (par.z != 0.0) {
        // One of the horizon's: nearer than this the tree or rock itself is drawn, and this is not.
        vec2 d = vec2(m0.w, m2.w) - pc.lit_far.xy;
        float near = par.z > 0.0 ? par.z * pc.lit_far.z : -par.z;
        if (dot(d, d) < near * near) {
            gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
            v_col = vec3(0.0);
            v_shade = vec3(0.0);
            v_clear = 0.0;
            v_atlas = vec3(0.0);
            v_far = vec3(0.0);
            surfaced(0.0, pos, vec3(0.0, 1.0, 0.0), 0.0);
            return;
        }
    }
    vec3 l = pos;
    vec3 n = nrm.xyz * 2.0 - 1.0;
    if (nrm.a > 0.75) {
        // A taper: its far ring is the near one's size times par.x, and its sides lean as much.
        l.xy *= mix(1.0, par.x, pos.z);
        n.z = 1.0 - par.x;
    }
    vec4 lp = vec4(l, 1.0);
    // Its material: the face's own (a model's), or the part's. A part is stretched: the tile is laid
    // in metres.
    vec2 made = surface_of(col.a), whole = surface_of(tint.a);
    float tinted = step(0.5, made.y);
    vec3 sizes = vec3(length(vec3(m0.x, m1.x, m2.x)), length(vec3(m0.y, m1.y, m2.y)), length(vec3(m0.z, m1.z, m2.z)));
    vec3 own = n;
    vec4 r0 = m0, r2 = m2;
    float r1x = m1.x;
    bool facing = nrm.a > 0.1 && nrm.a < 0.2;
    vec2 eye = pc.lit_far.xy - vec2(m0.w, m2.w);
    if (facing) {
        // Its width lies level and square to the line of sight, as long as it was: a flat thing that
        // is seen whole from wherever the eye is.
        vec2 s = normalize(vec2(eye.y, -eye.x) + 1e-6) * length(vec3(m0.x, m1.x, m2.x));
        r0.x = s.x;
        r1x = 0.0;
        r2.x = s.y;
    }
    vec4 p = vec4(dot(r0, lp), dot(vec4(r1x, m1.yzw), lp), dot(r2, lp), 1.0);
    gl_Position = pc.clip * p;
    surfaced(par.y < 0.0 ? 0.0 : made.x > 0.0 ? made.x : whole.x, l * sizes, own, gl_Position.w);
    v_clear = clear_of_fog(p.xyz);
    v_atlas = vec3(dot(pc.atlas_u, p), dot(pc.atlas_v, p), dot(pc.atlas_d, p));
    v_far = vec3(dot(pc.far_u, p), dot(pc.far_v, p), dot(pc.far_d, p));
    // (A tinted face holds 128 for the part's colour as it is: a painted model's lightest faces are
    // brighter than their paint.)
    vec3 c = col.rgb * mix(vec3(1.0), tint.rgb * (255.0 / 128.0), tinted);
    if (par.y < 0.0) {
        v_col = c;
        v_shade = c;
        return;
    }
    if (nrm.a > 0.25 && nrm.a < 0.75) {
        n = pc.lit_up.xyz;
    } else if (facing) {
        // (Lit as the side of a crown that looks at the eye and the sky.)
        n = normalize(vec3(eye.x, 0.7 * length(eye) + 1e-6, eye.y));
    } else {
        // A normal goes by the matrix's cofactors (parts are stretched and sheared).
        vec3 c0 = vec3(m0.x, m1.x, m2.x), c1 = vec3(m0.y, m1.y, m2.y), c2 = vec3(m0.z, m1.z, m2.z);
        n = normalize(cross(c1, c2) * n.x + cross(c2, c0) * n.y + cross(c0, c1) * n.z);
    }
    float ambient = pc.lit_light.x;
    float k = ambient + pc.lit_light.y * max(dot(n, pc.lit_sun.xyz), 0.0) * par.y * pc.lit_sun.a;
    vec3 lit = snowed(c, k, 0.0);
    vec3 shade = snowed(c, ambient, 0.0);
    if (pc.lit_light.w > 0.0) {
        float y = dot(pc.lit_up.xyz, p.xyz) + pc.lit_up.w;
        lit = misted(lit, y);
        shade = misted(shade, y);
    }
    v_col = mix(lit, pc.lit_glow.rgb, pc.lit_glow.a);
    v_shade = shade;
}

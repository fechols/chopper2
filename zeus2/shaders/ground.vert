#version 450
#extension GL_GOOGLE_include_directive : require
#include "push.glsl"
#include "world.glsl"
// The terrain: each vertex as it was baked (its colour, and its class and numbers for the weather),
// kept on the GPU and lit here by the frame's light.
layout(location = 0) in vec3 pos;
layout(location = 1) in vec4 col;
layout(location = 2) in vec4 par;
layout(location = 0) flat out vec3 v_col;
layout(location = 1) out float v_clear;
layout(location = 2) flat out vec3 v_shade;
layout(location = 3) out vec3 v_atlas;
layout(location = 4) out vec3 v_far;
layout(location = 5) out vec2 v_uv;
layout(location = 6) flat out vec2 v_tex;
layout(location = 7) out vec2 v_mix;
layout(location = 8) out vec3 v_near;

void main() {
    vec4 p = vec4(pos, 1.0);
    gl_Position = pc.clip * p;
    v_clear = clear_of_fog(pos);
    ground(col.rgb, par, pos.y, v_col, v_shade, v_tex);
    // What a face needs to blend into its neighbours' ground (texture.glsl): each corner's own layer
    // (15 for none) and its square, and its own face's colour, each smooth across the face.
    float own = v_tex.y > 0.0 ? v_tex.x : 15.0;
    v_mix = vec2(own, own * own);
    v_near = v_col;
    // The texture lies on the map, seen from above: in its smallest tiles.
    v_uv = pos.xz * world.detail.x;
}

#version 450
#extension GL_GOOGLE_include_directive : require
#include "push.glsl"
layout(location = 0) in vec3 pos;
layout(location = 1) in vec4 col;
layout(location = 2) in vec4 shade;
layout(location = 0) flat out vec3 v_col;
layout(location = 1) out float v_clear;
layout(location = 2) flat out vec3 v_shade;
layout(location = 3) out vec3 v_atlas;
layout(location = 4) out vec3 v_far;

void main() {
    vec4 p = vec4(pos, 1.0);
    gl_Position = pc.clip * p;
    v_clear = clear_of_fog(pos);
    v_col = col.rgb;
    v_shade = shade.rgb;
    v_atlas = vec3(dot(pc.atlas_u, p), dot(pc.atlas_v, p), dot(pc.atlas_d, p));
    v_far = vec3(dot(pc.far_u, p), dot(pc.far_v, p), dot(pc.far_d, p));
}

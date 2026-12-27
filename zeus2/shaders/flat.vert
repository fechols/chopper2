#version 450
#extension GL_GOOGLE_include_directive : require
#include "push.glsl"
layout(location = 0) in vec3 pos;
layout(location = 1) in vec4 col;
layout(location = 0) flat out vec3 v_col;
layout(location = 1) out float v_clear;

void main() {
    gl_Position = pc.clip * vec4(pos, 1.0);
    v_clear = clear_of_fog(pos);
    v_col = col.rgb;
}

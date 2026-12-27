#version 450
#extension GL_GOOGLE_include_directive : require
#include "push.glsl"
layout(location = 0) in vec3 pos;

void main() {
    gl_Position = pc.clip * vec4(pos, 1.0);
}

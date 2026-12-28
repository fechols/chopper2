#version 450
#extension GL_GOOGLE_include_directive : require
#include "push.glsl"
#include "world.glsl"
#include "placed.glsl"
// A caster drawn at many places (placed.glsl), bent as it is drawn bent.
layout(location = 0) in vec3 pos;

void main() {
    gl_Position = pc.clip * vec4(placed(pos), 1.0);
}

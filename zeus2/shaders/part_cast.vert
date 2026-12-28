#version 450
#extension GL_GOOGLE_include_directive : require
#include "push.glsl"
// A caster drawn as many parts (part.vert): the same places, depth only.
layout(location = 0) in vec3 pos;
layout(location = 3) in vec4 m0;
layout(location = 4) in vec4 m1;
layout(location = 5) in vec4 m2;
layout(location = 7) in vec3 par;   // a taper's far end over its near one (1 for every other mesh)

void main() {
    vec3 l = pos;
    l.xy *= mix(1.0, par.x, pos.z);
    vec4 lp = vec4(l, 1.0);
    gl_Position = pc.clip * vec4(dot(m0, lp), dot(m1, lp), dot(m2, lp), 1.0);
}

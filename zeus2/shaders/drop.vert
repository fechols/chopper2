#version 450
#extension GL_GOOGLE_include_directive : require
#include "push.glsl"
// A drop on the windscreen: a square round it, in the frame's pixels (x right, y down from the top;
// `pc.clip` takes them to clip space). Each corner carries the drop's centre, its radius and its kind.
layout(location = 0) in vec4 at;   // xy: the corner; zw: the drop's centre
layout(location = 1) in vec2 what; // the radius, pixels; the kind (0 water, 1 a snowflake)
layout(location = 0) out vec2 v_uv;
layout(location = 1) flat out vec3 v_drop;
layout(location = 2) flat out float v_kind;

void main() {
    gl_Position = pc.clip * vec4(at.xy, 0.0, 1.0);
    v_uv = (at.xy - at.zw) / what.x;
    v_drop = vec3(at.zw, what.x);
    v_kind = what.y;
}

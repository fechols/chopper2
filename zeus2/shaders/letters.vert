#version 450
// Atlas entries are linear coverage masks. Keep W through interpolation for the angled cockpit
// display. HUD positions have W = 1. (port/letters.wgsl.)
layout(location = 0) in vec3 p;
layout(location = 1) in vec2 uv;
layout(location = 2) in vec4 ink;
layout(location = 0) out vec2 v_uv;
layout(location = 1) out vec4 v_ink;
void main() {
    gl_Position = vec4(p.x, -p.y, 0.5 * p.z, p.z);
    v_uv = uv;
    v_ink = ink;
}

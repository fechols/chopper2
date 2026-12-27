#version 450
layout(set = 1, binding = 0) uniform texture2D smoke;
layout(set = 1, binding = 1) uniform sampler linear_filter;
layout(location = 0) in vec2 v_uv;
layout(location = 1) in vec4 v_tint;
layout(location = 2) in vec3 v_fog;
layout(location = 0) out vec4 colour;
void main() {
    vec4 t = texture(sampler2D(smoke, linear_filter), v_uv);
    colour = vec4(t.rgb * v_tint.rgb + v_fog * t.a, t.a * v_tint.a);
}

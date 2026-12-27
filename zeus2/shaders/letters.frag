#version 450
layout(set = 1, binding = 0) uniform texture2D mask;
layout(set = 1, binding = 1) uniform sampler linear_filter;
layout(location = 0) in vec2 v_uv;
layout(location = 1) in vec4 v_ink;
layout(location = 0) out vec4 colour;
void main() {
    float alpha = v_ink.a * texture(sampler2D(mask, linear_filter), v_uv).r;
    colour = vec4(v_ink.rgb * alpha, alpha);
}

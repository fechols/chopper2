#version 450
// The scene enlarged for the display with one read. The place read is bent
// towards the nearest texel's middle by a smoothstep, and the sampler blends
// the four texels about it: edges stay crisper than a plain bilinear
// enlargement gives, at the same cost. (The cubic B-spline before took four
// reads and some 5 ms of a Raspberry Pi 5's GPU at 1280x720.)
layout(set = 1, binding = 0) uniform texture2D scene;
layout(set = 1, binding = 1) uniform sampler bilinear;
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 colour;
void main() {
    vec2 size = vec2(textureSize(sampler2D(scene, bilinear), 0));
    vec2 p = uv * size + 0.5;
    vec2 texel = floor(p);
    vec2 f = smoothstep(0.0, 1.0, p - texel);
    colour = textureLod(sampler2D(scene, bilinear), (texel + f - 0.5) / size, 0.0);
}

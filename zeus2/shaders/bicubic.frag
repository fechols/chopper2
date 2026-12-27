#version 450
// Cubic B-spline reconstruction. The two pairs of coefficients on each axis are positive, so four
// bilinear samples cover all 16 texels. (port/bicubic.wgsl.)
layout(set = 1, binding = 0) uniform texture2D scene;
layout(set = 1, binding = 1) uniform sampler bilinear;
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 colour;
void main() {
    vec2 size = vec2(textureSize(sampler2D(scene, bilinear), 0));
    vec2 p = uv * size - 0.5;
    vec2 f = fract(p);
    vec2 q = 1.0 - f;
    vec2 first = q * q * q / 6.0;
    vec2 last = f * f * f / 6.0;
    vec2 left = first + (4.0 + f * f * (3.0 * f - 6.0)) / 6.0;
    vec2 right = 1.0 - left;
    vec2 center = floor(p) + 0.5;
    vec2 a = (center - first / left) / size;
    vec2 b = (center + 1.0 + last / right) / size;
    vec4 top = mix(textureLod(sampler2D(scene, bilinear), a, 0.0), textureLod(sampler2D(scene, bilinear), vec2(b.x, a.y), 0.0), right.x);
    vec4 bottom = mix(textureLod(sampler2D(scene, bilinear), vec2(a.x, b.y), 0.0), textureLod(sampler2D(scene, bilinear), b, 0.0), right.x);
    colour = mix(top, bottom, right.y);
}

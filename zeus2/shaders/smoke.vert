#version 450
// Same uniform prefix as frame.rs::Push. A single 128 x 1280 texture holds the ten premultiplied
// Chopper 3 layers in a vertical strip. (port/smoke.wgsl.)
layout(set = 0, binding = 0, std140) uniform Scene {
    mat4 clip;
    vec4 eye_z;
    vec4 fog;
    vec2 fog_range;
    uint seed;
    float flash;
} scene;
layout(location = 0) in vec3 p;
layout(location = 1) in vec4 tint;
layout(location = 2) in vec4 tile;
layout(location = 0) out vec2 v_uv;
layout(location = 1) out vec4 v_tint;
layout(location = 2) out vec3 v_fog;
void main() {
    vec4 world = vec4(p, 1.0);
    float depth = -dot(scene.eye_z, world);
    float visibility = clamp((scene.fog_range.x - depth) * scene.fog_range.y, 0.0, 1.0);
    // Sample no further than the outer texels' centres to avoid bleeding.
    vec2 local = (tile.xy * 127.0 + vec2(0.5)) / 128.0;
    v_uv = vec2(local.x, (local.y + round(tile.z * 255.0)) / 10.0);
    float clear = scene.fog_range.y > 0.0 ? visibility : 1.0;
    // Fold the lighting and fog into vertex coefficients. The flame layers emit light and keep some
    // opacity against bright terrain.
    float intensity = tint.a * (1.0 + scene.flash);
    v_tint = vec4(tint.rgb * (intensity * clear), tint.a * (1.0 - tile.w * 0.68));
    v_fog = scene.fog.rgb * ((1.0 - clear) * intensity * (1.0 - tile.w));
    gl_Position = scene.clip * world;
}

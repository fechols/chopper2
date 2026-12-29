// The light the world is lit by on the GPU, once a frame. See weather::world in chopper2-render:
// the same numbers Light::ground works with, so the ground's colours are worked out here, per vertex,
// and no vertex's colour is touched by the CPU as the weather changes.
layout(set = 0, binding = 1, std140) uniform World {
    vec4 light;      // ambient, the sun's share, how wet the ground is, the snow's depth
    vec4 tint;       // the light's tint; a: the clear sky's ambient (what the world was baked with)
    vec4 pool;       // a puddle's colour; a: how much of the lying fog's colour its deepest takes
    vec4 mist;       // the lying fog's colour; a: 1 in any weather, 0 for the world as baked
    vec4 snow;       // snow's colour in full sun; a: the lying fog's top, metres over the sea
    vec4 albedo[15]; // each class's colour in full sun; a: its layer of the ground's texture, plus 1 (0: none)
    vec4 shaded[15]; // each class's colour in shadow, as baked
    vec4 traits[15]; // each class's: snow it holds, how late it goes white, puddles it holds, its kind
    vec4 detail;     // the ground's texture: its smallest tiles a metre, how much of it shows (0: none), and how much of the meshes' (surface.glsl)
    vec4 wind;       // the wind, times how much plants flutter in it; a: the time, seconds
    vec4 sway;       // the eye; a: how far from it plants are seen to move, metres
    vec4 wake[9];    // each ring of rotor wash: its centre's x and z, its radius, its power (0: none)
} world;

// How much of a face is under snow (Light::cover).
float cover(float up, float key) {
    if (world.light.w <= 0.0) return 0.0;
    float hold = clamp((up - 0.15) / 0.6, 0.0, 1.0);
    float from = 0.04 + 0.5 * key + 0.3 * (1.0 - hold);
    return clamp((world.light.w - from) / 0.3, 0.0, 1.0) * hold;
}

// A face's colour under light k, so much of it under snow (Light::snowed).
vec3 snowed(vec3 albedo, float k, float under) {
    float ks = k + max(1.0 - k, 0.0) * 0.45;
    return mix(albedo * k, world.snow.rgb * ks, under) * world.tint.rgb;
}

// A colour y metres over the sea, as the lying fog lets it be seen (Light::misted).
vec3 misted(vec3 c, float y) {
    return mix(c, world.mist.rgb, world.pool.a * clamp((world.snow.a - y) / 50.0, 0.0, 1.0));
}

// A terrain face from what it was baked as (Light::ground): its baked colour, and its class, snow
// number and puddle number (each a byte). Its colour now, its colour in shadow, and its texture:
// the layer and how much of it shows (none on water and puddles; ground under snow has the snow's).
const int SNOW_CLASS = 13;
void ground(vec3 c, vec4 par, float y, out vec3 lit, out vec3 shade, out vec2 tex) {
    int k = min(int(par.x * 255.0 + 0.5), 14);
    float layer = world.albedo[k].a;
    tex = vec2(layer - 1.0, layer > 0.0 ? world.detail.y : 0.0);
    if (world.mist.a == 0.0) {
        lit = c;
        shade = world.shaded[k].rgb;
        return;
    }
    float ambient = world.light.x, sun = world.light.y, wet = world.light.z, base = world.tint.a;
    vec4 t = world.traits[k];
    vec3 a = world.albedo[k].rgb;
    if (t.w == 2.0) {
        // Water's colour is its depth's, not lit: it takes the sky's brightness.
        float level = (ambient + (1.0 - base) * 0.6 * sun) / (base + (1.0 - base) * 0.6);
        lit = c * level * world.tint.rgb;
        shade = lit * 0.6;
    } else {
        // What the bake lit it by (its brightest channel is the truest), and the sun's share of that.
        float baked = a.r >= a.g && a.r >= a.b ? c.r / a.r : a.g >= a.b ? c.g / a.g : c.b / a.b;
        float direct = max(baked - base, 0.0);
        float under = cover(t.x, min(par.y + t.y, 1.0));
        float damp = clamp((1.0 - wet) * 5.0, 0.0, 1.0);
        if (par.z < t.z && damp > 0.25 + 1.8 * par.z && under < 0.5) {
            lit = world.pool.rgb * world.tint.rgb;
            shade = lit * 0.85;
            tex.y = 0.0;
        } else {
            if (under >= 0.5) tex.x = world.albedo[SNOW_CLASS].a - 1.0;
            a *= t.w == 3.0 ? 1.0 : t.w == 1.0 ? wet * (1.0 - 0.15 * damp) : wet;
            lit = snowed(a, ambient + direct * sun, under);
            shade = snowed(a, ambient, under);
        }
    }
    lit = misted(lit, y);
    shade = misted(shade, y);
}

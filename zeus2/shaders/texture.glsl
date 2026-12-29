// The ground's texture (ground*.frag): a tile for each class of ground, a layer each, laid over the
// map. Each texel is twice what the face's colour is scaled by, so a tile's average leaves the
// colour as it was baked and lit.
//
// It shows at every distance. The tiles are laid at sizes STEP times apart (8 m, 32 m, 128 m, ...),
// and a pixel reads the two sizes whose texels are nearest its own size on the ground, more of the
// nearer: far ground has the same tufts and furrows as near ground, larger. One read takes the even
// sizes and the other the odd, so each changes size only where none of it shows (the pixels of a
// 2 x 2 block that straddle a change get a wrong mip there, unseen).
//
// Where two kinds of ground meet, a face blends into its neighbour's across itself, along a
// border that follows what the two tiles show (`textured`).
//
// (What a face needs comes with it, flat: the Raspberry Pi's GPU reads a uniform block in a
// fragment as it reads a texture, and as dearly.)
#ifdef GROUND
layout(set = 2, binding = 0) uniform texture2DArray ground_t;
layout(set = 2, binding = 1) uniform sampler ground_s;
layout(location = 5) in vec2 v_uv;
layout(location = 6) flat in vec2 v_tex;
layout(location = 7) in vec2 v_mix;
layout(location = 8) in vec3 v_near;

// A tile's side in texels, as a power of two; how many times larger the next size of tile is, as
// one; the most the sampler stretches a read along the view (zg.c's GROUND_ANISOTROPY); the mip a
// size is read at where it shows most; and the largest size.
const float SIDE = 8.0, STEP = 2.0, STRETCH = 16.0, MIP = -2.0, LAST = 6.0;
// Blending: the layers there are, the one with hard edges (the pads' concrete), how far a tile's
// own light and dark move the border between two kinds of ground, and how soft the border is.
const float LAYERS = 12.0, HARD = 9.0, RAGGED = 1.6, SOFT = 0.12;

// A layer's tile at the pixel, about 1: the two sizes nearest the pixel's, `share` of the even.
vec3 tiles(float layer, float even, float odd, float share) {
    vec3 at = vec3(v_uv, layer);
    vec3 a = texture(sampler2DArray(ground_t, ground_s), vec3(at.xy * exp2(-STEP * even) + 0.37 * even, layer)).rgb;
    vec3 b = texture(sampler2DArray(ground_t, ground_s), vec3(at.xy * exp2(-STEP * odd) + 0.37 * odd, layer)).rgb;
    return 2.0 * mix(b, a, share);
}

vec3 textured(vec3 c) {
    // (A face's layer and share are its own: every pixel of it goes the same way here.)
    if (v_tex.y <= 0.0) return c;
    // A pixel's size on the ground across the view, in the smallest tiles: the sampler covers its
    // length along the view itself, up to STRETCH times that. (A texel is some pixels wide at its
    // largest: what the tile shows is then large enough to outlast the dither and FXAA.)
    vec2 dx = dFdx(v_uv), dy = dFdy(v_uv);
    float p = dot(dx, dx), q = dot(dy, dy);
    float across = max(min(p, q), max(p, q) / (STRETCH * STRETCH));
    float size = clamp((0.5 * log2(max(across, 1e-12)) + SIDE - MIP) / STEP, 0.0, LAST);
    float even = 2.0 * floor(0.5 * size + 0.5), odd = 2.0 * floor(0.5 * size) + 1.0;
    float share = 1.0 - abs(size - even);
    float mine = v_tex.x;
    vec3 a = tiles(mine, even, odd, share);
    vec3 here = c * mix(vec3(1.0), a, v_tex.y);
    // A face on a border blends into its neighbours' ground. Its corners' layers come to it as their
    // mean and their squares' mean: where the corners are of two layers, those give the other layer
    // and how near the pixel is to it. (Where they are of three, no whole layer comes out, and the
    // face is its own.) Water and the pads keep their edges.
    float d = v_mix.x - mine;
    if (abs(d) > 0.02 && mine != HARD) {
        float other = (v_mix.y - mine * mine) / d - mine;
        float layer = floor(other + 0.5);
        if (abs(other - layer) < 0.08 && layer != mine && layer >= 0.0 && layer < LAYERS && layer != HARD) {
            float w = clamp(d / (layer - mine), 0.0, 1.0);
            // The neighbour's colour, from the corners' colours: lit and shadowed as this face is.
            vec3 colour = clamp((v_near - (1.0 - w) * v_col) / max(w, 0.02), 0.0, 1.0);
            vec3 b = tiles(layer, even, odd, share);
            vec3 there = c * colour / max(v_col, vec3(1.0 / 255.0)) * mix(vec3(1.0), b, v_tex.y);
            // The lighter of two tiles stands higher: the border follows what the tiles show.
            const vec3 luma = vec3(0.299, 0.587, 0.114);
            float rise = w - (1.0 - w) + RAGGED * (dot(b, luma) - dot(a, luma));
            here = mix(here, there, smoothstep(-SOFT, SOFT, rise));
        }
    }
    return here;
}
#elif defined(SURFACE)
// A mesh's faces (lit*.frag; surface.glsl): one read of the face's material, laid on it along the
// axis it looks most. Far off the read is the tile's mean, which leaves the colour as it is.
// (Its own sampler: a mesh's faces are small, and are not read along the view as the ground is.)
layout(set = 2, binding = 0) uniform texture2DArray ground_t;
layout(set = 2, binding = 2) uniform sampler surface_s;
layout(location = 5) in vec3 v_obj;
layout(location = 6) flat in vec4 v_surf;

vec3 textured(vec3 c) {
    if (v_surf.y <= 0.0) return c;
    vec2 uv = (v_surf.z < 0.5 ? v_obj.zy : v_surf.z < 1.5 ? v_obj.xz : v_obj.xy) * v_surf.w;
    return c * mix(vec3(1.0), 2.0 * texture(sampler2DArray(ground_t, surface_s), vec3(uv, v_surf.x)).rgb, v_surf.y);
}
#else
#define textured(c) (c)
#endif

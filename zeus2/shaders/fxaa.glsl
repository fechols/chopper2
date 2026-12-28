// The glass pass's first draw with FXAA on (fxaa.frag): the scene's frame (the cockpit too)
// into the one the window shows, its edges blended (FXAA 3.11's "console" algorithm: four corners read
// between texels find the edge's direction, and four reads along it are averaged; no edge is walked),
// before the drops and the HUD are drawn over it. It reads nine texels where there is an edge against
// the "quality" algorithm's twelve to twenty-two, which cost the Raspberry Pi 5 about a millisecond more.
// It reads the dithered frame: edges are found where the luma steps by more
// than EDGE_MIN (21 of the frame's 255 steps; its dither is 4), so the dither alone is left as
// it is. Each pixel keeps its own mark (the cockpit's), never blended.
layout(set = 1, binding = 0) uniform texture2D frame_t;
layout(set = 1, binding = 1) uniform sampler frame_s;
#define frame sampler2D(frame_t, frame_s)
// (filtered linearly: every read but the centre's is between texels)
layout(location = 0) out vec4 color;

const float EDGE = 0.166;      // the least contrast an edge has, of the brightest luma there
const float EDGE_MIN = 0.0833; // and at least this
const float SHARP = 8.0;       // how closely the far reads keep to the edge's direction

float luma(vec3 c) {
    return dot(c, vec3(0.299, 0.587, 0.114));
}

void main() {
    vec2 texel = 1.0 / vec2(textureSize(frame, 0));
    vec2 uv = gl_FragCoord.xy * texel;
    vec4 centre = texelFetch(frame, ivec2(gl_FragCoord.xy), 0);
    // y runs down: n is the row above. Each corner is the mean of four texels.
    float m = luma(centre.rgb);
    float nw = luma(textureLod(frame, uv + vec2(-0.5, -0.5) * texel, 0.0).rgb);
    float ne = luma(textureLod(frame, uv + vec2(0.5, -0.5) * texel, 0.0).rgb) + 1.0 / 384.0; // never no direction
    float sw = luma(textureLod(frame, uv + vec2(-0.5, 0.5) * texel, 0.0).rgb);
    float se = luma(textureLod(frame, uv + vec2(0.5, 0.5) * texel, 0.0).rgb);
    float hi = max(m, max(max(nw, ne), max(sw, se)));
    float lo = min(m, min(min(nw, ne), min(sw, se)));
    if (hi - lo < max(EDGE_MIN, hi * EDGE)) {
        color = centre;
        return;
    }
    // Along the edge: across the way the luma climbs.
    vec2 dir = normalize(vec2((sw + se) - (nw + ne), (nw + sw) - (ne + se)));
    vec2 near = dir * 0.5 * texel;
    vec3 a = textureLod(frame, uv - near, 0.0).rgb + textureLod(frame, uv + near, 0.0).rgb;
    // Further along a nearly level or upright edge, as far as two texels.
    vec2 far = clamp(dir / (min(abs(dir.x), abs(dir.y)) * SHARP), -2.0, 2.0) * texel;
    vec3 b = 0.25 * (a + textureLod(frame, uv - far, 0.0).rgb + textureLod(frame, uv + far, 0.0).rgb);
    // The far reads left the edge when they are brighter or darker than anything by this pixel.
    float lb = luma(b);
    color = vec4(lb < lo || lb > hi ? 0.5 * a : b, centre.a);
}

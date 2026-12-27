// The glass pass's first draw with FXAA on (fxaa.frag): the scene's frame (the cockpit too)
// into the one the window shows, its edges blended (FXAA 3.11's "quality" algorithm at a low preset: each
// edge walked along, up to five steps each way), before the drops and the HUD are drawn over it. It costs
// the Raspberry Pi 5 about a millisecond more than the "console" algorithm (no walk), which the monitor's
// cheaper passes paid for (todo_render.md). It reads the dithered frame: edges are found where the luma steps by more
// than EDGE_MIN (21 of the frame's 255 steps; its dither is 4), so the dither alone is left as
// it is. Each pixel keeps its own mark (the cockpit's), never blended.
layout(set = 1, binding = 0) uniform texture2D frame_t;
layout(set = 1, binding = 1) uniform sampler frame_s;
#define frame sampler2D(frame_t, frame_s)
// (filtered linearly: the edge walk reads between texels)
layout(location = 0) out vec4 color;

const float EDGE = 0.166;     // the least contrast an edge has, of the brightest luma there
const float EDGE_MIN = 0.0833; // and at least this
const float SUBPIX = 0.5;     // how much of a lone pixel's contrast is blended away
const int STEPS = 5;
const float STEP[STEPS] = float[](1.0, 1.5, 2.0, 4.0, 8.0);

float luma(vec3 c) {
    return dot(c, vec3(0.299, 0.587, 0.114));
}

ivec2 size;
ivec2 here;

float at(int x, int y) {
    return luma(texelFetch(frame, clamp(here + ivec2(x, y), ivec2(0), size - 1), 0).rgb);
}

float between(vec2 uv) {
    return luma(textureLod(frame, uv, 0.0).rgb);
}

void main() {
    size = textureSize(frame, 0);
    here = ivec2(gl_FragCoord.xy);
    vec4 centre = texelFetch(frame, here, 0);
    // y runs down: n is the row above.
    float m = luma(centre.rgb);
    float n = at(0, -1), s = at(0, 1), w = at(-1, 0), e = at(1, 0);
    float hi = max(m, max(max(n, s), max(w, e)));
    float lo = min(m, min(min(n, s), min(w, e)));
    float range = hi - lo;
    if (range < max(EDGE_MIN, hi * EDGE)) {
        color = centre;
        return;
    }
    float nw = at(-1, -1), ne = at(1, -1), sw = at(-1, 1), se = at(1, 1);
    // A horizontal edge changes down the columns, a vertical one along the rows.
    float across_rows = abs(nw - 2.0 * w + sw) + 2.0 * abs(n - 2.0 * m + s) + abs(ne - 2.0 * e + se);
    float across_cols = abs(nw - 2.0 * n + ne) + 2.0 * abs(w - 2.0 * m + e) + abs(sw - 2.0 * s + se);
    bool horizontal = across_rows >= across_cols;
    vec2 texel = 1.0 / vec2(size);
    vec2 uv = gl_FragCoord.xy * texel;
    // Which side of this pixel the edge is on, and the luma halfway across it.
    float l1 = horizontal ? n : w;
    float l2 = horizontal ? s : e;
    float g1 = abs(l1 - m), g2 = abs(l2 - m);
    float step_len = horizontal ? texel.y : texel.x;
    float local;
    if (g1 >= g2) {
        step_len = -step_len;
        local = 0.5 * (l1 + m);
    } else {
        local = 0.5 * (l2 + m);
    }
    float gradient = 0.25 * max(g1, g2);
    vec2 edge_uv = uv + (horizontal ? vec2(0.0, 0.5 * step_len) : vec2(0.5 * step_len, 0.0));
    // Walk along the edge both ways until its luma leaves it.
    vec2 along = horizontal ? vec2(texel.x, 0.0) : vec2(0.0, texel.y);
    vec2 uv1 = edge_uv - along * STEP[0], uv2 = edge_uv + along * STEP[0];
    float e1 = between(uv1) - local, e2 = between(uv2) - local;
    bool done1 = abs(e1) >= gradient, done2 = abs(e2) >= gradient;
    for (int i = 1; i < STEPS && !(done1 && done2); i++) {
        if (!done1) {
            uv1 -= along * STEP[i];
            e1 = between(uv1) - local;
            done1 = abs(e1) >= gradient;
        }
        if (!done2) {
            uv2 += along * STEP[i];
            e2 = between(uv2) - local;
            done2 = abs(e2) >= gradient;
        }
    }
    float d1 = horizontal ? uv.x - uv1.x : uv.y - uv1.y;
    float d2 = horizontal ? uv2.x - uv.x : uv2.y - uv.y;
    bool first = d1 < d2;
    float offset = 0.5 - min(d1, d2) / (d1 + d2);
    // Only towards the nearer end's side when that end's luma steps the other way from this pixel's.
    bool smaller = m < local;
    if (((first ? e1 : e2) < 0.0) == smaller) {
        offset = 0.0;
    }
    // A lone pixel against its neighbours: blended by how much it stands out.
    float average = (2.0 * (n + s + w + e) + nw + ne + sw + se) / 12.0;
    float sub = clamp(abs(average - m) / range, 0.0, 1.0);
    sub = (-2.0 * sub + 3.0) * sub * sub;
    offset = max(offset, sub * sub * SUBPIX);
    vec2 final_uv = uv + (horizontal ? vec2(0.0, offset * step_len) : vec2(offset * step_len, 0.0));
    color = vec4(textureLod(frame, final_uv, 0.0).rgb, centre.a);
}

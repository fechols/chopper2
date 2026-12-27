// A drop on the windscreen (drop.frag): a small lens over the frame. Each of its pixels is
// one of the frame's own, taken from the far side of the drop's centre (a drop shows what is behind it
// upside down, and more of it), darker towards its top and lighter towards its bottom (the ground and
// the sky, turned over), a step darker round the rim and with a glint: nothing is filtered and
// nothing dithered again, the frame's dithered pixels are only moved. A snowflake (kind 1) is a white
// speck instead.
//
// Only on the glass: where the frame's mark (its top bit) says the pixel is the cockpit's or the HUD's,
// there is no drop; and a drop does not show the cockpit in itself.
#include "push.glsl"
#include "frame8.glsl"
layout(set = 1, binding = 0) uniform texture2D frame_t;
layout(set = 1, binding = 1) uniform sampler frame_s;
#define frame sampler2D(frame_t, frame_s)
layout(location = 0) in vec2 v_uv;         // across the drop, -1..1
layout(location = 1) flat in vec3 v_drop;  // its centre (the frame's pixels) and its radius
layout(location = 2) flat in float v_kind; // 0 water, 1 a snowflake
layout(location = 0) out vec4 color;

void main() {
    float d2 = dot(v_uv, v_uv);
    if (d2 > 1.0) {
        discard;
    }
    vec4 own = texelFetch(frame, ivec2(gl_FragCoord.xy), 0);
    if (own.a > 0.5) {
        discard;
    }
    if (v_kind > 0.5) {
        color = pixel(d2 > 0.45 ? ivec3(206, 214, 231) : ivec3(247, 247, 255), 0.0);
        return;
    }
    // The lens: further from the centre, further across it.
    vec2 from = v_drop.xy - v_uv * v_drop.z * (1.2 + 1.8 * d2);
    // The windscreen uses logical pixels even on a higher resolution scene.
    ivec2 size = textureSize(frame, 0);
    from *= vec2(size) / pc.window.xy;
    ivec2 at = clamp(ivec2(floor(from)), ivec2(0), size - 1);
    vec4 c = texelFetch(frame, at, 0);
    if (c.a > 0.5) {
        c = own;
    }
    // (In the eighths of the frame's range that its steps once were: 8 of its 255.)
    ivec3 c8 = eight(c.rgb);
    if (v_drop.z > 2.0) {
        // The ground above and the sky below; the rim; and the sky's glint up and to the left.
        c8 += 8 * int(floor(v_uv.y * 3.0 + 0.5));
        if (d2 > 0.62) {
            c8 -= 24;
        }
        vec2 g = v_uv - vec2(-0.38, -0.42);
        if (dot(g, g) < 0.07) {
            c8 += 82;
        }
    } else if (d2 > 0.5) {
        c8 -= 16;
    }
    color = pixel(c8, 0.0);
}

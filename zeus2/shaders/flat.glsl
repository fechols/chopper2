// The scene's fragments (flat.frag): the face's colour faded into the fog, then through
// the frame's dither into the frame.
#include "push.glsl"
#include "dither.glsl"
layout(location = 0) flat in vec3 v_col;
layout(location = 1) in float v_clear;
layout(location = 0) out vec4 color;
#include "texture.glsl"

void main() {
    color = dither_out(mix(pc.fog.rgb, textured(v_col), v_clear) * (1.0 + pc.flash), gl_FragCoord, pc.seed, pc.fog.a);
}

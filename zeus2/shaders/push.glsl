// Shared uniform block for every draw. See Push in src/frame.rs.
layout(set = 0, binding = 0, std140) uniform Push {
    mat4 clip;       // the draw's space to Vulkan's clip space
    vec4 eye_z;      // the modelview's third row: the eye's z of a position
    vec4 fog;        // the fog's colour; a: the mark written to the frame's top bit
    vec2 fog_range;  // the fog's end and 1 / (end - start); 0, 0 for none
    uint seed;       // the frame's dither seed
    float flash;     // lightning: every pixel's colour is scaled by 1 + this
    vec4 atlas_u;    // receivers: a position's texel column in the shadow atlas,
    vec4 atlas_v;    //   its texel row (from the top),
    vec4 atlas_d;    //   and its depth there (0..1, the bias taken off)
    vec4 window;     // receivers: the rect's first column and row, last column and row
    vec4 far_u;      // receivers: the same for a second rect, looked in where the place is outside
    vec4 far_v;      //   the first (the world's far cascade)
    vec4 far_d;
    vec4 far_window; //   its window; zeros for none
#ifdef LIT
    // What the GPU lights a draw's faces by (lit.vert; list::Lit), in the draw's own space.
    vec4 lit_sun;    // the way to the sun; a: how much of the sun the ground lets the draw have
    vec4 lit_up;     // the world's up; a: the draw's origin's height over the sea
    vec4 lit_light;  // ambient, the sun's share, 1 if snow lies on it, 1 if lying fog covers it
    vec4 lit_glow;   // a lamp's own colour; a: how much it shines
    vec4 lit_far;    // the eye's x and z, and how far from it the trees are dense: a part of the horizon's
                     //   (part.vert) is not drawn nearer than its own share of that
#endif
} pc;

// How clear of fog a position is, 0 (all fog) to 1: linear in its depth in the eye's space, as OpenGL ES
// 1.1's linear fog on the FPGA's GPU.
float clear_of_fog(vec3 pos) {
    float d = -(dot(pc.eye_z.xyz, pos) + pc.eye_z.w);
    return pc.fog_range.y > 0.0 ? clamp((pc.fog_range.x - d) * pc.fog_range.y, 0.0, 1.0) : 1.0;
}

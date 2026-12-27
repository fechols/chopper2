// The frame's dither, for every shader that writes the game's frame: a colour goes to six bits a
// channel (held in the frame's eight) through a noise that changes each frame shown: a slow gradient
// (the fog, the sky) has no bands, and the picture a fine grain. The noise is the FPGA GPU's (IcarusCE: plum_model.h's plum_dither), which once
// took the frame to five bits; the same sums as crates/chopper2-render/src/dither.rs, which this is
// tested against at every pixel (crates/chopper2-gpu/tests/dither.rs).

// The noise at a pixel, 0..15: a hash of its 11-bit x and y and the frame's seed in 22 bits.
uint dither_noise(uvec2 p, uint seed) {
    const uint M = 0x3FFFFFu;
    uint v = ((p.y & 0x7FFu) << 11) | (p.x & 0x7FFu);
    v = (v + (v << 10) + 0x2C1B3Cu + seed) & M;
    v ^= v >> 7;
    v = (v + (v << 3)) & M;
    v ^= v >> 11;
    v = (v + (v << 15)) & M;
    v ^= v >> 5;
    v = (v + (v << 9)) & M;
    return v >> 18;
}

// A colour's level in sixteenths of the dither's steps (0..1008: six bits a channel, the grain that
// is meant to show) to the frame's eight bits, dithered: one noise for the three channels. A level
// that is a whole step stays as it is.
uvec3 dither_666(uvec3 fine, uvec2 pixel, uint seed) {
    uvec3 c6 = min((fine + dither_noise(pixel, seed)) >> 4, uvec3(63u));
    return c6 << 2 | c6 >> 4;
}

// The frame's pixel for a colour (0..1) at gl_FragCoord, with the mark (the frame's alpha: 1 for the
// cockpit).
vec4 dither_out(vec3 rgb, vec4 frag_coord, uint seed, float mark) {
    uvec3 fine = uvec3(clamp(rgb, 0.0, 1.0) * 1008.0 + 0.5);
    return vec4(vec3(dither_666(fine, uvec2(frag_coord.xy), seed)) / 255.0, mark);
}

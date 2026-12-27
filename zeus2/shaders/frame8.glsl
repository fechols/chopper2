// A frame's pixel as eight bits a channel, and back (drop.glsl).
ivec3 eight(vec3 c) {
    return ivec3(c * 255.0 + 0.5);
}

vec4 pixel(ivec3 c8, float mark) {
    return vec4(vec3(clamp(c8, ivec3(0), ivec3(255))) / 255.0, mark);
}

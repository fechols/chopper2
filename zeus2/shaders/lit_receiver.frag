#version 450
#extension GL_GOOGLE_include_directive : require
// A mesh lit on the GPU where the sun's shadow may fall, with its materials' texture.
#define SURFACE
#include "receiver.glsl"

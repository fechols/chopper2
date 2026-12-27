#version 450
#extension GL_GOOGLE_include_directive : require
// The helicopter's own sharp shadow, over ground already drawn: only inside its rect.
#define OWN
#include "receiver.glsl"

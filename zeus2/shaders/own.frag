#version 450
#extension GL_GOOGLE_include_directive : require
// The helicopter's own sharp shadow, over textured ground already drawn: only inside its rect.
#define GROUND
#define OWN
#include "receiver.glsl"

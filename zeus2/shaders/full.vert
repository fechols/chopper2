#version 450
// A triangle over the whole target, for the passes that are a fragment shader over every pixel.
void main() {
    gl_Position = vec4(float((gl_VertexIndex & 1) * 4 - 1), float((gl_VertexIndex >> 1) * 4 - 1), 0.0, 1.0);
}

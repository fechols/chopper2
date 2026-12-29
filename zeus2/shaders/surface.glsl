// What a mesh's face is made of, for its texture (texture.glsl's SURFACE; lit.vert, placed.vert and
// part.vert): a tile of the material laid on the face from where it is in its mesh, along whichever
// of the mesh's axes the face looks most. Needs world.glsl.
//
// A face's material comes in the high four bits of its colour's fourth byte (surface.rs in
// chopper2-render; 0: none). A vertex is shared by faces of other materials, so the place alone is
// smooth across a face and everything else is flat, the provoking vertex's.
layout(location = 5) out vec3 v_obj;
layout(location = 6) flat out vec4 v_surf;  // its layer, how much of it shows, the axis, tiles a metre

// A tile's side in metres, by material (0: none), and the layer before the first material's (the
// ground's tiles come first in the array).
const float SURFACE_SIDE[16] = float[16](1.0, 1.5, 1.0, 0.5, 0.25, 0.4, 0.5, 1.5, 2.5, 2.0, 3.0, 1.0, 2.0, 2.0, 0.5, 3.0);
const float SURFACE_BEFORE = 11.0;

// A colour's fourth byte as its material and what is left of it (0..1, sixteen steps).
vec2 surface_of(float a) {
    float b = floor(a * 255.0 + 0.5), s = floor(b / 16.0);
    return vec2(s, (b - 16.0 * s) / 15.0);
}

// A tile shows whole while it is nearer than this many of its sides, and not at all from twice as
// far: its texels are then smaller than the picture's, and a face that shows none of it is not
// read for (most of what is drawn is far off, and the Raspberry Pi's GPU pays for every read).
const float SURFACE_REACH = 90.0;

// Material s on a face at `at` in its mesh (metres) whose normal there is n, `depth` from the eye.
void surfaced(float s, vec3 at, vec3 n, float depth) {
    vec3 a = abs(n);
    int k = clamp(int(s + 0.5), 0, 15);
    float side = SURFACE_SIDE[k];
    v_obj = at;
    v_surf = vec4(SURFACE_BEFORE + s, k > 0 ? world.detail.z * clamp(2.0 - depth / (SURFACE_REACH * side), 0.0, 1.0) : 0.0, a.x >= a.y && a.x >= a.z ? 0.0 : a.y >= a.z ? 1.0 : 2.0, 1.0 / side);
}

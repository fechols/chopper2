// A mesh kept once and drawn at many places (list::Place; scenery): a place a vertex instance. Needs
// world.glsl. See objects.rs in chopper2-render, whose trees bent on the CPU as these do here
// (Environment::bend), so no vertex is touched as the wind blows.
layout(location = 3) in vec3 at;    // the place: the mesh's origin in the draw's space
layout(location = 4) in vec4 turn;  // the mesh's x axis there (its x and z), and its z axis
layout(location = 5) in vec4 par;   // its share of the sun, its number for the snow, 1 if it bends in
                                    //   the wind, 1 if it is gone (burnt)

// A direction of the mesh's, at its place.
vec3 turned(vec3 v) {
    return vec3(v.x * turn.x + v.z * turn.z, v.y, v.x * turn.y + v.z * turn.w);
}

// How the strongest ring of rotor wash pushes a plant at p (x and z).
vec2 washed(vec2 p) {
    vec2 best = vec2(0.0);
    float most = 0.0;
    for (int i = 0; i < 9; i++) {
        vec4 ring = world.wake[i];
        vec2 d = p - ring.xy;
        float r2 = dot(d, d);
        if (ring.w <= 0.0 || r2 >= ring.z * ring.z) continue;
        float r = sqrt(r2);
        d *= ring.w * (1.0 - r / ring.z) / max(r, 2.0);
        if (dot(d, d) > most) {
            best = d;
            most = dot(d, d);
        }
    }
    return best;
}

// A vertex of the mesh at its place, bent by the wind and the wash if it is a plant near the eye.
vec3 placed(vec3 pos) {
    if (par.w > 0.5) return at;
    vec3 p = at + turned(pos);
    float stiff = par.z > 0.5 ? 0.56 * clamp((world.sway.w - distance(at, world.sway.xyz)) / 90.0, 0.0, 1.0) : 0.0;
    if (stiff > 0.0) {
        float time = world.wind.w;
        float gust = sin(at.x * 0.038 + at.z * 0.024 - time * 1.75);
        float flutter = sin(time * 4.8 + at.x * 0.32 - at.z * 0.65);
        vec3 bend = world.wind.xyz * (0.010 + gust * 0.006 + flutter * 0.003);
        bend.xz += washed(at.xz) * 0.72;
        float height = max(pos.y, 0.0);
        p += bend * (stiff * height * height * 0.085);
    }
    return p;
}

// Test-only Stage 1.6 entry point. The harness prepends the Stage 1.2 gamut
// functions, TONE_MODE / GAMUT_MODE / STOCK_WEIGHT and the Stage 1.4 curves.
float stock_curve(float y) {
    float s = shoulder(y,.62);
    return s+.38*s*(1.0-s)*(2.0*s-1.0);
}

void main() {
    uint i = gl_GlobalInvocationID.x;
    if (i >= count) return;
    vec3 rgb = scene[i].xyz*scene[i].w;
    float y = dot(rgb,weights);
    vec3 color = y+1.12*(rgb-y);
#if GAMUT_MODE == 0
    vec3 inside = peak_compress(color,false);
#else
    vec3 inside = color;
#endif
    y = dot(inside,weights);
    if (y <= 0.0) {
        mapped[i] = vec4(0,0,0,1);
        return;
    }
    float t = tone_curve(y,0.0);
#if STOCK_WEIGHT
    float tw = stock_curve(y);
#else
    float tw = t;
#endif
    vec3 a = inside*(t/y);
    float u = clamp((tw-.82)/.18,0.0,1.0);
    vec3 b = a+u*u*(3.0-2.0*u)*(t-a);
#if GAMUT_MODE == 0
    mapped[i] = vec4(b/max(1.0,largest(b)),1.0);
#elif GAMUT_MODE == 1
    mapped[i] = vec4(luma_ray(b,true),1.0);
#else
    mapped[i] = vec4(perceptual_clip(b),1.0);
#endif
}

// Test-only suffix. The harness prepends the stock gamut math and TONE_MODE.
float shoulder(float y, float k) {
    float span = 1.0-k;
    return y <= k ? y : k+span*(1.0-exp(-(y-k)/span));
}

float recovery_warp(float y, float k) {
    const float k0 = .62;
    if (k == k0 || y <= k) return y;
    float p = log(1.0-k) - (y-k)/(1.0-k);
    float p0 = log(1.0-k0);
    return p >= p0 ? 1.0-exp(p) : k0+(1.0-k0)*(p0-p);
}

float tone_curve(float y, float recovery) {
    float k = .62*(1.0-.5*clamp(recovery,0.0,1.0));
#if TONE_MODE == 2
    float d = y-k, span = 1.0-k;
    return y <= k ? y : k+span*d/(span+d);
#elif TONE_MODE == 3
    float x = 3.9453724810630257*recovery_warp(y,k);
    return x*(.15*x+.017857142857)/(x*(.15*x+.50)+.06);
#elif TONE_MODE == 4
    float a = pow(recovery_warp(y,k),1.2);
    return a/(a+(.82/.18)*pow(.18,1.2));
#else
    float s = shoulder(y,k);
#if TONE_MODE == 1
    return s;
#else
    return s+.38*s*(1.0-s)*(2.0*s-1.0);
#endif
#endif
}

void main() {
    uint i = gl_GlobalInvocationID.x;
    if (i >= count) return;
    vec3 rgb = scene[i].xyz;
    float y = dot(rgb,weights);
    vec3 inside = peak_compress(y+1.12*(rgb-y),false);
    y = dot(inside,weights);
    if (y <= 0.0) {
        mapped[i]=vec4(0,0,0,1);
        return;
    }
    float t = tone_curve(y,scene[i].w);
    vec3 a=inside*(t/y);
    const float start=TONE_MODE==5 ? .90 : .82;
    float u=clamp((t-start)/(1.0-start),0.0,1.0);
    vec3 b=a+u*u*(3.0-2.0*u)*(t-a);
    mapped[i]=vec4(b/max(1.0,largest(b)),1.0);
}

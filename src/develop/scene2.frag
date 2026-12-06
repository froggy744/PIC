uniform sampler2D camera;
uniform mat3 transform;
uniform float recovery;
uniform int orientation;
out vec4 color;

ivec2 cameraPosition(ivec2 p, ivec2 last) {
    if (orientation == 2) return ivec2(last.x-p.x,p.y);
    if (orientation == 3) return last-p;
    if (orientation == 4) return ivec2(p.x,last.y-p.y);
    if (orientation == 5) return p.yx;
    if (orientation == 6) return ivec2(p.y,last.y-p.x);
    if (orientation == 7) return last-p.yx;
    if (orientation == 8) return ivec2(last.x-p.y,p.x);
    return p;
}

vec3 develop(vec3 scene) {
    const vec3 weights = vec3(0.2126,0.7152,0.0722);
    if (any(isnan(scene)) || any(isinf(scene))) return vec3(0);
    float y = dot(scene,weights);
    vec3 vivid = y + chroma*(scene-y);
    float a = max(max(vivid.r,vivid.g),vivid.b);
    if (a <= 0.0) return vec3(0);
    vec3 distance = (a-vivid)/a;
    float span = limit-threshold;
    float scale = span/pow(pow((1.0-threshold)/span,-power)-1.0,1.0/power);
    vec3 x = max(distance-threshold,0.0)/scale;
    vec3 compressed = min(distance,threshold + scale*x/pow(1.0+pow(x,vec3(power)),vec3(1.0/power)));
    vec3 inside = max(a-a*compressed,0.0);
    y = dot(inside,weights);
    if (y <= 0.0) return vec3(0);
    float k = knee*(1.0-shift*recovery);
    float s = y <= k ? y : k+(1.0-k)*(1.0-exp(-(y-k)/(1.0-k)));
    float t = s+contrast*s*(1.0-s)*(2.0*s-1.0);
    vec3 rgb = mix(inside*(t/y),vec3(t),smoothstep(roll,1.0,t));
    rgb = clamp(rgb/max(1.0,max(rgb.r,max(rgb.g,rgb.b))),0.0,1.0);
    return mix(1.055*pow(rgb,vec3(1.0/2.4))-0.055,12.92*rgb,lessThanEqual(rgb,vec3(0.0031308)));
}

void main() {
    ivec2 p = cameraPosition(ivec2(gl_FragCoord.xy),textureSize(camera,0)-1);
    color = vec4(develop(transform*texelFetch(camera,p,0).rgb),1.0);
}

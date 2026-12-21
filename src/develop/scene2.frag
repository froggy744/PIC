// Scene2 RAW pass. The look itself (`look`, `luminance`, ...) is prepended
// from src/develop/look.rs, the CPU's own source.
uniform sampler2D camera;
uniform mat3 transform;
uniform float recovery;
uniform int orientation;
// Area tone (src/develop/area_tone.rs), when `area` is on.
uniform bool area;
uniform sampler2D area_map;
uniform vec2 area_scale;
uniform float area_user_ev;
uniform vec3 area_gains;
uniform vec3 area_finish;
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

// AreaMap::at, for the camera pixel p.
vec2 areaAt(ivec2 p) {
    ivec2 last = textureSize(area_map,0)-1;
    vec2 at = clamp((vec2(p)+0.5)*area_scale-0.5,vec2(0.0),vec2(last));
    ivec2 a = ivec2(at);
    ivec2 b = min(a+1,last);
    vec2 f = at-vec2(a);
    vec2 top = mix(texelFetch(area_map,a,0).rg,texelFetch(area_map,ivec2(b.x,a.y),0).rg,f.x);
    vec2 low = mix(texelFetch(area_map,ivec2(a.x,b.y),0).rg,texelFetch(area_map,b,0).rg,f.x);
    return mix(top,low,f.y);
}

void main() {
    ivec2 p = cameraPosition(ivec2(gl_FragCoord.xy),textureSize(camera,0)-1);
    vec3 scene = transform*texelFetch(camera,p,0).rgb;
    color = vec4(area
        ? shade_area(scene,vec3(areaAt(p),area_user_ev),area_gains,area_finish,recovery)
        : look(scene,recovery),1.0);
}

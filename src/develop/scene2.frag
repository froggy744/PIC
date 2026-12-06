// Scene2 RAW pass. The look itself (`look`, `luminance`, ...) is prepended
// from src/develop/look.rs, the CPU's own source.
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

void main() {
    ivec2 p = cameraPosition(ivec2(gl_FragCoord.xy),textureSize(camera,0)-1);
    color = vec4(look(transform*texelFetch(camera,p,0).rgb,recovery),1.0);
}

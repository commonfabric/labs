#version 300 es
precision highp float;
uniform vec2 resolution, center, extent;
uniform float rotation;
out vec2 uv;
out vec2 local;
void main(){
    uv=vec2(gl_VertexID & 1, (gl_VertexID>>1)&1);
    local=(uv-.5)*extent;
    float s=sin(rotation),c=cos(rotation);
    vec2 pos=center+mat2(c,s,-s,c)*local;
    gl_Position=vec4((2.*pos/resolution-1.)*vec2(1,-1),0,1);
}

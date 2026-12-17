#version 300 es
precision highp float;
in vec2 local,uv;
uniform vec2 extent;
uniform float time,seed,selected;
out vec4 outColor;
void main(){
    float d=abs(local.y);
    float peak=1.-smoothstep(.0,1.0,d);
    float t=uv.x;
    float pulse=exp(-abs(t-fract(.12*time+seed*.375))*31.);
    float ends=smoothstep(11.,48.,extent.x*min(t,1.-t));
    vec3 tint=mix(vec3(.30,.53,.76),vec3(.72,.70,.77),selected);
    float line=(.44+.23*selected)*peak + pulse*(.83*peak+.15*exp(-d));
    outColor=vec4(tint*line*ends,1.);
}

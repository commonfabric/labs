#version 300 es
precision highp float;
in vec2 uv;
uniform sampler2D glyphs;
uniform float hover, selected;
out vec4 outColor;
void main(){
    vec4 ink=texture(glyphs,uv);
    ink.rgb+=vec3(.05,.1,.16)*hover;
    outColor=ink;
}

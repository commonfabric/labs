#version 300 es
precision highp float;
uniform float time;
uniform vec2 resolution, shift;
in vec2 uv;
out vec4 outColor;

vec3 hash(vec2 p) {
    vec3 h=fract(p.xyx*vec3(.1031,.1030,.0973));
    h+=dot(h,h.yxz+33.33);
    return fract((h.xxy+h.yzz)*h.zyx);
}
float noise(vec2 p){
    vec2 i=floor(p), t=fract(p);
    t=t*t*(3.-2.*t);
    return mix(mix(hash(i).x,hash(i+vec2(1,0)).x,t.x),
               mix(hash(i+vec2(0,1)).x,hash(i+1.).x,t.x),t.y);
}
float clouds(vec2 p){
    float n=0.,w=.54;
    for(int i=0;i<5;i++){
        n+=w*noise(p);
        p=mat2(1.6,-1.24,1.24,1.6)*p+42.71;
        w*=.5;
    }
    return n;
}
vec3 speck(vec2 pixel,float spacing,float gain){
    vec2 pt=pixel/spacing;
    vec3 h=hash(floor(pt));
    float d=length(fract(pt)-.1-.8*h.xy)*spacing;
    float mag=pow(h.z,5.);
    float brightness=(.12+.9*mag)*(.83+.17*sin(h.y*82.+time*(.28+1.2*h.x)));
    float core=1.-smoothstep(0.,.65+mag*1.15,d);
    float glow=exp(-d*1.1)*mag;
    return gain*mix(vec3(.48,.73,1.),vec3(1.,.87,.74),h.x)*brightness*(core+glow*.37);
}
void main(){
    vec2 p=(uv-.5)*vec2(resolution.x/resolution.y,1.);
    vec2 q=p-shift/resolution.y*.09;
    float n=clouds(q*3.+vec2(8.,.009*time));
    float dust=clouds(q*6.+vec2(n*.78,n*.63)+vec2(10.+.004*time,0));
    float lane=q.y+q.x*.47+(n-.5)*.51+.09*sin(q.x*6.+n);
    float band=exp(-5.2*abs(lane));
    float wisp=pow(max(0.,dust+.19*n),2.7)*band;
    vec3 col=vec3(.016,.027,.064)+vec3(.027,.05,.10)*n;
    col+=mix(vec3(.067,.28,.46),vec3(.29,.17,.46),smoothstep(-.5,.61,q.x))*wisp*1.65;
    col+=vec3(.018,.012,.049)*band;
    vec2 pixel=uv*resolution;
    col+=speck(pixel-shift*.035,9.6,.46)+speck(pixel-shift*.08,26.,.72);
    col+=speck(pixel-shift*.057,4.5,.27)*band*dust;
    col*=1.-.42*smoothstep(.23,.75,length(uv-.5));
    col+=(hash(floor(pixel*2.)).x-.5)*.014;
    outColor=vec4(col,1);
}

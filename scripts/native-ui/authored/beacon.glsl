#version 300 es
precision highp float;
in vec2 local;
uniform vec2 extent;
uniform float weight, seed, selected, hover, time, change;
out vec4 outColor;
const float TAU=6.2831853;
float ring(float d,float r,float w){return 1.-smoothstep(0.,w,abs(d-r));}
void main(){
    vec2 p=local*(236./extent.x);
    float a=atan(p.y,p.x);
    float d=length(p);
    vec3 cool=mix(vec3(.28,.69,1.),vec3(.69,.51,1.),.5+.5*sin(seed*4.));
    vec3 tint=mix(cool,vec3(1.,.58,.235),selected);
    float k=1.+.036*sin(time*1.7+seed*3.);
    float r=(4.7+min(4.,weight*.82)+selected*3.3+hover*1.8)*k;
    float orbit=23.+min(24.,weight)*.85+selected*9.;
    float gain=1.+.43*hover+.3*selected;
    float halo=exp(-d*.038)*.22+exp(-d*.092)*.98;
    vec3 col=tint*gain*halo*(1.-smoothstep(82.,115.,d));
    col+=tint*exp(-abs(d-r)*.35)*.66;
    col+=mix(tint,vec3(1.),.88)*(1.-smoothstep(r*.22,r*1.1,d))*1.68;
    vec2 diag=abs(p);
    float rays=exp(-diag.x*.93-diag.y*.052)+exp(-diag.y*1.1-diag.x*.031);
    col+=tint*(.62+.17*selected)*rays*(1.-smoothstep(32.,97.,d));
    col+=tint*ring(d,orbit,.89)*(.36+selected*.29);
    col+=tint*selected*(ring(d,orbit+8.,1.2)*(.15+.55*smoothstep(.84,.96,cos(4.*a-time*.23)))+
      ring(d,orbit+13.,1.)*.26*step(.82,sin(a*52.)));
    for(int i=0;i<24;i++){
        if(float(i)>=weight) break;
        float angle=seed*4.1+time*(.22+.025*mod(seed,7.))+float(i)*TAU/min(24.,weight);
        float m=length(p-orbit*vec2(cos(angle),sin(angle)));
        col+=mix(tint,vec3(1.),.56)*(1.-smoothstep(2.3,3.6,m));
        col+=tint*exp(-m*.35)*.96;
    }
    col+=ring(d,10.+change*54.,2.)*tint*max(0.,1.-change*.61);
    outColor=vec4(col,1.);
}

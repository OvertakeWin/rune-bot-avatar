// MIT bot-avatar head/eye shader, translated to WGSL for Studio's native GPU.
struct Params { v: array<vec4<f32>, 33> }
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var image: texture_2d<f32>;
@group(0) @binding(2) var eyes: texture_2d<f32>;
@group(0) @binding(3) var sample_linear: sampler;
@group(0) @binding(4) var shell_map: texture_2d<f32>;
struct In {
 @location(0) pos:vec3<f32>, @location(1) uv:vec2<f32>,
 @location(2) normal:vec3<f32>, @location(3) hang:f32, @location(4) root:vec3<f32>
}
struct Out { @builtin(position) pos:vec4<f32>, @location(0) uv:vec2<f32>,
 @location(1) shade:f32, @location(2) shade_inside:f32, @location(3) view:vec3<f32> }
fn rot(v:vec3<f32>)->vec3<f32> {return vec3<f32>(dot(p.v[0].xyz,v),dot(p.v[1].xyz,v),dot(p.v[2].xyz,v));}
fn unrot(v:vec3<f32>)->vec3<f32>{return p.v[0].xyz*v.x+p.v[1].xyz*v.y+p.v[2].xyz*v.z;}
fn stretch(x:f32,s:vec4<f32>)->f32 {
 let tl=(s.y-x)/max(s.y-s.x,0.0001);let tr=(x-s.x)/max(s.y-s.x,0.0001);
 let wl=select(2.0*tl-1.0,pow(max(tl,0.0),2.0),tl<=1.0);
 let wr=select(2.0*tr-1.0,pow(max(tr,0.0),2.0),tr<=1.0);
 return x-s.z*wl+s.w*wr;
}
fn widen(x:f32)->f32 {
 let w=p.v[15];let d=abs(x-w.w);let t=clamp((d-w.y)/(w.z-w.y),0.0,1.0);
 let g=min(d,w.y)+(w.z-w.y)*(t-t*t*t+0.5*t*t*t*t);
 return x+sign(x-w.w)*w.x*g;
}
@vertex fn vs(i:In)->Out {
 let pivot=p.v[3].xyz;let cam=p.v[3].w;let layer=p.v[7];let e=(i.pos.xy-p.v[4].xy)/p.v[4].zw;
 let inside=smoothstep(0.0,0.4,1.0-dot(e,e));var dz=layer.x;
 if layer.y>0.5 && p.v[8].y>p.v[8].x {dz=mix(p.v[8].z,layer.x,smoothstep(p.v[8].x,p.v[8].y,i.uv.y));}
 if layer.y>0.5 && p.v[9].y>p.v[9].x {dz=mix(dz,p.v[9].z,smoothstep(p.v[9].x,p.v[9].y,abs(i.uv.x-0.5)));}
 var a=i.pos+vec3<f32>(0.0,0.0,dz*inside);let wh=i.hang*layer.y;
 if wh>0.0 {
  let side=sign(i.uv.x-0.5);let t=clamp((i.uv.y-p.v[11].x)/(p.v[11].y-p.v[11].x),0.0,1.0);
  a.x+=side*p.v[11].z*t*t*wh;
  let cx=side*p.v[10].y;a.x=cx+(a.x-cx)*mix(1.0,p.v[12].x,wh*smoothstep(p.v[12].y,p.v[12].z,i.uv.y));
  a.y=i.root.y+(a.y-i.root.y)*mix(1.0,p.v[10].z,wh);
 }
 var r=i.root;a.z=mix(a.z,r.z,wh);var normal=i.normal;
 if p.v[15].x!=0.0 {a.x=widen(a.x);r.x=widen(r.x);let k=1.0+p.v[15].x*(1.0-smoothstep(p.v[15].y,p.v[15].z,abs(i.pos.x-p.v[15].w)));normal=normalize(vec3<f32>(normal.x/k,normal.yz));}
 a=vec3<f32>(a.xy*(1.0-a.z/cam),a.z);r=vec3<f32>(r.xy*(1.0-r.z/cam),r.z);
 var q=rot(a-pivot);var o:Out;o.view=q+pivot;
 if wh>0.0 {let d=a.xy-r.xy;let c=cos(p.v[10].x-p.v[14].z);let s=sin(p.v[10].x-p.v[14].z);let hung=rot(r-pivot)+vec3<f32>(c*d.x-s*d.y,s*d.x+c*d.y,a.z-r.z);q=mix(q,hung,wh);}
 q.x=stretch(q.x,p.v[5]);q.y=stretch(q.y,p.v[6]);
 let roll=p.v[14];let xy=vec2<f32>(roll.x*q.x-roll.y*q.y,roll.y*q.x+roll.x*q.y)+pivot.xy;
 let anchor=vec2<f32>(p.v[4].x,p.v[4].y-p.v[4].w);
 q=vec3<f32>(anchor+(xy-anchor)*p.v[13].zw+p.v[13].xy,q.z+pivot.z);
 let w=1.0-q.z/cam;
 o.pos=vec4<f32>(q.xy*layer.w,(0.5-q.z*0.5)*w,w);
 o.uv=select(i.uv,p.v[26].xy+(i.uv-p.v[26].xy)*p.v[26].z,layer.z>0.5);
 let n2=rot(normal);let n0=select(normal,normalize(vec3<f32>(normal.xy,0.001)),layer.z>0.5);let light=p.v[29].xyz;
 let d=max(dot(n2,light),0.0)-max(dot(n0,light),0.0);o.shade=1.0+p.v[23].z*select(d*0.3,d,d<0.0);
 let nf=vec3<f32>(normal.xy,-normal.z);let df=max(dot(rot(nf),light),0.0)-max(dot(nf,light),0.0);o.shade_inside=1.0+p.v[23].z*select(df*0.3,df,df<0.0);
 return o;
}
fn sprite_rgb(e:vec4<f32>,right:bool)->vec3<f32>{let tint=select(p.v[30],p.v[31],right);return select(min(e.rgb*select(p.v[23].x,p.v[23].y,right),vec3<f32>(e.a)),tint.rgb*e.a,tint.w>0.5);}
fn eye_tex(t:vec2<f32>,right:bool)->vec4<f32>{let sample=textureSampleLevel(eyes,sample_linear,t,0.0);let e=vec4<f32>(sample.rgb*sample.a,sample.a);return select(vec4<f32>(p.v[25].rgb,1.0)*e.r,vec4<f32>(sprite_rgb(e,right),e.a),p.v[16].z>1.5);}
fn arc(pos:vec2<f32>,sc:vec2<f32>,radius:f32,th:f32)->f32{let q=vec2<f32>(abs(pos.x),pos.y);return select(abs(length(q)-radius),length(q-sc*radius),sc.y*q.x>sc.x*q.y)-th;}
fn formed_eye(t:vec2<f32>)->vec4<f32>{
 let right=t.x>0.5*(p.v[18].x+p.v[19].x);let g=select(p.v[18],p.v[19],right);let lid=p.v[20].x;let bend=p.v[20].y;let cut=p.v[20].z;let px=max(length(dpdy(t)),0.000001);
 var e=vec4<f32>(0.0);
 if lid>0.04 {let ts=vec2<f32>(t.x,g.y+(t.y-g.y)/lid);e=eye_tex(ts,right);if cut>0.0{var n=(ts-g.xy)/g.zw;n.x*=select(1.0,-1.0,right);let k=0.75*cut;var d=(n.y-mix(-1.25,-0.5,cut)-k*n.x)*g.w*lid;d/=sqrt(1.0+k*k*pow(g.w*lid/g.z,2.0));e*=smoothstep(-0.6*px,0.6*px,d);}}
 let th=(1.0-smoothstep(0.1,0.5,lid))*max(mix(0.2,0.26,bend)*g.z,0.9*px);
 if th>0.0 {let a=vec2<f32>(t.x-g.x,g.y-t.y);let hw=0.92*g.z;var d:f32;
  if bend<0.01 {d=length(vec2<f32>(max(abs(a.x)-hw,0.0),a.y))-th;} else {let s=bend*0.62*hw;let radius=(hw*hw+s*s)/(2.0*s);d=arc(a-vec2<f32>(0.0,0.5*s-radius),vec2<f32>(hw/radius,(radius-s)/radius),radius,th);}
  let cov=1.0-smoothstep(-0.6*px,0.6*px,d);e+=vec4<f32>(select(p.v[21].xyz,p.v[22].xyz,right),1.0)*max(cov-e.a,0.0);
 }
 return e;
}
fn shell_color(view:vec3<f32>)->vec3<f32>{
 let head=p.v[27];let cam=vec3<f32>(0.0,0.0,p.v[3].w);let pivot=vec3<f32>(head.xy,0.0);
 let c0=unrot(cam-pivot);let dv=unrot(view-cam);let a0=unrot(view-pivot)+pivot;
 var q=(a0.xy/(1.0-a0.z/p.v[3].w)-head.xy)/head.zw;
 for(var i=0;i<2;i++){let z=-0.25+textureSampleLevel(shell_map,sample_linear,vec2<f32>(fract(atan2(-q.y,q.x)/6.2831853),0.5),0.0).a*0.75;
 let xy=c0.xy+dv.xy*((z-c0.z)/dv.z)+pivot.xy;q=(xy/(1.0-z/p.v[3].w)-head.xy)/head.zw;}
 let back=max(length(q)-1.0,0.0);q.y+=p.v[28].y*back;let u=atan2(-q.y,q.x)/6.2831853;
 let c=textureSampleLevel(shell_map,sample_linear,vec2<f32>(fract(u),0.5),0.0).rgb;var m=vec3<f32>(0.0);
 for(var i=-2;i<=2;i++){let weight=3.0-abs(f32(i));m+=weight*textureSampleLevel(shell_map,sample_linear,vec2<f32>(fract(u+f32(i)/36.0),0.5),0.0).rgb;}
 return mix(c,m/9.0,smoothstep(0.0,p.v[28].x,back));
}
@fragment fn fs(i:Out,@builtin(front_facing)front:bool)->@location(0)vec4<f32>{
 var c=textureSampleLevel(image,sample_linear,i.uv,0.0);c=vec4<f32>(c.rgb*c.a,c.a);
 if p.v[7].z>0.5 {c=vec4<f32>(shell_color(i.view),1.0);}
 if p.v[16].z>1.5 {
  let point=i.uv-p.v[16].xy;let left=point.x<0.5*(p.v[17].x+p.v[17].y);let center=vec2<f32>(select(p.v[17].y,p.v[17].x,left),p.v[17].z);
  let t=center+(point-center)/p.v[17].w;var e=formed_eye(t)*c.a;c=vec4<f32>(e.rgb+c.rgb*(1.0-e.a),c.a);
 }else if p.v[16].z>0.5 {
  let m=textureSampleLevel(eyes,sample_linear,i.uv,0.0);let moved=formed_eye(i.uv-p.v[16].xy).a*m.g;var erase=max(clamp(m.r*3.0,0.0,1.0),m.b);if p.v[20].w>0.5{erase=clamp(max(m.r*3.0,m.b*2.5),0.0,1.0);}c=vec4<f32>(mix(mix(c.rgb,p.v[24].rgb*c.a,erase),p.v[25].rgb*c.a,moved),c.a);
 }
 if p.v[7].z>0.5{c*=p.v[26].w;}
 if c.a<p.v[16].w{discard;}
 c=vec4<f32>(c.rgb*select(i.shade,i.shade_inside,p.v[7].z>0.5&&!front),c.a);return c;
}

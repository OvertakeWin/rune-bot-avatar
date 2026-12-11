struct Quad { rect:vec4<f32>, destination:vec4<f32> }
@group(0) @binding(0) var<uniform> q:Quad;
@group(0) @binding(1) var image:texture_2d<f32>;
@group(0) @binding(2) var sample_linear:sampler;
struct Out{@builtin(position)pos:vec4<f32>,@location(0)uv:vec2<f32>}
@vertex fn vs(@builtin(vertex_index)i:u32)->Out{
 let uv=vec2<f32>(f32(i&1u),f32(i>>1u));var o:Out;o.uv=uv;
 let xy=q.rect.xy+uv*q.rect.zw;o.pos=vec4<f32>(xy/q.destination.xy*vec2<f32>(2.0,-2.0)+vec2<f32>(-1.0,1.0),0.0,1.0);return o;
}
fn linear(c:vec3<f32>)->vec3<f32>{return select(c/12.92,pow((c+vec3<f32>(0.055))/1.055,vec3<f32>(2.4)),c>vec3<f32>(0.04045));}
@fragment fn fs(i:Out)->@location(0)vec4<f32>{
 var c=textureSample(image,sample_linear,i.uv);if q.destination.z<0.5 && c.a>0.001{c=vec4<f32>(linear(c.rgb/c.a)*c.a,c.a);}return c*q.destination.w;
}

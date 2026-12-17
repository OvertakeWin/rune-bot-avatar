//! Native port of bot-avatar's MIT-licensed relief mesh and layered head renderer.
//! Upstream: https://github.com/Jaciezyt/bot-avatar (Jaciezyt).
//! No browser, demo character art, or per-frame CPU image copies are used.
#![forbid(unsafe_code)]
//
// Copyright (c) 2026 Jaciezyt
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

use base64::{Engine, engine::general_purpose::STANDARD};
use rune::{Compositor, Frame, wgpu};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};
use wgpu::util::DeviceExt;

/// Live poses in the same order as the packs passed to the compositor.
pub type AvatarControls = Rc<RefCell<Vec<AvatarPose>>>;

/// One compositor frame. Counts are per slot lookup, byte gauges cover all retained textures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AvatarFrameStats {
    pub cache_hits: u64,
    pub cache_misses: u64,
    /// RGBA texels in the exact-pose cache.
    pub cache_bytes: u64,
    /// Includes cache, depth, layer and shell texels, excluding driver padding.
    pub texture_bytes: u64,
    /// CPU-side elapsed time preparing avatars and encoding their draws, excluding other UI work.
    pub cpu_us: u64,
}

#[derive(Default)]
struct Metrics {
    enabled: Cell<bool>,
    frame: Cell<Option<AvatarFrameStats>>,
}

/// UI-thread handle for one compositor. Collection starts disabled.
#[derive(Clone)]
pub struct AvatarMetrics(Rc<Metrics>);

impl AvatarMetrics {
    pub fn set_enabled(&self, enabled: bool) {
        self.0.enabled.set(enabled);
        if !enabled {
            self.0.frame.set(None);
        }
    }

    /// Consume the latest sample once. Unread samples are replaced on the next render.
    pub fn take_frame(&self) -> Option<AvatarFrameStats> {
        self.0.frame.take()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AvatarPose {
    pub yaw: f32,
    pub pitch: f32,
    pub gaze_yaw: f32,
    pub gaze_pitch: f32,
    pub blink: f32,
    pub lid: f32,
    pub bend: f32,
    pub cut: f32,
    pub roll: f32,
    pub x: f32,
    pub y: f32,
    pub squash: f32,
    pub lock_yaw: f32,
}

impl Default for AvatarPose {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            gaze_yaw: 0.0,
            gaze_pitch: 0.0,
            blink: 0.0,
            lid: 1.0,
            bend: 0.0,
            cut: 0.0,
            roll: 0.0,
            x: 0.0,
            y: 0.0,
            squash: 0.0,
            lock_yaw: 0.0,
        }
    }
}

struct Raster {
    w: u32,
    h: u32,
    bytes: Vec<u8>,
}
impl Raster {
    fn at(&self, u: f32, v: f32) -> [f32; 4] {
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return [0.0; 4];
        }
        let k = ((v * self.h as f32) as usize * self.w as usize + (u * self.w as f32) as usize) * 4;
        std::array::from_fn(|i| self.bytes[k + i] as f32 / 255.0)
    }
}
struct Pack {
    rig: Value,
    images: Vec<Raster>,
    front: Vec<f32>,
    front_indices: Vec<u16>,
    shell: Vec<f32>,
    shell_indices: Vec<u16>,
    eyes: [[f32; 4]; 2],
    colors: [[f32; 3]; 2],
}
fn num(v: &Value, fallback: f32) -> f32 {
    v.as_f64()
        .filter(|n| n.is_finite())
        .map_or(fallback, |n| n as f32)
}
fn a(v: &Value, i: usize, fallback: f32) -> f32 {
    num(&v[i], fallback)
}
fn smooth(lo: f32, hi: f32, x: f32) -> f32 {
    if hi <= lo {
        return if x >= hi { 1.0 } else { 0.0 };
    }
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn head(r: &Value) -> [f32; 4] {
    [
        num(&r["head"]["x"], 0.5),
        num(&r["head"]["y"], 0.5),
        num(&r["head"]["rx"], 0.35),
        num(&r["head"]["ry"], 0.4),
    ]
}
fn relief(r: &Value, u: f32, v: f32) -> f32 {
    let [x, y, rx, ry] = head(r);
    let mut z = num(&r["head"]["depth"], 0.3)
        * (1.0 - ((u - x) / rx).powi(2) - ((v - y) / ry).powi(2))
            .max(0.0)
            .powf(num(&r["head"]["profile"], 0.5));
    for b in r["bumps"].as_array().into_iter().flatten() {
        let q = (1.0
            - ((u - num(&b["x"], 0.5)) / num(&b["rx"], num(&b["r"], 0.2))).powi(2)
            - ((v - num(&b["y"], 0.5)) / num(&b["ry"], num(&b["r"], 0.2))).powi(2))
        .max(0.0);
        let d = num(&b["depth"], 0.0)
            * q.powf(if b["mode"] == "add" {
                2.0
            } else {
                num(&b["power"], 0.5)
            });
        z = if b["mode"] == "add" {
            z + d
        } else {
            z.max(d) + (0.05 - (z - d).abs()).max(0.0).powi(2) / 0.2
        };
    }
    z
}
fn inside(r: &Value, u: f32, v: f32) -> f32 {
    let [x, y, rx, ry] = head(r);
    smooth(
        0.0,
        0.4,
        1.0 - ((u - x) / rx).powi(2) - ((v - y) / ry).powi(2),
    )
}
fn hair_dz(r: &Value, u: f32, v: f32) -> f32 {
    let b = num(&r["backDepth"], -0.08);
    let mut d = num(&r["hairDepth"], 0.05);
    if r["hairRamp"].is_array() {
        d = b + (d - b) * smooth(a(&r["hairRamp"], 0, 0.0), a(&r["hairRamp"], 1, 1.0), v);
    }
    if r["hairSide"].is_array() {
        d = b
            + (d - b)
                * (1.0
                    - smooth(
                        a(&r["hairSide"], 0, 0.0),
                        a(&r["hairSide"], 1, 1.0),
                        (u - 0.5).abs(),
                    ));
    }
    d
}
fn norm(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
        .sqrt()
        .max(0.00001);
    v.map(|c| c / len)
}
fn mesh(r: &Value) -> (Vec<f32>, Vec<u16>) {
    const N: usize = 72;
    let mut verts = Vec::with_capacity((N + 1) * (N + 1) * 12);
    let mut indices = Vec::with_capacity(N * N * 6);
    let l = &r["locks"];
    let root = num(&l["root"], 0.5);
    let blur = num(&l["rootBlur"], 0.0);
    let mut roots = vec![0.0; N + 1];
    for (i, z) in roots.iter_mut().enumerate() {
        let u = i as f32 / N as f32;
        let mut sum = 0.0;
        let mut weight = 0.0;
        for t in -12i32..=12 {
            let delta = t as f32 / 12.0 * 3.0 * blur;
            let w = if blur > 0.0 {
                (-0.5 * (delta / blur).powi(2)).exp()
            } else {
                1.0
            };
            sum += w
                * (relief(r, u + delta, root)
                    + hair_dz(r, u + delta, root) * inside(r, u + delta, root));
            weight += w;
        }
        *z = sum / weight;
    }
    for j in 0..=N {
        for (i, &root_z) in roots.iter().enumerate() {
            let u = i as f32 / N as f32;
            let v = j as f32 / N as f32;
            let e = 1.0 / N as f32;
            let n = norm([
                -(relief(r, u + e, v) - relief(r, u - e, v)) / (2.0 * e),
                (relief(r, u, v + e) - relief(r, u, v - e)) / (2.0 * e),
                1.0,
            ]);
            let side = (1.0 - smooth(a(&l["x"], 0, 0.3) - 0.03, a(&l["x"], 0, 0.3) + 0.03, u)).max(
                smooth(a(&l["x"], 1, 0.7) - 0.03, a(&l["x"], 1, 0.7) + 0.03, u),
            );
            let hang = if l.is_object() {
                side * smooth(root, num(&l["full"], 0.7), v)
            } else {
                0.0
            };
            verts.extend_from_slice(&[
                u - 0.5,
                0.5 - v,
                relief(r, u, v),
                u,
                v,
                n[0],
                n[1],
                n[2],
                hang,
                u - 0.5,
                0.5 - root,
                root_z,
            ]);
        }
    }
    for j in 0..N {
        for i in 0..N {
            let q = (j * (N + 1) + i) as u16;
            let n = (N + 1) as u16;
            indices.extend_from_slice(&[q, q + n, q + 1, q + 1, q + n, q + n + 1]);
        }
    }
    (verts, indices)
}
fn shell_mesh(r: &Value) -> (Vec<f32>, Vec<u16>) {
    if !r["backShell"].is_object() {
        return (vec![], vec![]);
    }
    let [x, y, rx, ry] = head(r);
    let rings = [
        0.0f32, 0.25, 0.45, 0.6, 0.72, 0.82, 0.89, 0.94, 0.97, 0.985, 0.995, 1.0,
    ];
    let seg = 192usize;
    let mut verts = Vec::new();
    let mut indices = Vec::new();
    for (k, &rad) in rings.iter().enumerate() {
        for j in 0..if k == 0 { 1 } else { seg } {
            let angle = j as f32 / seg as f32 * std::f32::consts::TAU;
            let nx = rad * angle.cos();
            let ny = rad * angle.sin();
            let u = x + nx * rx;
            let v = y + ny * ry;
            let d = num(&r["backShell"]["depth"], 0.3)
                * (1.0
                    - smooth(
                        a(&r["backShell"]["taper"], 0, 0.6),
                        a(&r["backShell"]["taper"], 1, 0.85),
                        v,
                    ))
                .max(0.05);
            let z = -d * (1.0 - rad * rad).max(0.0).sqrt();
            let n = norm([nx / rx, -ny / ry, z / (d * d)]);
            verts.extend_from_slice(&[
                u - 0.5,
                0.5 - v,
                z,
                u,
                v,
                n[0],
                n[1],
                n[2],
                0.0,
                0.0,
                0.0,
                0.0,
            ]);
        }
    }
    for j in 0..seg {
        indices.extend_from_slice(&[0, (1 + j) as u16, (1 + (j + 1) % seg) as u16]);
    }
    for k in 1..rings.len() - 1 {
        let q = 1 + (k - 1) * seg;
        for j in 0..seg {
            let j1 = (j + 1) % seg;
            indices.extend_from_slice(&[
                (q + j) as u16,
                (q + seg + j) as u16,
                (q + j1) as u16,
                (q + j1) as u16,
                (q + seg + j) as u16,
                (q + seg + j1) as u16,
            ]);
        }
    }
    (verts, indices)
}

impl Pack {
    fn load(bytes: &[u8], cache: &rune::ImageCache) -> Result<Self, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if value["format"] != "bot-avatar-pack" || value["version"] != 1 {
            return Err("Unsupported avatar pack format".into());
        }
        let rig = value["rig"].clone();
        let mut images = Vec::new();
        for name in ["back", "face", "hair", "eyes"] {
            let src = value["layers"][name]
                .as_str()
                .ok_or_else(|| format!("Missing avatar layer {name}"))?;
            let encoded = src
                .split_once(",")
                .ok_or("Invalid embedded avatar layer")?
                .1;
            let data = STANDARD.decode(encoded).map_err(|e| e.to_string())?;
            let image = cache.load(data);
            image.wait().map_err(|e| e.to_string())?;
            let (w, h, bytes) = image.to_rgba().ok_or("Avatar layer decode failed")?;
            if w > 2048 || h > 2048 {
                return Err("Avatar layer exceeds 2048 pixels".into());
            }
            images.push(Raster { w, h, bytes });
        }
        let (front, front_indices) = mesh(&rig);
        let (shell, shell_indices) = shell_mesh(&rig);
        let eye = &images[3];
        let mode = if rig["eyes"]["mode"] == "sprite" {
            3
        } else {
            0
        };
        let mut boxes = [[1.0f32, 1.0, 0.0, 0.0]; 2];
        let mut sum = 0.0;
        let mut count = 0.0;
        for y in 0..256 {
            for x in 0..256 {
                let u = (x as f32 + 0.5) / 256.0;
                let v = (y as f32 + 0.5) / 256.0;
                if eye.at(u, v)[mode] > 0.5 {
                    sum += u;
                    count += 1.0;
                }
            }
        }
        let middle = if count > 0.0 { sum / count } else { 0.5 };
        for y in 0..256 {
            for x in 0..256 {
                let u = (x as f32 + 0.5) / 256.0;
                let v = (y as f32 + 0.5) / 256.0;
                if eye.at(u, v)[mode] > 0.5 {
                    let b = &mut boxes[usize::from(u >= middle)];
                    b[0] = b[0].min(u);
                    b[1] = b[1].min(v);
                    b[2] = b[2].max(u);
                    b[3] = b[3].max(v);
                }
            }
        }
        let eyes = boxes.map(|b| {
            if b[2] > b[0] {
                [
                    (b[0] + b[2]) * 0.5,
                    (b[1] + b[3]) * 0.5,
                    (b[2] - b[0] + 1.0 / 256.0) * 0.5,
                    (b[3] - b[1] + 1.0 / 256.0) * 0.5,
                ]
            } else {
                [0.5, 0.5, 0.05, 0.05]
            }
        });
        let colors = eyes.map(|g| {
            let mut c = [0.0; 3];
            let mut n = 0.0;
            for y in 0..24 {
                for x in 0..24 {
                    let dx = (x as f32 / 23.0 - 0.5) * 1.2;
                    let dy = (y as f32 / 23.0 - 0.5) * 1.2;
                    if dx * dx + dy * dy > 0.36 {
                        continue;
                    }
                    let p = eye.at(g[0] + dx * g[2], g[1] + dy * g[3]);
                    if p[3] > 0.9 {
                        for i in 0..3 {
                            c[i] += p[i];
                        }
                        n += 1.0;
                    }
                }
            }
            if n > 0.0 {
                c.map(|v| v / n)
            } else {
                [0.3, 0.3, 0.35]
            }
        });
        Ok(Self {
            rig,
            images,
            front,
            front_indices,
            shell,
            shell_indices,
            eyes,
            colors,
        })
    }
}

pub struct AvatarCompositor {
    packs: Vec<Pack>,
    slots: HashMap<u32, usize>,
    controls: AvatarControls,
    metrics: AvatarMetrics,
    gpu: Option<Gpu>,
    device_key: Option<rune::compose::DeviceKey>,
}
impl AvatarCompositor {
    /// Load trusted v1 packs and map each unique Rune effect mark to its pack index.
    /// Give every simultaneously rendered portrait its own mark, even when it shares a pose.
    pub fn new(
        packs: &[&[u8]],
        controls: AvatarControls,
        slots: &[(u32, usize)],
    ) -> Result<Self, String> {
        let mut marks = HashMap::new();
        for &(mark, index) in slots {
            if mark == 0 || index >= packs.len() || marks.insert(mark, index).is_some() {
                return Err(
                    "Avatar effect marks must be nonzero, unique, and reference a loaded pack"
                        .into(),
                );
            }
        }
        let cache = rune::ImageCache::new(Arc::new(|| {}));
        let packs = packs
            .iter()
            .map(|bytes| Pack::load(bytes, &cache))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            packs,
            slots: marks,
            controls,
            metrics: AvatarMetrics(Rc::default()),
            gpu: None,
            device_key: None,
        })
    }

    /// Obtain before moving this compositor into the Rune app.
    pub fn metrics(&self) -> AvatarMetrics {
        self.metrics.clone()
    }
}

fn fbytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|x| x.to_ne_bytes()).collect()
}
fn ubytes(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|x| x.to_ne_bytes()).collect()
}
struct Layer {
    group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
}
struct Mesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}
struct AvatarGpu {
    front: Mesh,
    shell: Option<Mesh>,
    layers: Vec<Layer>,
    pose: Option<AvatarPose>,
}
struct CachedPose {
    pose: AvatarPose,
    image: wgpu::TextureView,
    group: wgpu::BindGroup,
}
struct Target {
    size: [u32; 2],
    depth: wgpu::TextureView,
    uniform: wgpu::Buffer,
    last_quad: Option<[f32; 8]>,
    frames: Vec<CachedPose>,
    current: usize,
    next: usize,
}

impl Target {
    // Cache exact poses, not quantized gaze or facial expressions. Reuse
    // textures on eviction, and share one transient depth buffer per slot.
    fn select(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        pose: AvatarPose,
    ) -> bool {
        if let Some(i) = self.frames.iter().position(|cached| cached.pose == pose) {
            self.current = i;
            return true;
        }
        let [w, h] = self.size;
        // One short animation loop, at most 2 MiB of RGBA texels per slot
        // (or just the current frame when a large portrait exceeds that).
        let capacity = (524_288 / w / h).clamp(1, 48) as usize;
        self.current = self.next;
        self.next = (self.next + 1) % capacity;
        if self.current == self.frames.len() {
            let image = texture(
                device,
                "avatar offscreen",
                w,
                h,
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            )
            .create_view(&Default::default());
            // The explicit layout is common to every destination format.
            // All poses of this slot read the same placement and opacity.
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("avatar slot texture"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&image),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            });
            self.frames.push(CachedPose { pose, image, group });
        } else {
            self.frames[self.current].pose = pose;
        }
        false
    }
}
struct Gpu {
    avatars: Vec<AvatarGpu>,
    layer_bytes: u64,
    targets: HashMap<u32, Target>,
    draw: wgpu::RenderPipeline,
    no_depth: wgpu::RenderPipeline,
    depth_only: wgpu::RenderPipeline,
    quad_bindings: wgpu::BindGroupLayout,
    quad_layout: wgpu::PipelineLayout,
    quads: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}
fn gpu_mesh(device: &wgpu::Device, vertices: &[f32], indices: &[u16]) -> Mesh {
    Mesh {
        vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("avatar relief vertices"),
            contents: &fbytes(vertices),
            usage: wgpu::BufferUsages::VERTEX,
        }),
        indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("avatar relief indices"),
            contents: &ubytes(indices),
            usage: wgpu::BufferUsages::INDEX,
        }),
        count: indices.len() as u32,
    }
}

fn shell_map(pack: &Pack) -> Raster {
    const N: usize = 1024;
    let r = &pack.rig;
    let [x, y, rx, ry] = head(r);
    let image = &pack.images[0];
    let mut colors = vec![[0.0; 3]; N];
    let mut bytes = vec![0; N * 4];
    for j in 0..N {
        let angle = (j as f32 + 0.5) / N as f32 * std::f32::consts::TAU;
        let dx = angle.cos() * rx;
        let dy = angle.sin() * ry;
        let px = 1.0 / 1024.0 / dx.hypot(dy);
        let mut t = 0.3;
        while t < 1.0 && image.at(x + t * dx, y + t * dy)[3] >= 0.5 {
            t += 0.5 * px;
        }
        t = t.min(1.0);
        let mut c = [0.0; 3];
        let mut n = 0.0;
        let mut k = 1.5;
        while k <= 24.0 && (n == 0.0 || k <= 6.0) {
            let p = image.at(x + (t - k * px) * dx, y + (t - k * px) * dy);
            if p[3] >= 250.0 / 255.0 {
                for i in 0..3 {
                    c[i] += p[i] * 255.0;
                }
                n += 1.0;
            }
            k += 0.5;
        }
        if n > 0.0 {
            colors[j] = c.map(|v| v / n);
        }
        let u = x + t * dx;
        let v = y + t * dy;
        let z = relief(r, u, v) + num(&r["backDepth"], -0.08) * inside(r, u, v);
        bytes[j * 4 + 3] = (((z + 0.25) / 0.75).clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    for j in 0..N {
        for c in 0..3 {
            bytes[j * 4 + c] =
                ((colors[(j + N - 1) % N][c] + 2.0 * colors[j][c] + colors[(j + 1) % N][c]) / 4.0)
                    .round() as u8;
        }
    }
    Raster {
        w: N as u32,
        h: 1,
        bytes,
    }
}
fn upload(device: &wgpu::Device, queue: &wgpu::Queue, image: &Raster) -> wgpu::TextureView {
    let tex = texture(
        device,
        "avatar layer",
        image.w,
        image.h,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &image.bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(image.w * 4),
            rows_per_image: Some(image.h),
        },
        wgpu::Extent3d {
            width: image.w,
            height: image.h,
            depth_or_array_layers: 1,
        },
    );
    tex.create_view(&Default::default())
}
const UNIFORM: wgpu::BindingType = wgpu::BindingType::Buffer {
    ty: wgpu::BufferBindingType::Uniform,
    has_dynamic_offset: false,
    min_binding_size: None,
};
const TEXTURE: wgpu::BindingType = wgpu::BindingType::Texture {
    sample_type: wgpu::TextureSampleType::Float { filterable: true },
    view_dimension: wgpu::TextureViewDimension::D2,
    multisampled: false,
};
const SAMPLER: wgpu::BindingType = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);

// Rune's native pipelines require explicit layouts. Both shaders share binding 0
// across vertex and fragment stages. Only the fragment stage samples textures.
fn shader_layout<const N: usize>(
    device: &wgpu::Device,
    label: &str,
    types: [wgpu::BindingType; N],
) -> (wgpu::BindGroupLayout, wgpu::PipelineLayout) {
    let entries: [_; N] = std::array::from_fn(|i| wgpu::BindGroupLayoutEntry {
        binding: i as u32,
        visibility: if i == 0 {
            wgpu::ShaderStages::VERTEX_FRAGMENT
        } else {
            wgpu::ShaderStages::FRAGMENT
        },
        ty: types[i],
        count: None,
    });
    let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&group)],
        immediate_size: 0,
    });
    (group, layout)
}

fn pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    depth: bool,
    depth_only: bool,
) -> wgpu::RenderPipeline {
    let attributes =
        wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Float32x3,3=>Float32,4=>Float32x3];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("avatar relief"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 48,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(depth_only),
            depth_compare: Some(if depth {
                wgpu::CompareFunction::LessEqual
            } else {
                wgpu::CompareFunction::Always
            }),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: if depth_only {
                    wgpu::ColorWrites::empty()
                } else {
                    wgpu::ColorWrites::ALL
                },
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
impl Gpu {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, packs: &[Pack]) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bot-avatar native"),
            source: wgpu::ShaderSource::Wgsl(include_str!("avatar.wgsl").into()),
        });
        let (groups, layout) = shader_layout(
            device,
            "avatar textures and pose",
            [UNIFORM, TEXTURE, TEXTURE, SAMPLER, TEXTURE],
        );
        let (quad_bindings, quad_layout) =
            shader_layout(device, "avatar slot", [UNIFORM, TEXTURE, SAMPLER]);
        let draw = pipeline(device, &shader, &layout, true, false);
        let depth_only = pipeline(device, &shader, &layout, true, true);
        let no_depth = pipeline(device, &shader, &layout, false, false);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let mut layer_bytes = 0;
        let mut upload_layer = |image: &Raster| {
            layer_bytes += image.bytes.len() as u64;
            upload(device, queue, image)
        };
        let avatars = packs
            .iter()
            .map(|pack| {
                let images: Vec<_> = pack.images.iter().map(&mut upload_layer).collect();
                let shell = upload_layer(&shell_map(pack));
                // Independent uniforms per pass: queue writes never overwrite a previous layer's pose.
                let layers = (0..5)
                    .map(|index| {
                        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("avatar pose"),
                            size: 33 * 16,
                            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        let image = &images[match index {
                            0 | 1 => 0,
                            2 | 3 => 1,
                            _ => 2,
                        }];
                        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("avatar layer"),
                            layout: &groups,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: uniform.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::TextureView(image),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: wgpu::BindingResource::TextureView(&images[3]),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 3,
                                    resource: wgpu::BindingResource::Sampler(&sampler),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 4,
                                    resource: wgpu::BindingResource::TextureView(&shell),
                                },
                            ],
                        });
                        Layer { group, uniform }
                    })
                    .collect();
                AvatarGpu {
                    front: gpu_mesh(device, &pack.front, &pack.front_indices),
                    shell: (!pack.shell.is_empty())
                        .then(|| gpu_mesh(device, &pack.shell, &pack.shell_indices)),
                    layers,
                    pose: None,
                }
            })
            .collect();
        Self {
            avatars,
            layer_bytes,
            targets: HashMap::new(),
            draw,
            no_depth,
            depth_only,
            quad_bindings,
            quad_layout,
            quads: HashMap::new(),
            sampler,
        }
    }
}

fn rotation(r: &Value, pose: AvatarPose) -> [[f32; 3]; 3] {
    fn mul(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
        std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
    }
    fn ry(a: f32) -> [[f32; 3]; 3] {
        let (c, s) = (a.cos(), a.sin());
        [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
    }
    let p = (pose.pitch - num(&r["rest"]["pitch"], 0.0)).to_radians();
    let (c, s) = (p.cos(), p.sin());
    mul(
        mul(
            ry(pose.yaw.to_radians()),
            [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
        ),
        ry(-num(&r["rest"]["yaw"], 0.0).to_radians()),
    )
}
fn params(pack: &Pack, pose: AvatarPose) -> [[f32; 4]; 33] {
    let r = &pack.rig;
    let [x, y, rx, ry] = head(r);
    let eye = &r["eyes"];
    let lk = &r["locks"];
    let rot = rotation(r, pose);
    let mut u = [[0.0; 4]; 33];
    for i in 0..3 {
        u[i][..3].copy_from_slice(&rot[i]);
    }
    let cam = num(&r["camera"], 4.0);
    u[3] = [x - 0.5, 0.5 - y, 0.0, cam];
    u[4] = [x - 0.5, 0.5 - y, rx, ry];
    // Measure the visible front silhouette and restore the shrinking side of the head.
    let mut bounds = [
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];
    for radius in [1.0f32, 0.97, 0.9, 0.8, 0.65, 0.45, 0.2, 0.0] {
        for j in 0..64 {
            let angle = j as f32 / 64.0 * std::f32::consts::TAU;
            let dx = radius * angle.cos() * rx;
            let dy = -radius * angle.sin() * ry;
            let z = num(&r["head"]["depth"], 0.3)
                * (1.0 - (dx / rx).powi(2) - (dy / ry).powi(2))
                    .max(0.0)
                    .powf(num(&r["head"]["profile"], 0.5));
            let v = [dx, dy, z];
            let q: [f32; 2] = std::array::from_fn(|i| (0..3).map(|k| rot[i][k] * v[k]).sum());
            bounds[0] = bounds[0].min(q[0]);
            bounds[1] = bounds[1].max(q[0]);
            bounds[2] = bounds[2].min(q[1]);
            bounds[3] = bounds[3].max(q[1]);
        }
    }
    let d = num(&r["head"]["depth"], 0.3);
    let ex = ((rot[0][0] * rx).powi(2) + (rot[0][1] * ry).powi(2) + (rot[0][2] * d).powi(2)).sqrt();
    let ey = ((rot[1][0] * rx).powi(2) + (rot[1][1] * ry).powi(2) + (rot[1][2] * d).powi(2)).sqrt();
    let fill = num(&r["outlineFill"], 1.0);
    u[5] = [
        bounds[0],
        bounds[1],
        (bounds[0] + ex).max(0.0) * fill,
        (ex - bounds[1]).max(0.0) * fill,
    ];
    u[6] = [
        bounds[2],
        bounds[3],
        (bounds[2] + ey).max(0.0) * fill,
        (ey - bounds[3]).max(0.0) * fill,
    ];
    let zoom = num(&r["zoom"], 1.0);
    let bleed = num(&r["overflow"], 0.1).max((0.5 + num(&r["overflow"], 0.1)) * zoom - 0.5);
    u[7][3] = 2.0 * zoom / (1.0 + 2.0 * bleed);
    u[8] = [
        a(&r["hairRamp"], 0, 0.0),
        a(&r["hairRamp"], 1, 0.0),
        num(&r["backDepth"], -0.08),
        0.0,
    ];
    u[9] = [
        a(&r["hairSide"], 0, 0.0),
        a(&r["hairSide"], 1, 0.0),
        num(&r["backDepth"], -0.08),
        0.0,
    ];
    let max_swing = num(&lk["maxSwing"], 0.14);
    let swing = max_swing
        * (((pose.lock_yaw - pose.yaw).to_radians() * num(&lk["swing"], 0.35))
            / max_swing.max(0.001))
        .tanh();
    u[10] = [swing, num(&lk["center"], 0.0), num(&lk["length"], 1.0), 0.0];
    u[11] = [
        a(&lk["straighten"], 0, 0.5),
        a(&lk["straighten"], 1, 1.0),
        a(&lk["straighten"], 2, 0.0),
        0.0,
    ];
    u[12] = [
        a(&lk["width"], 0, 1.0),
        a(&lk["width"], 1, 0.0),
        a(&lk["width"], 2, 1.0),
        0.0,
    ];
    let squash = (1.0 + pose.squash).clamp(0.5, 1.5);
    u[13] = [pose.x, pose.y, 1.0 / squash.sqrt(), squash];
    let roll = pose.roll.to_radians();
    u[14] = [roll.cos(), roll.sin(), roll, 0.0];
    u[15] = [num(&r["faceWidth"], 1.0) - 1.0, 0.6 * rx, 1.1 * rx, x - 0.5];
    let shift = num(&eye["perDeg"], 0.0006);
    let ex = ((pose.gaze_yaw - pose.yaw) * shift)
        .clamp(a(&eye["x"], 0, -0.0175), a(&eye["x"], 1, 0.0175));
    let ey = (-(pose.gaze_pitch - pose.pitch) * shift)
        .clamp(a(&eye["y"], 0, -0.0125), a(&eye["y"], 1, 0.011));
    u[16] = [ex, ey, 0.0, 0.002];
    u[17] = [
        a(&eye["at"], 0, 0.5),
        a(&eye["at"], 1, 0.5),
        a(&eye["at"], 2, 0.5),
        num(&eye["scale"], 1.0).max(0.1),
    ];
    u[18] = pack.eyes[0];
    u[19] = pack.eyes[1];
    let lid = (pose.lid * (1.0 - pose.blink)).clamp(0.0, 1.3);
    u[20] = [
        lid,
        pose.bend.clamp(0.0, 1.3),
        pose.cut.clamp(0.0, 1.2),
        f32::from(lid < 0.999 || pose.bend > 0.001 || pose.cut > 0.001),
    ];
    for i in 0..2 {
        u[21 + i][..3].copy_from_slice(&pack.colors[i]);
    }
    u[23] = [
        num(&eye["light"], a(&eye["light"], 0, 1.0)),
        num(&eye["light"], a(&eye["light"], 1, 1.0)),
        num(&r["shade"], 0.0),
        0.0,
    ];
    for i in 0..3 {
        u[24][i] = a(&eye["skin"], i, 245.0) / 255.0;
        u[25][i] = a(&eye["iris"], i, 50.0) / 255.0;
    }
    let turned = ((rot[0][0] + rot[1][1] + rot[2][2] - 1.0) * 0.5)
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees();
    u[26] = [
        x,
        y,
        num(&r["backShell"]["uv"], 1.0),
        smooth(0.0, 0.08, turned),
    ];
    u[27] = [x - 0.5, 0.5 - y, rx, ry];
    u[28] = [
        num(&r["backShell"]["fade"], 0.2),
        num(&r["backShell"]["flow"], 1.5),
        1.0,
        cam,
    ];
    let light = norm([
        a(&r["light"], 0, -0.35),
        a(&r["light"], 1, 0.55),
        a(&r["light"], 2, 0.76),
    ]);
    u[29][..3].copy_from_slice(&light);
    let tint = &eye["tint"];
    for i in 0..2 {
        let t = if tint[0].is_array() { &tint[i] } else { tint };
        if t.is_array() {
            for (c, value) in u[30 + i].iter_mut().enumerate().take(3) {
                *value = a(t, c, 0.0) / 255.0;
            }
            u[30 + i][3] = 1.0;
        }
    }
    u
}

fn draw_mesh<'a>(
    pass: &mut wgpu::RenderPass<'a>,
    mesh: &'a Mesh,
    layer: &'a Layer,
    pipeline: &'a wgpu::RenderPipeline,
) {
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &layer.group, &[]);
    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint16);
    pass.draw_indexed(0..mesh.count, 0, 0..1);
}
impl AvatarGpu {
    fn update_pose(
        &mut self,
        pack: &Pack,
        pose: AvatarPose,
        mut write: impl FnMut(&wgpu::Buffer, &[u8]),
    ) {
        if self.pose != Some(pose) {
            self.pose = Some(pose);
            // The 512-point silhouette, rotations and eyes are identical for
            // every layer of this pose. Only the depth and layer flags vary.
            let mut u = params(pack, pose);
            let eye_mode = if pack.rig["eyes"]["mode"] == "sprite" {
                2.0
            } else {
                1.0
            };
            for (i, layer) in self.layers.iter().enumerate() {
                u[7][0] = match i {
                    1 => u[8][2],
                    4 => num(&pack.rig["hairDepth"], 0.05),
                    _ => 0.0,
                };
                u[7][1] = f32::from(i == 4);
                u[7][2] = f32::from(i == 0);
                u[16][2] = if matches!(i, 2 | 3) { eye_mode } else { 0.0 };
                u[16][3] = if i == 2 { 0.5 } else { 0.002 };
                let bytes = u.map(|row| row.map(f32::to_ne_bytes));
                write(&layer.uniform, bytes.as_flattened().as_flattened());
            }
        }
    }
}

impl Gpu {
    // Effect rectangles are already in device pixels. The same pack may be
    // drawn at different sizes; only meshes and pose uniforms are shared.
    fn size_target(&mut self, device: &wgpu::Device, mark: u32, size: [u32; 2]) {
        if self.targets.get(&mark).is_some_and(|t| t.size == size) {
            return;
        }
        let [w, h] = size;
        let depth = texture(
            device,
            "avatar depth",
            w,
            h,
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        )
        .create_view(&Default::default());
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("avatar slot rect"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.targets.insert(
            mark,
            Target {
                size,
                depth,
                uniform,
                last_quad: None,
                frames: Vec::new(),
                current: 0,
                next: 0,
            },
        );
    }

    fn render_avatar(&self, mark: u32, encoder: &mut wgpu::CommandEncoder, index: usize) {
        let target = &self.targets[&mark];
        let avatar = &self.avatars[index];
        // Separate depth scopes mirror upstream: shell, back layer, face occlusion, then hair.
        for stage in 0..2 {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("avatar native relief"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.frames[target.current].image,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if stage == 0 {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if stage == 0 {
                if let Some(shell) = &avatar.shell {
                    draw_mesh(&mut pass, shell, &avatar.layers[0], &self.depth_only);
                    draw_mesh(&mut pass, shell, &avatar.layers[0], &self.draw);
                }
            } else {
                draw_mesh(&mut pass, &avatar.front, &avatar.layers[1], &self.no_depth);
                draw_mesh(
                    &mut pass,
                    &avatar.front,
                    &avatar.layers[2],
                    &self.depth_only,
                );
                draw_mesh(&mut pass, &avatar.front, &avatar.layers[3], &self.draw);
                draw_mesh(&mut pass, &avatar.front, &avatar.layers[4], &self.no_depth);
            }
        }
    }
}

fn quad_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("avatar in Rune slot"),
        source: wgpu::ShaderSource::Wgsl(include_str!("avatar_quad.wgsl").into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("avatar slot"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl<S: 'static> Compositor<S> for AvatarCompositor {
    fn release_gpu(&mut self) {
        self.gpu = None;
        self.device_key = None;
        self.metrics.0.frame.set(None);
    }
    fn render(&mut self, f: &mut Frame<'_, S>) {
        let started = self.metrics.0.enabled.get().then(rune::time::now);
        let mut stats = started.map(|_| AvatarFrameStats::default());
        if self.device_key != Some(f.device_key()) {
            self.gpu = Some(Gpu::new(f.device, f.queue, &self.packs));
            self.device_key = Some(f.device_key());
        }
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        let poses = self.controls.borrow();
        let limit = f.device.limits().max_texture_dimension_2d;
        for slot in f.rt.effect_slots() {
            let Some(&i) = self.slots.get(&slot.mark) else {
                continue;
            };
            let Some(&pose) = poses.get(i) else { continue };
            let size = [slot.rect[2], slot.rect[3]].map(|v| (v.round() as u32).clamp(1, limit));
            gpu.size_target(f.device, slot.mark, size);
            let hit = gpu
                .targets
                .get_mut(&slot.mark)
                .expect("sized avatar slot")
                .select(f.device, &gpu.quad_bindings, &gpu.sampler, pose);
            if let Some(stats) = &mut stats {
                stats.cache_hits += u64::from(hit);
                stats.cache_misses += u64::from(!hit);
            }
            if hit {
                continue;
            }
            // Stage updates in the current encoder. Direct writes on native
            // Vulkan otherwise submit a separate command buffer per layer.
            gpu.avatars[i].update_pose(&self.packs[i], pose, |buffer, data| {
                f.ui.write_buffer(f.device, f.queue, f.encoder, buffer, 0, data);
            });
            gpu.render_avatar(slot.mark, f.encoder, i);
        }
        let mut elapsed = started.map(|t| t.elapsed()).unwrap_or_default();
        let clear = f.rt.clear_color();
        f.prepare_ui();
        f.ui.draw_with(f.encoder, f.target, clear, &mut |pass, site| {
            let Some(target) = gpu.targets.get_mut(&site.mark) else {
                return;
            };
            let quad_started = started.map(|_| rune::time::now());
            let pipeline = gpu
                .quads
                .entry(site.format)
                .or_insert_with(|| quad_pipeline(f.device, &gpu.quad_layout, site.format));
            let rect = site.instance.rect;
            // Pixel-align the output quad so a fractional layout origin
            // doesn't bilinearly filter the native-resolution face again.
            let uniform = [
                (rect[0] - site.origin[0]).round(),
                (rect[1] - site.origin[1]).round(),
                rect[2].round(),
                rect[3].round(),
                site.size[0] as f32,
                site.size[1] as f32,
                f32::from(site.srgb_blend),
                site.opacity,
            ];
            if target.last_quad != Some(uniform) {
                f.queue.write_buffer(
                    &target.uniform,
                    0,
                    uniform.map(f32::to_ne_bytes).as_flattened(),
                );
                target.last_quad = Some(uniform);
            }
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &target.frames[target.current].group, &[]);
            pass.draw(0..4, 0..1);
            if let Some(t) = quad_started {
                elapsed += t.elapsed();
            }
        });
        if let Some(mut stats) = stats {
            stats.cpu_us = elapsed.as_micros() as u64;
            stats.texture_bytes = gpu.layer_bytes;
            for target in gpu.targets.values() {
                let [w, h] = target.size;
                let bytes = u64::from(w) * u64::from(h) * 4;
                stats.cache_bytes += bytes * target.frames.len() as u64;
                stats.texture_bytes += bytes; // One Depth32Float texture per slot.
            }
            stats.texture_bytes += stats.cache_bytes;
            self.metrics.0.frame.set(Some(stats));
        }
    }
}

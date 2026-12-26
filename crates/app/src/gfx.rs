//! GPU drawing: rounded boxes, text and the guest screen.
use bytemuck::{Pod, Zeroable};
use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight,
};
use halcyon_display::Frame;
use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use winit::window::Window;

const ATLAS: u32 = 1024;
const MAX_QUADS: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

pub type Color = [f32; 4];

pub const fn rgb(hex: u32) -> Color {
    rgba(hex, 1.0)
}
pub const fn rgba(hex: u32, a: f32) -> Color {
    [
        ((hex >> 16) & 255) as f32 / 255.0,
        ((hex >> 8) & 255) as f32 / 255.0,
        (hex & 255) as f32 / 255.0,
        a,
    ]
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Quad {
    rect: [f32; 4],
    uv: [f32; 4],
    color: [f32; 4],
    /// Corner radius, 0 for a box or 1 for a glyph, border width, unused.
    params: [f32; 4],
}

const SHADER: &str = r"
struct Globals { screen: vec2f, turns: f32, pad: f32, guest: vec4f }
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var smp: sampler;

struct Quad {
  @location(0) rect: vec4f, @location(1) uv: vec4f,
  @location(2) color: vec4f, @location(3) params: vec4f,
}
struct V {
  @builtin(position) pos: vec4f, @location(0) uv: vec2f, @location(1) local: vec2f,
  @location(2) @interpolate(flat) half: vec2f, @location(3) @interpolate(flat) color: vec4f,
  @location(4) @interpolate(flat) params: vec4f,
}
fn corner(i: u32) -> vec2f { return vec2f(f32(i & 1u), f32(i >> 1u)); }
fn clip(p: vec2f) -> vec4f {
  return vec4f(p.x / g.screen.x * 2.0 - 1.0, 1.0 - p.y / g.screen.y * 2.0, 0.0, 1.0);
}
@vertex fn quad_vs(@builtin(vertex_index) i: u32, q: Quad) -> V {
  let c = corner(i);
  var v: V;
  v.pos = clip(q.rect.xy + c * q.rect.zw);
  v.uv = mix(q.uv.xy, q.uv.zw, c);
  v.half = q.rect.zw * 0.5;
  v.local = (c - 0.5) * q.rect.zw;
  v.color = q.color;
  v.params = q.params;
  return v;
}
@fragment fn quad_fs(v: V) -> @location(0) vec4f {
  let coverage = textureSampleLevel(tex, smp, v.uv, 0.0).r;
  if v.params.y > 0.5 { return vec4f(v.color.rgb, v.color.a * coverage); }
  let r = min(v.params.x, min(v.half.x, v.half.y));
  let d = abs(v.local) - v.half + r;
  let dist = length(max(d, vec2f(0.0))) + min(max(d.x, d.y), 0.0) - r;
  var a = clamp(0.5 - dist, 0.0, 1.0);
  if v.params.z > 0.0 { a = a * clamp(0.5 + dist + v.params.z, 0.0, 1.0); }
  return vec4f(v.color.rgb, v.color.a * a);
}
struct G { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn guest_vs(@builtin(vertex_index) i: u32) -> G {
  let c = corner(i);
  var uv = c;
  if g.turns > 2.5 { uv = vec2f(1.0 - c.y, c.x); }
  else if g.turns > 1.5 { uv = vec2f(1.0) - c; }
  else if g.turns > 0.5 { uv = vec2f(c.y, 1.0 - c.x); }
  return G(clip(g.guest.xy + c * g.guest.zw), uv);
}
@fragment fn guest_fs(v: G) -> @location(0) vec4f {
  return vec4f(textureSampleLevel(tex, smp, v.uv, 0.0).rgb, 1.0);
}";

/// Maps a point on the displayed picture (0 to 1) to the guest's unrotated screen.
pub fn unrotate(turns: u8, (x, y): (f32, f32)) -> (f32, f32) {
    match turns & 3 {
        1 => (y, 1.0 - x),
        2 => (1.0 - x, 1.0 - y),
        3 => (1.0 - y, x),
        _ => (x, y),
    }
}

#[derive(Clone, Copy)]
struct Glyph {
    uv: [f32; 4],
    size: [f32; 2],
    offset: [f32; 2],
}

struct Line {
    glyphs: Vec<(f32, f32, Glyph)>,
    width: f32,
    used: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Font {
    pub px: u32,
    pub bold: bool,
}

struct Guest {
    texture: wgpu::Texture,
    bind: wgpu::BindGroup,
    serial: u64,
}

pub struct Gfx {
    pub size: (u32, u32),
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    quad_pipe: wgpu::RenderPipeline,
    guest_pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    quads: wgpu::Buffer,
    sampler: wgpu::Sampler,
    atlas: wgpu::Texture,
    atlas_bind: wgpu::BindGroup,
    guest: Option<Guest>,
    list: Vec<Quad>,
    fonts: FontSystem,
    swash: SwashCache,
    glyphs: HashMap<cosmic_text::CacheKey, Option<Glyph>>,
    /// Shaped lines per font; looked up by `&str`, so drawing cached text does not allocate.
    lines: HashMap<Font, HashMap<String, Line>>,
    shelf: (u32, u32, u32),
    frame_no: u64,
}

impl Gfx {
    pub fn new(window: Arc<Window>) -> Result<Self, String> {
        let size = window.inner_size();
        let size = (size.width.max(1), size.height.max(1));
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("no window surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("no usable GPU was found; check your graphics driver ({e})"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| format!("the GPU could not be opened: {e}"))?;
        let caps = surface.get_capabilities(&adapter);
        // A plain (not sRGB) format passes guest pixels through unchanged.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .or(caps.formats.first().copied())
            .ok_or("the window has no usable pixel format")?;
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::Fifo
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | (caps.usages & wgpu::TextureUsages::COPY_SRC),
            format,
            color_space: Default::default(),
            width: size.0,
            height: size.1,
            present_mode,
            desired_maximum_frame_latency: 1,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4];
        let quad_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<Quad>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &attributes,
        };
        let pipe = |vs, fs, buffers: &[Option<wgpu::VertexBufferLayout>], blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&pipe_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let quad_pipe = pipe(
            "quad_vs",
            "quad_fs",
            &[Some(quad_layout)],
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        let guest_pipe = pipe("guest_vs", "guest_fs", &[], None);
        let buffer = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let globals = buffer(32, wgpu::BufferUsages::UNIFORM);
        let quads = buffer(
            (MAX_QUADS * size_of::<Quad>()) as u64,
            wgpu::BufferUsages::VERTEX,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let atlas = texture(&device, ATLAS, ATLAS, wgpu::TextureFormat::R8Unorm);
        let atlas_bind = bind(&device, &layout, &globals, &atlas, &sampler);
        Ok(Self {
            size,
            surface,
            config,
            device,
            queue,
            quad_pipe,
            guest_pipe,
            layout,
            globals,
            quads,
            sampler,
            atlas,
            atlas_bind,
            guest: None,
            list: Vec::with_capacity(MAX_QUADS),
            fonts: fonts(),
            swash: SwashCache::new(),
            glyphs: HashMap::new(),
            lines: HashMap::new(),
            shelf: (1, 1, 0),
            frame_no: 0,
        })
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w > 0 && h > 0 {
            self.size = (w, h);
            (self.config.width, self.config.height) = (w, h);
            self.surface.configure(&self.device, &self.config);
        }
    }

    pub fn fill(&mut self, r: Rect, radius: f32, color: Color) {
        self.push(r, [0.0; 4], color, [radius, 0.0, 0.0, 0.0]);
    }
    pub fn outline(&mut self, r: Rect, radius: f32, width: f32, color: Color) {
        self.push(r, [0.0; 4], color, [radius, 0.0, width, 0.0]);
    }
    fn push(&mut self, r: Rect, uv: [f32; 4], color: Color, params: [f32; 4]) {
        if self.list.len() < MAX_QUADS {
            self.list.push(Quad {
                rect: [r.x, r.y, r.w, r.h],
                uv,
                color,
                params,
            });
        }
    }

    fn line(&mut self, text: &str, font: Font) -> &Line {
        if !self.lines.get(&font).is_some_and(|m| m.contains_key(text)) {
            let line = self.shape(text, font);
            self.lines
                .entry(font)
                .or_default()
                .insert(text.to_owned(), line);
        }
        let frame = self.frame_no;
        let line = self
            .lines
            .get_mut(&font)
            .and_then(|m| m.get_mut(text))
            .expect("inserted above");
        line.used = frame;
        line
    }

    fn shape(&mut self, text: &str, font: Font) -> Line {
        let px = font.px as f32;
        let mut buf = Buffer::new(&mut self.fonts, Metrics::new(px, px * 1.3));
        let weight = if font.bold {
            Weight::SEMIBOLD
        } else {
            Weight::NORMAL
        };
        let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
        buf.set_size(None, None);
        buf.set_text(text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.fonts, false);
        let mut placed = Vec::new();
        let mut width = 0f32;
        for run in buf.layout_runs() {
            width = width.max(run.line_w);
            for g in run.glyphs {
                let p = g.physical((0.0, run.line_y), 1.0);
                placed.push((p.x as f32, p.y as f32, p.cache_key));
            }
        }
        let glyphs = placed
            .into_iter()
            .filter_map(|(x, y, key)| Some((x, y, self.glyph(key)?)))
            .collect();
        Line {
            glyphs,
            width,
            used: self.frame_no,
        }
    }

    fn glyph(&mut self, key: cosmic_text::CacheKey) -> Option<Glyph> {
        if let Some(g) = self.glyphs.get(&key) {
            return *g;
        }
        let image = self.swash.get_image_uncached(&mut self.fonts, key);
        let g = image.and_then(|i| {
            let (w, h) = (i.placement.width, i.placement.height);
            if w == 0 || h == 0 || w >= ATLAS {
                return None;
            }
            let alpha: Vec<u8> = match i.content {
                SwashContent::Mask => i.data,
                _ => i.data.iter().skip(3).step_by(4).copied().collect(),
            };
            let (mut x, mut y, mut row) = self.shelf;
            if x + w + 1 > ATLAS {
                (x, y, row) = (1, y + row + 1, 0);
            }
            if y + h + 1 > ATLAS {
                return None;
            }
            self.shelf = (x + w + 1, y, row.max(h));
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &alpha,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            let s = ATLAS as f32;
            Some(Glyph {
                uv: [
                    x as f32 / s,
                    y as f32 / s,
                    (x + w) as f32 / s,
                    (y + h) as f32 / s,
                ],
                size: [w as f32, h as f32],
                offset: [i.placement.left as f32, -i.placement.top as f32],
            })
        });
        self.glyphs.insert(key, g);
        g
    }

    pub fn text_width(&mut self, text: &str, font: Font) -> f32 {
        self.line(text, font).width
    }

    /// Draws one line with its top left corner at `x`, `y`.
    pub fn text(&mut self, x: f32, y: f32, text: &str, font: Font, color: Color) {
        self.line(text, font);
        let (x, y) = (x.round(), y.round());
        // Borrow the cached line and the quad list separately.
        let Some(line) = self.lines.get(&font).and_then(|m| m.get(text)) else {
            return;
        };
        for (gx, gy, g) in &line.glyphs {
            if self.list.len() < MAX_QUADS {
                self.list.push(Quad {
                    rect: [
                        x + gx + g.offset[0],
                        y + gy + g.offset[1],
                        g.size[0],
                        g.size[1],
                    ],
                    uv: g.uv,
                    color,
                    params: [0.0, 1.0, 0.0, 0.0],
                });
            }
        }
    }

    pub fn text_centered(&mut self, r: Rect, text: &str, font: Font, color: Color) {
        let w = self.text_width(text, font);
        let h = font.px as f32 * 1.3;
        self.text(
            r.x + (r.w - w) / 2.0,
            r.y + (r.h - h) / 2.0,
            text,
            font,
            color,
        );
    }

    /// Uploads a new guest frame unless it is already on the GPU.
    pub fn upload(&mut self, f: &Frame) {
        let format = if f.red_first() {
            wgpu::TextureFormat::Rgba8Unorm
        } else {
            wgpu::TextureFormat::Bgra8Unorm
        };
        let fits = self.guest.as_ref().is_some_and(|g| {
            (g.texture.width(), g.texture.height(), g.texture.format())
                == (f.width, f.height, format)
        });
        if !fits {
            let texture = texture(&self.device, f.width, f.height, format);
            let bind = bind(
                &self.device,
                &self.layout,
                &self.globals,
                &texture,
                &self.sampler,
            );
            self.guest = Some(Guest {
                texture,
                bind,
                serial: u64::MAX,
            });
        }
        let Some(guest) = &mut self.guest else { return };
        if guest.serial == f.serial {
            return;
        }
        guest.serial = f.serial;
        let Some((bytes, stride)) = f.bytes() else {
            return;
        };
        self.queue.write_texture(
            guest.texture.as_image_copy(),
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride as u32),
                rows_per_image: None,
            },
            guest.texture.size(),
        );
    }

    /// Draws everything queued since the last call. `guest` places the Android screen under the UI.
    pub fn present(
        &mut self,
        clear: Color,
        guest: Option<(Rect, u8)>,
        shot: Option<&std::path::Path>,
    ) -> io::Result<()> {
        use wgpu::CurrentSurfaceTexture as C;
        let target = match self.surface.get_current_texture() {
            C::Success(t) => t,
            C::Suboptimal(t) => {
                drop(t);
                self.surface.configure(&self.device, &self.config);
                match self.surface.get_current_texture() {
                    C::Success(t) | C::Suboptimal(t) => t,
                    _ => return self.skip(),
                }
            }
            C::Outdated | C::Lost => {
                self.surface.configure(&self.device, &self.config);
                return self.skip();
            }
            _ => return self.skip(),
        };
        let (rect, turns) = guest.unwrap_or((Rect::new(0.0, 0.0, 0.0, 0.0), 0));
        let globals = [
            self.size.0 as f32,
            self.size.1 as f32,
            f32::from(turns),
            0.0,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
        ];
        self.queue
            .write_buffer(&self.globals, 0, bytemuck::cast_slice(&globals));
        self.queue
            .write_buffer(&self.quads, 0, bytemuck::cast_slice(&self.list));
        let view = target.texture.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let [r, g, b, a] = clear.map(f64::from);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let (Some(_), Some(g)) = (guest, &self.guest) {
                pass.set_pipeline(&self.guest_pipe);
                pass.set_bind_group(0, &g.bind, &[]);
                pass.draw(0..4, 0..1);
            }
            pass.set_pipeline(&self.quad_pipe);
            pass.set_bind_group(0, &self.atlas_bind, &[]);
            pass.set_vertex_buffer(0, self.quads.slice(..));
            pass.draw(0..4, 0..self.list.len() as u32);
        }
        let read = shot
            .filter(|_| self.config.usage.contains(wgpu::TextureUsages::COPY_SRC))
            .map(|p| (p, self.copy_out(&mut enc, &target.texture)));
        self.queue.submit([enc.finish()]);
        let result = read.map_or(Ok(()), |(path, buf)| self.save(path, &buf));
        self.queue.present(target);
        self.end_frame();
        result
    }

    fn skip(&mut self) -> io::Result<()> {
        self.end_frame();
        Ok(())
    }

    fn end_frame(&mut self) {
        self.list.clear();
        self.frame_no += 1;
        if self.frame_no % 600 == 0 {
            // Forget text that has not been shown for a while, such as old counters.
            let frame = self.frame_no;
            for m in self.lines.values_mut() {
                m.retain(|_, l| frame - l.used < 600);
            }
        }
    }

    fn copy_out(&self, enc: &mut wgpu::CommandEncoder, t: &wgpu::Texture) -> wgpu::Buffer {
        let row = (t.width() * 4).next_multiple_of(256);
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row) * u64::from(t.height()),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            t.size(),
        );
        buf
    }

    fn save(&self, path: &std::path::Path, buf: &wgpu::Buffer) -> io::Result<()> {
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(io::Error::other)?;
        let data = buf.slice(..).get_mapped_range().map_err(io::Error::other)?;
        let (w, h) = self.size;
        let row = (w * 4).next_multiple_of(256) as usize;
        let bgra = self.config.format == wgpu::TextureFormat::Bgra8Unorm;
        write_png(path, w, h, &data, row, bgra)
    }
}

fn texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        texture_binding_view_dimension: None,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    texture: &wgpu::Texture,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let view = texture.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

/// Saves 32-bit pixels as an opaque PNG.
pub fn write_png(
    path: &std::path::Path,
    w: u32,
    h: u32,
    data: &[u8],
    stride: usize,
    bgra: bool,
) -> io::Result<()> {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for row in data.chunks(stride).take(h as usize) {
        for p in row[..w as usize * 4].as_chunks::<4>().0 {
            rgb.extend(if bgra {
                [p[2], p[1], p[0]]
            } else {
                [p[0], p[1], p[2]]
            });
        }
    }
    let mut e = png::Encoder::new(io::BufWriter::new(std::fs::File::create(path)?), w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_compression(png::Compression::Fast);
    e.write_header()
        .and_then(|mut w| w.write_image_data(&rgb))
        .map_err(io::Error::other)
}

/// What all our windows share: the icon, and the name that links them to the menu entry.
pub fn window_attributes() -> winit::window::WindowAttributes {
    let icon = || {
        let file = std::io::Cursor::new(include_bytes!("../../../packaging/halcyon.png"));
        let mut reader = png::Decoder::new(file).read_info().ok()?;
        let mut rgba = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut rgba).ok()?;
        winit::window::Icon::from_rgba(rgba, info.width, info.height).ok()
    };
    let attrs = winit::window::Window::default_attributes().with_window_icon(icon());
    #[cfg(target_os = "linux")]
    let attrs = {
        use winit::platform::{wayland, x11};
        let attrs = wayland::WindowAttributesExtWayland::with_name(attrs, "halcyon", "halcyon");
        x11::WindowAttributesExtX11::with_name(attrs, "halcyon", "halcyon")
    };
    attrs
}

/// This PC's fonts, or our own when it has none.
fn fonts() -> FontSystem {
    let mut fonts = FontSystem::new();
    let db = fonts.db_mut();
    if cfg!(windows) {
        db.set_sans_serif_family("Segoe UI");
    }
    if db.is_empty() {
        db.load_font_data(include_bytes!("../assets/NotoSans-Regular.ttf").to_vec());
        db.set_sans_serif_family("Noto Sans");
    }
    fonts
}

#[cfg(test)]
mod tests {
    use super::unrotate;

    #[test]
    fn rotation_maps_corners() {
        let p = (0.1, 0.2);
        for (turns, want) in [
            (0, (0.1, 0.2)),
            (1, (0.2, 0.9)),
            (2, (0.9, 0.8)),
            (3, (0.8, 0.1)),
        ] {
            let got = unrotate(turns, p);
            assert!((got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6);
        }
    }
}

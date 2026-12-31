//! Renderer. The scene goes to an HDR texture as a background plus one instanced draw call,
//! then a mip chain makes the bloom and the last pass composes both on the screen.

use crate::game::{H, W};
use bytemuck::{Pod, Zeroable};
use std::sync::Arc;
use winit::window::Window;

const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const BLOOM_LEVELS: u32 = 6;

/// A rounded box, see `shape_fs` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Shape {
    pub pos: [f32; 2],
    pub half: [f32; 2],
    /// Cosine and sine of the rotation.
    pub turn: [f32; 2],
    pub radius: f32,
    /// Outline width, 0.0 for a filled shape.
    pub stroke: f32,
    /// Premultiplied linear color; may be brighter than 1.0.
    pub color: [f32; 4],
    /// Width of the glow around the shape, 0.0 for a sharp edge.
    pub soft: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct Globals {
    pub view: [f32; 4],
    pub fx: [f32; 4],
    pub tint: [f32; 4],
    pub misc: [f32; 4],
    pub shocks: [[f32; 4]; 4],
}

/// The renderer and the window it draws to.
pub struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
}

struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    shapes: wgpu::Buffer,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    background: wgpu::RenderPipeline,
    shape: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    compose: wgpu::RenderPipeline,
    targets: Targets,
}

/// Everything that depends on the window size.
struct Targets {
    scene: wgpu::TextureView,
    bloom: Vec<wgpu::TextureView>,
    /// `down[i]` reads what `bloom[i]` is made from, `up[i]` reads `bloom[i + 1]`.
    down: Vec<wgpu::BindGroup>,
    up: Vec<wgpu::BindGroup>,
    compose: wgpu::BindGroup,
}

impl Gfx {
    pub async fn new(window: Arc<Window>) -> Result<Self, Box<dyn std::error::Error>> {
        let desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        let instance = wgpu::util::new_instance_with_webgpu_detection(desc).await;
        let surface = instance.create_surface(window.clone())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await?;
        log::info!("{:?}", adapter.get_info());
        let usages = adapter.get_texture_format_features(HDR).allowed_usages;
        if !usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT) {
            return Err("this graphics device cannot render to HDR textures".into());
        }
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                // WebGL2 limits are enough on every backend.
                required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                    .using_resolution(adapter.limits()),
                ..Default::default()
            })
            .await?;

        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("the window surface is not supported")?;
        // The shader encodes sRGB itself, because browsers offer no sRGB canvas format.
        let formats = surface.get_capabilities(&adapter).formats;
        if let Some(plain) = formats.iter().find(|f| !f.has_srgb_suffix()) {
            config.format = *plain;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = 1;
        surface.configure(&device, &config);
        // Without the scope a shader that this device rejects is just a black screen.
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let renderer = Renderer::new(device, queue, config.format, (config.width, config.height));
        if let Some(error) = scope.pop().await {
            return Err(error.into());
        }
        Ok(Self { window, surface, config, renderer })
    }

    pub fn to_world(&self, x: f64, y: f64) -> (f32, f32) {
        let (w, h) = (self.config.width as f32, self.config.height as f32);
        let scale = self.renderer.scale();
        ((x as f32 - w / 2.0) / scale + W / 2.0, (y as f32 - h / 2.0) / scale + H / 2.0)
    }

    fn fit_window(&mut self) {
        let device = &self.renderer.device;
        let limit = device.limits().max_texture_dimension_2d;
        let size = self.window.inner_size();
        let (w, h) = (size.width.clamp(1, limit), size.height.clamp(1, limit));
        if (w, h) != (self.config.width, self.config.height) {
            (self.config.width, self.config.height) = (w, h);
            self.surface.configure(device, &self.config);
            self.renderer.resize((w, h));
        }
    }

    /// Returns false when nothing was shown, for example in a minimized window.
    pub fn render(&mut self, globals: Globals, shapes: &[Shape]) -> bool {
        self.fit_window();
        use wgpu::CurrentSurfaceTexture as Current;
        let frame = match self.surface.get_current_texture() {
            Current::Success(frame) | Current::Suboptimal(frame) => frame,
            Current::Outdated | Current::Lost => {
                self.surface.configure(&self.renderer.device, &self.config);
                return false;
            }
            Current::Timeout | Current::Occluded | Current::Validation => return false,
        };
        let screen = frame.texture.create_view(&Default::default());
        self.renderer.draw(&screen, globals, shapes);
        self.window.pre_present_notify();
        self.renderer.queue.present(frame);
        true
    }
}

impl Renderer {
    fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> Self {
        let module = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[entry(
                0,
                wgpu::ShaderStages::VERTEX_FRAGMENT,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )],
        });
        let texture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("textures"),
            entries: &[
                entry(0, wgpu::ShaderStages::FRAGMENT, texture),
                entry(1, wgpu::ShaderStages::FRAGMENT, sampler),
                entry(2, wgpu::ShaderStages::FRAGMENT, texture),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&globals_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let pipeline = |vertex: &str, fragment: &str, format, blend, buffers: &[_], topology| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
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
        let list = wgpu::PrimitiveTopology::TriangleList;
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let add = Some(wgpu::BlendState { color: add, alpha: add });
        let shape_buffer = wgpu::VertexBufferLayout {
            array_stride: size_of::<Shape>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32
            ],
        };
        let background = pipeline("full", "background", HDR, None, &[], list);
        let shape = pipeline(
            "shape_vs",
            "shape_fs",
            HDR,
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            &[Some(shape_buffer)],
            wgpu::PrimitiveTopology::TriangleStrip,
        );
        let down = pipeline("full", "down", HDR, None, &[], list);
        let up = pipeline("full", "up", HDR, add, &[], list);
        let compose = pipeline("full", "compose", format, None, &[], list);

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shapes = shape_storage(&device, 8192);
        let targets = Targets::new(&device, &texture_layout, &sampler, size);
        Self {
            device,
            queue,
            format,
            size,
            globals,
            globals_group,
            shapes,
            texture_layout,
            sampler,
            background,
            shape,
            down,
            up,
            compose,
            targets,
        }
    }

    /// Pixels per world unit: the whole field always fits in the window.
    fn scale(&self) -> f32 {
        (self.size.0 as f32 / W).min(self.size.1 as f32 / H)
    }

    fn resize(&mut self, size: (u32, u32)) {
        self.size = size;
        self.targets = Targets::new(&self.device, &self.texture_layout, &self.sampler, size);
    }

    fn draw(&mut self, screen: &wgpu::TextureView, mut globals: Globals, shapes: &[Shape]) {
        globals.view[0] = self.size.0 as f32;
        globals.view[1] = self.size.1 as f32;
        globals.view[2] = self.scale();
        globals.misc[0] = self.format.has_srgb_suffix() as u8 as f32;
        self.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        let bytes: &[u8] = bytemuck::cast_slice(shapes);
        if bytes.len() as u64 > self.shapes.size() {
            self.shapes = shape_storage(&self.device, shapes.len().next_power_of_two());
        }
        self.queue.write_buffer(&self.shapes, 0, bytes);

        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut pass = |target: &wgpu::TextureView, load, draw: &dyn Fn(&mut wgpu::RenderPass)| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, &self.globals_group, &[]);
            draw(&mut pass);
        };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::BLACK);
        let t = &self.targets;
        pass(&t.scene, clear, &|pass| {
            // Neither pipeline reads textures, but their shared layout expects the group,
            // and it must not contain the scene that is being drawn.
            pass.set_bind_group(1, &t.up[0], &[]);
            pass.set_pipeline(&self.background);
            pass.draw(0..3, 0..1);
            pass.set_pipeline(&self.shape);
            pass.set_vertex_buffer(0, self.shapes.slice(..));
            pass.draw(0..4, 0..shapes.len() as u32);
        });
        let full = |pipeline, group| {
            move |pass: &mut wgpu::RenderPass| {
                pass.set_bind_group(1, group, &[]);
                pass.set_pipeline(pipeline);
                pass.draw(0..3, 0..1);
            }
        };
        for (target, group) in t.bloom.iter().zip(&t.down) {
            pass(target, clear, &full(&self.down, group));
        }
        for (target, group) in t.bloom.iter().zip(&t.up).rev() {
            pass(target, wgpu::LoadOp::Load, &full(&self.up, group));
        }
        pass(screen, clear, &full(&self.compose, &t.compose));

        self.queue.submit([encoder.finish()]);
    }
}

fn shape_storage(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shapes"),
        size: (count * size_of::<Shape>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        (width, height): (u32, u32),
    ) -> Self {
        // Each level is its own texture: WebGL2 cannot read one mip while writing another.
        let texture = |level: u32| {
            let size = wgpu::Extent3d {
                width: (width >> level).max(1),
                height: (height >> level).max(1),
                depth_or_array_layers: 1,
            };
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("hdr"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: HDR,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        let group = |a: &wgpu::TextureView, b: &wgpu::TextureView| {
            use wgpu::BindingResource::{Sampler, TextureView};
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: TextureView(a) },
                    wgpu::BindGroupEntry { binding: 1, resource: Sampler(sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: TextureView(b) },
                ],
            })
        };
        let scene = texture(0);
        let bloom: Vec<_> = (1..=BLOOM_LEVELS).map(texture).collect();
        let down = std::iter::once(&scene).chain(&bloom).map(|v| group(v, v)).collect();
        let up = bloom[1..].iter().map(|v| group(v, v)).collect();
        let compose = group(&scene, &bloom[0]);
        Self { scene, bloom, down, up, compose }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{Difficulty, Game};
    use crate::scene::{self, Canvas, Fx};
    use std::time::Instant;

    /// Draws without a window: saves pictures and measures the frame time.
    /// `cargo test --release -- --ignored --nocapture pictures`, files go to `target/`.
    #[test]
    #[ignore = "needs a graphics device"]
    fn pictures() {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        let adapter = pollster::block_on(instance.request_adapter(&options)).unwrap();
        println!("{}", adapter.get_info().name);
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let (w, h) = (1920, 1080);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let screen = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = screen.create_view(&Default::default());
        let mut renderer = Renderer::new(device, queue, format, (w, h));

        // Seconds into an automatic game, and the wave it starts from.
        for (name, wave, seconds) in
            [("arrival", 1, 1.0), ("wave1", 1, 9.0), ("wave4", 4, 13.0), ("boss", 5, 7.0)]
        {
            let mut game = Game::at_wave(3, Difficulty::Normal, wave);
            let mut fx = Fx::new(true);
            let mut canvas = Canvas::default();
            let (mut cpu, mut frames) = (0.0, 0);
            let mut globals = Globals::default();
            while (frames as f32) < seconds * 60.0 {
                let start = Instant::now();
                game.update(1.0 / 60.0, game.autopilot());
                for event in std::mem::take(&mut game.events) {
                    fx.on_event(&event, &game);
                }
                fx.update(1.0 / 60.0, &game);
                let time = 40.0 + frames as f32 / 60.0;
                canvas.shapes.clear();
                scene::draw_field(&mut canvas, &game, &fx, time);
                scene::draw_hud(&mut canvas, &game, &fx, 0);
                globals = fx.globals(time, 0.3, game.x);
                cpu += start.elapsed().as_secs_f32();
                frames += 1;
            }
            let wait = || renderer.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            wait();
            let start = Instant::now();
            for _ in 0..200 {
                renderer.draw(&view, globals, &canvas.shapes);
            }
            renderer.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let gpu = start.elapsed().as_secs_f32() / 200.0;
            println!(
                "{name}: game {:.3} ms, render {:.3} ms, {} shapes",
                cpu / frames as f32 * 1e3,
                gpu * 1e3,
                canvas.shapes.len()
            );

            let buffer = renderer.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (w * h * 4) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = renderer.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                screen.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * 4),
                        rows_per_image: None,
                    },
                },
                screen.size(),
            );
            renderer.queue.submit([encoder.finish()]);
            buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
            renderer.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let pixels = buffer.slice(..).get_mapped_range().unwrap();
            let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
            ppm.extend(pixels.chunks(4).flat_map(|p| &p[..3]));
            std::fs::write(format!("target/{name}.ppm"), ppm).unwrap();
            let light = pixels.iter().map(|&p| p as u64).sum::<u64>() / pixels.len() as u64;
            assert!((66..200).contains(&light), "{name}: average level {light}");
        }
    }

    #[test]
    fn shader_is_valid() {
        let module = naga::front::wgsl::parse_str(include_str!("shader.wgsl"))
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(include_str!("shader.wgsl"))));
        naga::valid::Validator::new(Default::default(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap();
    }
}

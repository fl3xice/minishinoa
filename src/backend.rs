use std::{
    future::Future,
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    thread::{self, Thread},
};

use fontdue::Font;
use tiny_skia::{
    FillRule, FilterQuality, IntSize, Paint, PathBuilder, Pixmap, PixmapPaint, Transform,
};
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, GetWindowRect, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOCOPYBITS, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
        WS_CLIPSIBLINGS, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_WINDOWEDGE, WS_POPUP,
        WS_SYSMENU, WS_VISIBLE,
    },
};
use winit::{
    dpi::{PhysicalPosition, Position},
    event_loop::ActiveEventLoop,
    window::Window,
};

use crate::{PROGRESS_BAR_FILLED_COLOR, PROGRESS_BAR_NOT_FILLED_COLOR, rgba};

const BLIT_SHADER: &str = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let uv = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@group(0) @binding(0) var t_canvas: texture_2d<f32>;
@group(0) @binding(1) var s_canvas: sampler;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dx = dpdx(in.uv) * 0.25;
    let dy = dpdy(in.uv) * 0.25;
    return (
        textureSample(t_canvas, s_canvas, in.uv - dx - dy) +
        textureSample(t_canvas, s_canvas, in.uv + dx - dy) +
        textureSample(t_canvas, s_canvas, in.uv - dx + dy) +
        textureSample(t_canvas, s_canvas, in.uv + dx + dy)
    ) * 0.25;
}
"#;

/// Minimal single-threaded executor to resolve `wgpu` initialization futures without external crates.
fn block_on<F: Future>(fut: F) -> F::Output {
    struct ThreadWaker(Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = pin!(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(res) => return res,
            Poll::Pending => thread::park(),
        }
    }
}

/// Strips standard Win32 frame/caption styles (`WS_CAPTION`, `WS_BORDER`, `WS_EX_WINDOWEDGE`)
/// and switches the window to `WS_POPUP` so DWM does not draw an opaque white backdrop.
pub fn make_popup_borderless(window: &Window) {
    if let Ok(handle) = wgpu::rwh::HasWindowHandle::window_handle(window)
        && let wgpu::rwh::RawWindowHandle::Win32(win32) = handle.as_raw()
    {
        let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
        unsafe {
            let style = (WS_POPUP | WS_VISIBLE | WS_CLIPSIBLINGS | WS_SYSMENU).0 as isize;
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE)
                & !((WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE | WS_EX_DLGMODALFRAME).0 as isize);

            SetWindowLongPtrW(hwnd, GWL_STYLE, style);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// Returns the current physical screen center `(x, y)` of the window.
pub fn get_window_center(window: &Window) -> Option<(f64, f64)> {
    if let Ok(handle) = wgpu::rwh::HasWindowHandle::window_handle(window)
        && let wgpu::rwh::RawWindowHandle::Win32(win32) = handle.as_raw()
    {
        let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
            return Some((
                (rect.left + rect.right) as f64 * 0.5,
                (rect.top + rect.bottom) as f64 * 0.5,
            ));
        }
    }
    None
}

/// Atomically updates both window position and size in a single Win32 `SetWindowPos` call.
pub fn set_window_bounds(window: &Window, x: i32, y: i32, w: i32, h: i32) {
    if let Ok(handle) = wgpu::rwh::HasWindowHandle::window_handle(window)
        && let wgpu::rwh::RawWindowHandle::Win32(win32) = handle.as_raw()
    {
        let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
            );
        }
    }
}

/// Calculates the physical position required to center a logical `(width, height)` window on the primary monitor.
pub fn get_centered_position(event_loop: &ActiveEventLoop, width: u32, height: u32) -> Position {
    Position::Physical(
        event_loop
            .primary_monitor()
            .map(|monitor| {
                let monitor_position = monitor.position();
                let monitor_size = monitor.size();
                let scale = monitor.scale_factor();
                PhysicalPosition::new(
                    monitor_position.x
                        + ((monitor_size.width as f64 - width as f64 * scale) / 2.0) as i32,
                    monitor_position.y
                        + ((monitor_size.height as f64 - height as f64 * scale) / 2.0) as i32,
                )
            })
            .unwrap_or_else(|| PhysicalPosition::new(0, 0)),
    )
}

/// Builds a rounded rectangle vector path for `tiny-skia`.
pub fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

const MEMORY_COLUMNS: u32 = 26;
const MEMORY_ROWS: u32 = 9;
const MEMORY_CIRCLES: u32 = MEMORY_COLUMNS * MEMORY_ROWS;
const MEMORY_CIRCLE_RADIUS: f32 = 1.4;
const MEMORY_GRID_WIDTH: f32 = 142.4;
pub const MEMORY_GRID_HEIGHT: f32 = 41.6;

pub fn filled_memory_circles(total: u64, available: u64) -> u32 {
    let used = total.saturating_sub(available);
    // Divide by the capacity of one circle without rounding it to whole bytes.
    (u128::from(used) * u128::from(MEMORY_CIRCLES))
        .checked_div(u128::from(total))
        .unwrap_or(0) as u32
}

pub fn memory_progress_bar(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    scale: f32,
    previous_filled: u32,
    filled: u32,
    progress: f32,
) {
    let diameter = 2.0 * MEMORY_CIRCLE_RADIUS;
    let column_step = (MEMORY_GRID_WIDTH - diameter) / (MEMORY_COLUMNS - 1) as f32;
    let row_step = (MEMORY_GRID_HEIGHT - diameter) / (MEMORY_ROWS - 1) as f32;
    let mut used = PathBuilder::new();
    let mut available = PathBuilder::new();
    let mut changing = PathBuilder::new();
    let stable_filled = previous_filled.min(filled);
    let stable_available = previous_filled.max(filled);

    for index in 0..MEMORY_CIRCLES {
        let column = index / MEMORY_ROWS;
        let row = index % MEMORY_ROWS;
        let path = if index < stable_filled {
            &mut used
        } else if index >= stable_available {
            &mut available
        } else {
            &mut changing
        };
        path.push_circle(
            x + MEMORY_CIRCLE_RADIUS + column as f32 * column_step,
            y + MEMORY_CIRCLE_RADIUS + row as f32 * row_step,
            MEMORY_CIRCLE_RADIUS,
        );
    }

    let transform = Transform::from_scale(scale, scale);
    let mut paint = Paint::default();
    paint.anti_alias = true;

    let fill = if filled >= previous_filled {
        progress
    } else {
        1.0 - progress
    };
    let empty_color = PROGRESS_BAR_NOT_FILLED_COLOR.to_color_u8();
    let filled_color = PROGRESS_BAR_FILLED_COLOR.to_color_u8();
    let mix = |empty: u8, full: u8| {
        (f32::from(empty) + (f32::from(full) - f32::from(empty)) * fill).round() as u8
    };
    let transition_color = rgba(
        mix(empty_color.red(), filled_color.red()),
        mix(empty_color.green(), filled_color.green()),
        mix(empty_color.blue(), filled_color.blue()),
        255,
    );
    for (circles, color) in [
        (used, PROGRESS_BAR_FILLED_COLOR),
        (available, PROGRESS_BAR_NOT_FILLED_COLOR),
        (changing, transition_color),
    ] {
        if let Some(path) = circles.finish() {
            paint.set_color(color);
            pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
        }
    }
}

pub fn draw_text_line(
    canvas: &mut Pixmap,
    font: &Font,
    text: &str,
    x: f32,
    y: f32,
    font_size: f32,
    scale: f32,
    color: [u8; 4],
) -> f32 {
    let pixel_size = font_size * scale;
    let mut pen_x = x * scale;
    let baseline_y = y * scale;

    let mut chars = text.chars().peekable();
    let mut paint = PixmapPaint::default();
    paint.quality = FilterQuality::Nearest;

    while let Some(character) = chars.next() {
        let (metrics, bitmap) = font.rasterize(character, pixel_size);

        if metrics.width > 0 && metrics.height > 0 {
            let mut rgba = Vec::with_capacity(bitmap.len() * 4);

            for coverage in bitmap {
                let alpha = ((u16::from(coverage) * u16::from(color[3]) + 127) / 255) as u8;

                let premultiply =
                    |channel: u8| ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8;

                rgba.extend_from_slice(&[
                    premultiply(color[0]),
                    premultiply(color[1]),
                    premultiply(color[2]),
                    alpha,
                ]);
            }

            let glyph = Pixmap::from_vec(
                rgba,
                IntSize::from_wh(metrics.width as u32, metrics.height as u32).unwrap(),
            )
            .unwrap();

            let glyph_x = (pen_x + metrics.xmin as f32).round() as i32;
            let glyph_y = (baseline_y - metrics.height as f32 - metrics.ymin as f32).round() as i32;

            canvas.draw_pixmap(
                glyph_x,
                glyph_y,
                glyph.as_ref(),
                &paint,
                Transform::identity(),
                None,
            );
        }

        pen_x += metrics.advance_width;

        if let Some(&next_character) = chars.peek() {
            pen_x += font
                .horizontal_kern(character, next_character, pixel_size)
                .unwrap_or(0.0);
        }
    }

    pen_x / scale
}

pub struct Gpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    canvas_texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl Gpu {
    pub fn new(window: Arc<Window>, max_width: u32, max_height: u32) -> Self {
        let max_width = max_width.max(2);
        let max_height = max_height.max(2);

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            backend_options: wgpu::BackendOptions {
                dx12: wgpu::Dx12BackendOptions {
                    presentation_system: wgpu::Dx12SwapchainKind::DxgiFromVisual,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });

        let surface = instance.create_surface(window).unwrap();
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .unwrap();

        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();

        let mut config = surface
            .get_default_config(&adapter, max_width, max_height)
            .unwrap();
        config.format = wgpu::TextureFormat::Rgba8Unorm;
        config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
        config.present_mode = wgpu::PresentMode::AutoNoVsync;
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blit_shader"),
            source: wgpu::ShaderSource::Wgsl(BLIT_SHADER.into()),
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("blit_pipeline"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let (canvas_texture, bind_group) =
            Self::create_canvas_resources(&device, &pipeline, max_width, max_height);

        Self {
            surface,
            device,
            queue,
            config,
            canvas_texture,
            bind_group,
            pipeline,
        }
    }

    fn create_canvas_resources(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        width: u32,
        height: u32,
    ) -> (wgpu::Texture, wgpu::BindGroup) {
        let canvas_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tiny_skia_canvas"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });

        let view = canvas_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("canvas_bind_group"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        (canvas_texture, bind_group)
    }

    pub fn resize_max_canvas(&mut self, max_width: u32, max_height: u32) {
        let max_width = max_width.max(2);
        let max_height = max_height.max(2);
        if self.config.width == max_width && self.config.height == max_height {
            return;
        }
        self.config.width = max_width;
        self.config.height = max_height;
        self.surface.configure(&self.device, &self.config);
        let (tex, bg) =
            Self::create_canvas_resources(&self.device, &self.pipeline, max_width, max_height);
        self.canvas_texture = tex;
        self.bind_group = bg;
    }

    pub fn upload_pixmap(&self, pixmap: &Pixmap) {
        self.queue.write_texture(
            self.canvas_texture.as_image_copy(),
            pixmap.data(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * pixmap.width()),
                rows_per_image: Some(pixmap.height()),
            },
            self.canvas_texture.size(),
        );
    }

    pub fn present_scaled(&self, view_w: u32, view_h: u32) {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            _ => return,
        };

        let vp_w = view_w.clamp(1, self.config.width) as f32;
        let vp_h = view_h.clamp(1, self.config.height) as f32;

        let target_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });

        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("zoom_blit_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            rpass.set_viewport(0.0, 0.0, vp_w, vp_h, 0.0, 1.0);
            rpass.set_pipeline(&self.pipeline);
            rpass.set_bind_group(0, &self.bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }

        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
    }
}

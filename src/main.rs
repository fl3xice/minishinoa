#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_os = "windows"))]
compile_error!("This application supports Windows only.");

mod backend;
mod win_info;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use tiny_skia::{Color, FillRule, Paint, Pixmap, PixmapPaint, Rect, Stroke, Transform};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    platform::windows::{CornerPreference, WindowAttributesExtWindows},
    window::{Window, WindowId, WindowLevel},
};

use fontdue::{Font, FontSettings};

use crate::{
    backend::{
        Gpu, get_centered_position, get_window_center, make_popup_borderless, rounded_rect_path,
        set_window_bounds,
    },
    win_info::{CpuSampler, CpuUsage, GetInfo},
};

const APPLICATION_WIDTH: u32 = 480;
const APPLICATION_HEIGHT: u32 = 300;
const MIN_ZOOM: f64 = 0.5;
const MAX_ZOOM: f64 = 2.5;
const WHEEL_DELTA_MICROSOFT_STD: f64 = 120.0;
const LOGO_SCALE: f32 = 0.21;
const LOGO_MARGIN: f32 = 4.0;
const MEMORY_REFRESH_INTERVAL: Duration = Duration::from_millis(250);
const CPU_PAGE_INTERVAL: Duration = Duration::from_secs(4);
const CPU_TRANSITION_DURATION: Duration = Duration::from_millis(220);
const CPU_COLUMNS: usize = 4;
const CPU_PROCESSORS_PER_PAGE: usize = CPU_COLUMNS * 7;
const MEMORY_TRANSITION_DURATION: Duration = Duration::from_millis(180);
const METER_FRAME_INTERVAL: Duration = Duration::from_millis(16);
const BYTES_PER_GIGABYTE: f64 = (1_024 as u32).pow(3) as f64;
const PROGRESS_BAR_NOT_FILLED_COLOR: Color = rgba(23, 23, 23, 255);
const MEMORY_VALUE_RGBA: [u8; 4] = [126, 254, 67, 255];
const PROGRESS_BAR_FILLED_COLOR: Color = {
    let [r, g, b, a] = MEMORY_VALUE_RGBA;
    rgba(r, g, b, a)
};

/// Utility function for constant color values
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    unsafe {
        Color::from_rgba_unchecked(
            r as f32 / 255.0,
            g as f32 / 255.0,
            b as f32 / 255.0,
            a as f32 / 255.0,
        )
    }
}

static MINISHINOA_OPENED_EYES_PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/minishinoa.png"
));

static MINISHINOA_HALF_OPENED_EYES_PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/minishinoa_half_closed.png"
));

static MINISHINOA_CLOSED_EYES_PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/minishinoa_closed.png"
));

static MINISHINOA_SMILING_PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/minishinoa_smiling.png"
));

/// TTF Font import
static UI_FONT: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/UnicaOne-Regular.ttf"
));

const BLINK_DELAYS: [Duration; 4] = [
    Duration::from_millis(3_800),
    Duration::from_millis(5_200),
    Duration::from_millis(4_400),
    Duration::from_millis(6_100),
];
const BLINK_FRAME_DURATION: Duration = Duration::from_millis(75);

#[derive(Clone, Copy)]
enum BlinkState {
    Open { next_at: Instant },
    HalfClosed { until: Instant },
    Closed { until: Instant },
    Opening { until: Instant },
}

pub struct App {
    window: Option<Arc<Window>>,
    gpu: Option<Gpu>,
    pixmap: Option<Pixmap>,
    logo_open: Pixmap,
    logo_half_closed: Pixmap,
    logo_closed: Pixmap,
    logo_smiling: Pixmap,
    blink_state: BlinkState,
    blink_delay_index: usize,
    hovered: bool,
    zoom: f64,
    target_zoom: f64,
    zoom_center: Option<(f64, f64)>,
    last_tick: Instant,
    animating_zoom: bool,
    filled_memory_circles: u32,
    memory_transition: Option<(u32, Instant)>,
    memory_value: String,
    next_memory_refresh: Instant,
    font: Font,
    info: GetInfo,
    cpu_sampler: Option<CpuSampler>,
    cpu_usage: CpuUsage,
    cpu_transition: Option<(Vec<Option<u8>>, Instant)>,
    cpu_page: usize,
    cpu_page_started: Instant,
}

impl Default for App {
    fn default() -> Self {
        let now = Instant::now();

        Self {
            window: None,
            gpu: None,
            pixmap: None,
            logo_open: Pixmap::decode_png(MINISHINOA_OPENED_EYES_PNG)
                .expect("Failed to decode LOGO_PNG"),
            logo_half_closed: Pixmap::decode_png(MINISHINOA_HALF_OPENED_EYES_PNG)
                .expect("Failed to decode HALF_CLOSED_EYES_PNG"),
            logo_closed: Pixmap::decode_png(MINISHINOA_CLOSED_EYES_PNG)
                .expect("Failed to decode CLOSED_EYES_PNG"),
            logo_smiling: Pixmap::decode_png(MINISHINOA_SMILING_PNG)
                .expect("Failed to decode SMILING_PNG"),
            blink_state: BlinkState::Open {
                next_at: now + BLINK_DELAYS[0],
            },
            blink_delay_index: 1,
            hovered: false,
            zoom: 1.0,
            target_zoom: 1.0,
            zoom_center: None,
            last_tick: Instant::now(),
            animating_zoom: false,
            filled_memory_circles: 0,
            memory_transition: None,
            memory_value: String::new(),
            next_memory_refresh: now,
            font: Font::from_bytes(UI_FONT, FontSettings::default())
                .expect("Failed to decode font"),
            info: GetInfo::new(),
            cpu_sampler: CpuSampler::new(),
            cpu_usage: CpuUsage::default(),
            cpu_transition: None,
            cpu_page: 0,
            cpu_page_started: now,
        }
    }
}

impl App {
    fn draw(&mut self, scale: f32) {
        let Some(pixmap) = &mut self.pixmap else {
            return;
        };

        let logo = match self.blink_state {
            BlinkState::Open { .. } if self.hovered => &self.logo_smiling,
            BlinkState::Open { .. } => &self.logo_open,
            BlinkState::HalfClosed { .. } | BlinkState::Opening { .. } => &self.logo_half_closed,
            BlinkState::Closed { .. } => &self.logo_closed,
        };

        pixmap.fill(Color::TRANSPARENT);
        let transform = Transform::from_scale(scale, scale);

        let mut bg_paint = Paint::default();

        bg_paint.set_color_rgba8(15, 15, 15, 204);
        bg_paint.anti_alias = true;

        if let Some(bg_path) = rounded_rect_path(
            4.0,
            4.0,
            APPLICATION_WIDTH as f32 - 8.0,
            APPLICATION_HEIGHT as f32 - 8.0,
            14.0,
        ) {
            pixmap.fill_path(&bg_path, &bg_paint, FillRule::Winding, transform, None);
        }

        let panel_x = 14.0;
        let panel_y = 14.0;
        let panel_padding = 8.0;
        let memory_x = panel_x + panel_padding;
        let memory_label_y = panel_y + panel_padding + 13.0;
        let memory_grid_y = memory_label_y + 8.0;
        let panel_height = memory_grid_y - panel_y + backend::MEMORY_GRID_HEIGHT + panel_padding;
        if let Some(panel_path) = rounded_rect_path(panel_x, panel_y, 196.0, panel_height, 8.0) {
            let mut paint = Paint::default();
            paint.anti_alias = true;
            paint.set_color_rgba8(15, 15, 15, 255);
            pixmap.fill_path(&panel_path, &paint, FillRule::Winding, transform, None);

            paint.set_color(PROGRESS_BAR_FILLED_COLOR);
            let stroke = Stroke {
                width: 1.0,
                ..Stroke::default()
            };
            pixmap.stroke_path(&panel_path, &paint, &stroke, transform, None);
        }

        let memory_value_x = backend::draw_text_line(
            pixmap,
            &self.font,
            "Memory Usage",
            memory_x,
            memory_label_y,
            13.0,
            scale,
            [255, 255, 255, 255],
        );
        backend::draw_text_line(
            pixmap,
            &self.font,
            &self.memory_value,
            memory_value_x + 6.0,
            memory_label_y,
            13.0,
            scale,
            MEMORY_VALUE_RGBA,
        );
        let (previous_filled, progress) = self.memory_transition.map_or(
            (self.filled_memory_circles, 1.0),
            |(previous_filled, started)| {
                let progress =
                    started.elapsed().as_secs_f32() / MEMORY_TRANSITION_DURATION.as_secs_f32();
                (previous_filled, progress.min(1.0))
            },
        );
        backend::memory_progress_bar(
            pixmap,
            memory_x,
            memory_grid_y,
            scale,
            previous_filled,
            self.filled_memory_circles,
            progress,
        );

        let cpu_y = panel_y + panel_height + panel_padding;
        let page_start = self.cpu_page * CPU_PROCESSORS_PER_PAGE;
        let processors = self
            .cpu_usage
            .logical_processors
            .get(page_start..)
            .unwrap_or_default();
        let visible = &processors[..processors.len().min(CPU_PROCESSORS_PER_PAGE)];
        let rows = visible.len().div_ceil(CPU_COLUMNS);
        let cpu_grid_baseline = cpu_y + 43.0;
        let cpu_height = cpu_grid_baseline - cpu_y - 2.0 + rows.max(1) as f32 * 19.0;
        if let Some(panel_path) = rounded_rect_path(panel_x, cpu_y, 196.0, cpu_height, 8.0) {
            let mut paint = Paint::default();
            paint.anti_alias = true;
            paint.set_color_rgba8(15, 15, 15, 255);
            pixmap.fill_path(&panel_path, &paint, FillRule::Winding, transform, None);

            paint.set_color(PROGRESS_BAR_FILLED_COLOR);
            let stroke = Stroke {
                width: 1.0,
                ..Stroke::default()
            };
            pixmap.stroke_path(&panel_path, &paint, &stroke, transform, None);
        }

        let cpu_label_end = backend::draw_text_line(
            pixmap,
            &self.font,
            "CPU Usage",
            panel_x + panel_padding,
            cpu_y + 19.0,
            13.0,
            scale,
            [255, 255, 255, 255],
        );
        let total = self
            .cpu_usage
            .total
            .map_or_else(|| "--%".into(), |value| format!("{value}%"));
        backend::draw_text_line(
            pixmap,
            &self.font,
            &total,
            cpu_label_end + 6.0,
            cpu_y + 19.0,
            13.0,
            scale,
            MEMORY_VALUE_RGBA,
        );
        let page_count = self
            .cpu_usage
            .logical_processors
            .len()
            .div_ceil(CPU_PROCESSORS_PER_PAGE);
        let detail = if page_count > 1 {
            format!(
                "{}  {}/{}",
                self.info.architecture,
                self.cpu_page + 1,
                page_count
            )
        } else {
            self.info.architecture.to_string()
        };
        backend::draw_text_line(
            pixmap,
            &self.font,
            &detail,
            panel_x + panel_padding,
            cpu_y + 30.0,
            10.0,
            scale,
            [255, 255, 255, 255],
        );

        let cpu_transition = self.cpu_transition.as_ref().map(|(previous, started)| {
            let progress =
                (started.elapsed().as_secs_f32() / CPU_TRANSITION_DURATION.as_secs_f32()).min(1.0);
            (previous, progress * progress * (3.0 - 2.0 * progress))
        });
        let mut meter_paint = Paint::default();
        meter_paint.anti_alias = true;
        for (index, usage) in visible.iter().enumerate() {
            let x = panel_x + panel_padding + (index % CPU_COLUMNS) as f32 * 45.0;
            let y = cpu_grid_baseline + (index / CPU_COLUMNS) as f32 * 19.0;
            let number = page_start + index + 1;
            let text = usage.map_or_else(
                || format!("{number}  --%"),
                |value| format!("{number}  {value}%"),
            );
            backend::draw_text_line(
                pixmap,
                &self.font,
                &text,
                x,
                y,
                10.0,
                scale,
                [255, 255, 255, 255],
            );
            meter_paint.set_color_rgba8(68, 61, 48, 255);
            if let Some(track) = Rect::from_xywh(x, y + 3.0, 39.0, 2.0) {
                pixmap.fill_rect(track, &meter_paint, transform, None);
            }
            meter_paint.set_color(PROGRESS_BAR_FILLED_COLOR);
            let target = f32::from(usage.unwrap_or(0));
            let animated = cpu_transition.map_or(target, |(previous, progress)| {
                let start = previous
                    .get(page_start + index)
                    .copied()
                    .flatten()
                    .map_or(target, f32::from);
                start + (target - start) * progress
            });
            if let Some(fill) = Rect::from_xywh(x, y + 3.0, 0.39 * animated, 2.0) {
                pixmap.fill_rect(fill, &meter_paint, transform, None);
            }
        }

        backend::draw_text_line(
            pixmap,
            &self.font,
            "ESC • Close overlay",
            14.0,
            APPLICATION_HEIGHT as f32 - 14.0,
            13.0,
            scale,
            [255, 255, 255, 255],
        );

        let mut paint = PixmapPaint::default();
        paint.quality = tiny_skia::FilterQuality::Bilinear;

        let logo_width = logo.width() as f32 * LOGO_SCALE;
        let logo_height = logo.height() as f32 * LOGO_SCALE;

        let x = APPLICATION_WIDTH as f32 - logo_width - LOGO_MARGIN;
        let y = APPLICATION_HEIGHT as f32 - logo_height - LOGO_MARGIN;

        let logo_transform = Transform::from_scale(LOGO_SCALE, LOGO_SCALE)
            .post_translate(x, y)
            .post_scale(scale, scale);

        pixmap.draw_pixmap(0, 0, logo.as_ref(), &paint, logo_transform, None);
    }

    fn refresh_memory(&mut self, now: Instant) -> bool {
        self.next_memory_refresh = now + MEMORY_REFRESH_INTERVAL;
        let Some((total, available)) = win_info::physical_memory() else {
            return false;
        };
        let filled = backend::filled_memory_circles(total, available);
        let used_gb = total.saturating_sub(available) as f64 / BYTES_PER_GIGABYTE;
        let total_gb = total as f64 / BYTES_PER_GIGABYTE;
        let value = format!("{used_gb:.2} / {total_gb:.2} GB");
        let changed = filled != self.filled_memory_circles || value != self.memory_value;
        if filled != self.filled_memory_circles && !self.memory_value.is_empty() {
            self.memory_transition = Some((self.filled_memory_circles, now));
        }
        self.filled_memory_circles = filled;
        self.memory_value = value;
        changed
    }

    fn refresh_cpu(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if let Some(mut usage) = self.cpu_sampler.as_ref().and_then(CpuSampler::sample) {
            usage.total = usage.total.or(self.cpu_usage.total);
            if usage.logical_processors.len() == self.cpu_usage.logical_processors.len() {
                for (value, previous) in usage
                    .logical_processors
                    .iter_mut()
                    .zip(&self.cpu_usage.logical_processors)
                {
                    *value = value.or(*previous);
                }
            }
            changed = usage != self.cpu_usage;
            if usage.logical_processors != self.cpu_usage.logical_processors
                && usage.logical_processors.len() == self.cpu_usage.logical_processors.len()
            {
                let previous = std::mem::take(&mut self.cpu_usage.logical_processors);
                self.cpu_transition = Some((previous, now));
            }
            self.cpu_usage = usage;
        }
        let page_count = self
            .cpu_usage
            .logical_processors
            .len()
            .div_ceil(CPU_PROCESSORS_PER_PAGE);
        if self.cpu_page >= page_count.max(1) {
            self.cpu_page = 0;
            self.cpu_page_started = now;
            changed = true;
        } else if page_count > 1 && now.duration_since(self.cpu_page_started) >= CPU_PAGE_INTERVAL {
            self.cpu_page = (self.cpu_page + 1) % page_count;
            self.cpu_page_started = now;
            changed = true;
        }
        changed
    }

    fn blink_deadline(&self) -> Instant {
        match self.blink_state {
            BlinkState::Open { next_at }
            | BlinkState::HalfClosed { until: next_at }
            | BlinkState::Closed { until: next_at }
            | BlinkState::Opening { until: next_at } => next_at,
        }
    }

    fn advance_blink(&mut self, now: Instant) -> bool {
        let next_state = match self.blink_state {
            BlinkState::Open { next_at } if now >= next_at => Some(BlinkState::HalfClosed {
                until: now + BLINK_FRAME_DURATION,
            }),
            BlinkState::HalfClosed { until } if now >= until => Some(BlinkState::Closed {
                until: now + BLINK_FRAME_DURATION,
            }),
            BlinkState::Closed { until } if now >= until => Some(BlinkState::Opening {
                until: now + BLINK_FRAME_DURATION,
            }),
            BlinkState::Opening { until } if now >= until => {
                let delay = BLINK_DELAYS[self.blink_delay_index];
                self.blink_delay_index = (self.blink_delay_index + 1) % BLINK_DELAYS.len();
                Some(BlinkState::Open {
                    next_at: now + delay,
                })
            }
            _ => None,
        };

        let Some(next_state) = next_state else {
            return false;
        };

        self.blink_state = next_state;
        true
    }

    fn update_hover(&mut self, position_x: f64, position_y: f64) -> bool {
        let Some(window) = &self.window else {
            return false;
        };

        let display_scale = window.scale_factor() * self.zoom;
        let logical_x = position_x / display_scale;
        let logical_y = position_y / display_scale;
        let logo_width = self.logo_open.width() as f64 * LOGO_SCALE as f64;
        let logo_height = self.logo_open.height() as f64 * LOGO_SCALE as f64;
        let logo_x = APPLICATION_WIDTH as f64 - logo_width - LOGO_MARGIN as f64;
        let logo_y = APPLICATION_HEIGHT as f64 - logo_height - LOGO_MARGIN as f64;

        let hovered = logical_x >= logo_x
            && logical_x <= logo_x + logo_width
            && logical_y >= logo_y
            && logical_y <= logo_y + logo_height;
        let changed = hovered != self.hovered;
        self.hovered = hovered;
        changed
    }

    /// Redraws vector shapes and images via `tiny-skia` at maximum zoom resolution
    /// and uploads the resulting texture to the GPU.
    fn update_canvas(&mut self) {
        let Some(window) = &self.window else {
            return;
        };
        let dpi = window.scale_factor();
        let max_w = ((APPLICATION_WIDTH as f64 * dpi * MAX_ZOOM).round() as u32).max(2);
        let max_h = ((APPLICATION_HEIGHT as f64 * dpi * MAX_ZOOM).round() as u32).max(2);

        if let Some(gpu) = &mut self.gpu {
            gpu.resize_max_canvas(max_w, max_h);
        }
        if self
            .pixmap
            .as_ref()
            .is_none_or(|p| p.width() != max_w || p.height() != max_h)
        {
            self.pixmap = Pixmap::new(max_w, max_h);
        }

        let canvas_scale = max_w as f32 / APPLICATION_WIDTH as f32;
        self.draw(canvas_scale);
        if let (Some(gpu), Some(pixmap)) = (&self.gpu, &self.pixmap) {
            gpu.upload_pixmap(pixmap);
        }
    }

    fn present_current_zoom(&self) {
        let (Some(window), Some(gpu)) = (&self.window, &self.gpu) else {
            return;
        };
        let dpi = window.scale_factor();
        let view_w = ((APPLICATION_WIDTH as f64 * dpi * self.zoom).round() as u32).max(2);
        let view_h = ((APPLICATION_HEIGHT as f64 * dpi * self.zoom).round() as u32).max(2);
        gpu.present_scaled(view_w, view_h);
    }

    fn apply_zoom_step(&self) {
        let (Some(window), Some((cx, cy))) = (&self.window, self.zoom_center) else {
            return;
        };
        let dpi = window.scale_factor();
        let new_w = ((APPLICATION_WIDTH as f64 * dpi * self.zoom).round() as i32).max(2);
        let new_h = ((APPLICATION_HEIGHT as f64 * dpi * self.zoom).round() as i32).max(2);
        let new_x = (cx - new_w as f64 * 0.5).round() as i32;
        let new_y = (cy - new_h as f64 * 0.5).round() as i32;

        if let Some(gpu) = &self.gpu {
            gpu.present_scaled(new_w as u32, new_h as u32);
        }
        set_window_bounds(window, new_x, new_y, new_w, new_h);
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let attributes = Window::default_attributes()
            .with_title("MiniShinoa Overlay")
            .with_decorations(false)
            .with_transparent(true)
            .with_no_redirection_bitmap(true)
            .with_undecorated_shadow(false)
            .with_corner_preference(CornerPreference::DoNotRound)
            .with_resizable(false)
            .with_position(get_centered_position(
                event_loop,
                APPLICATION_WIDTH,
                APPLICATION_HEIGHT,
            ))
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(LogicalSize::new(APPLICATION_WIDTH, APPLICATION_HEIGHT));

        let window = Arc::new(event_loop.create_window(attributes).unwrap());
        make_popup_borderless(&window);

        let dpi = window.scale_factor();
        let max_w = ((APPLICATION_WIDTH as f64 * dpi * MAX_ZOOM).round() as u32).max(2);
        let max_h = ((APPLICATION_HEIGHT as f64 * dpi * MAX_ZOOM).round() as u32).max(2);

        self.gpu = Some(Gpu::new(window.clone(), max_w, max_h));
        self.pixmap = Pixmap::new(max_w, max_h);
        self.window = Some(window);

        self.refresh_memory(Instant::now());
        self.update_canvas();
        self.present_current_zoom();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if self.animating_zoom {
                    self.animating_zoom = false;
                    self.target_zoom = self.zoom;
                }
                self.zoom_center = None;
                if let Some(window) = &self.window {
                    let _ = window.drag_window();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if self.update_hover(position.x, position.y) {
                    self.update_canvas();
                    self.present_current_zoom();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if self.hovered {
                    self.hovered = false;
                    self.update_canvas();
                    self.present_current_zoom();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.update_canvas();
                self.present_current_zoom();
            }
            WindowEvent::RedrawRequested => {
                if !self.animating_zoom {
                    self.present_current_zoom();
                }
            }
            WindowEvent::KeyboardInput {
                event,
                device_id: _,
                is_synthetic: _,
            } => {
                if event.state == ElementState::Released && !event.repeat {
                    match event.physical_key {
                        PhysicalKey::Code(KeyCode::Escape) => {
                            event_loop.exit();
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(_x, y) => y as f64,
                    MouseScrollDelta::PixelDelta(pos) => pos.y / WHEEL_DELTA_MICROSOFT_STD,
                };

                if scroll != 0.0 {
                    let next_target = (self.target_zoom + scroll * 0.10).clamp(MIN_ZOOM, MAX_ZOOM);
                    if (next_target - self.target_zoom).abs() > f64::EPSILON {
                        if !self.animating_zoom
                            && let Some(window) = &self.window
                        {
                            self.zoom_center = get_window_center(window);
                            self.last_tick = Instant::now();
                            self.animating_zoom = true;
                        }
                        self.target_zoom = next_target;
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();

        let mut metrics_changed = false;
        if now >= self.next_memory_refresh {
            metrics_changed = self.refresh_memory(now);
            metrics_changed |= self.refresh_cpu(now);
        }
        let transition_active = self.memory_transition.is_some() || self.cpu_transition.is_some();
        if let Some((_, started)) = self.memory_transition
            && now >= started + MEMORY_TRANSITION_DURATION
        {
            self.memory_transition = None;
        }
        if self
            .cpu_transition
            .as_ref()
            .is_some_and(|(_, started)| now >= *started + CPU_TRANSITION_DURATION)
        {
            self.cpu_transition = None;
        }
        if self.advance_blink(now) || metrics_changed || transition_active {
            self.update_canvas();
            self.present_current_zoom();
        }

        let mut next_wakeup = self.blink_deadline().min(self.next_memory_refresh);
        if let Some((_, started)) = self.memory_transition {
            next_wakeup = next_wakeup
                .min(now + METER_FRAME_INTERVAL)
                .min(started + MEMORY_TRANSITION_DURATION);
        }
        if let Some((_, started)) = &self.cpu_transition {
            next_wakeup = next_wakeup
                .min(now + METER_FRAME_INTERVAL)
                .min(*started + CPU_TRANSITION_DURATION);
        }

        if self.animating_zoom {
            let dt = now.duration_since(self.last_tick).as_secs_f64().min(0.05);
            self.last_tick = now;

            let diff = self.target_zoom - self.zoom;
            if diff.abs() < 0.002 {
                self.zoom = self.target_zoom;
                self.animating_zoom = false;
                self.apply_zoom_step();
            } else {
                let factor = 1.0 - (-22.0 * dt).exp();
                self.zoom += diff * factor;
                self.apply_zoom_step();
                next_wakeup = next_wakeup.min(now + Duration::from_millis(7));
            }
        }

        event_loop.set_control_flow(ControlFlow::WaitUntil(next_wakeup));
    }
}

fn main() {
    let event_loop = EventLoop::new().unwrap();
    let mut app = App::default();

    event_loop.run_app(&mut app).unwrap();
}

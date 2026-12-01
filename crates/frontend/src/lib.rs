//! Desktop frontend for the synthesizer emulator: a scaled framebuffer window driven by an
//! [`App`], plus stereo audio output through [`AudioOut`].
//!
//! Windowing uses `winit` 0.30, pixel blitting uses `softbuffer`, and audio uses `cpal`.
//! The crate contains no `unsafe` code.

mod audio;

use std::collections::HashSet;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle};
use winit::keyboard::PhysicalKey;
use winit::window::{Window, WindowId};

pub use audio::AudioOut;
/// Physical key identifiers, as reported in [`Input::keys_down`].
pub use winit::keyboard::KeyCode;

/// Target interval between redraws (about 60 Hz).
const FRAME_TIME: Duration = Duration::from_micros(16_667);

/// Keyboard/mouse state forwarded to the emulator each frame.
#[derive(Clone, Debug, Default)]
pub struct Input {
    /// Physical keys currently held down.
    pub keys_down: HashSet<KeyCode>,
    /// Mouse position in framebuffer pixels, or `None` when outside the displayed image.
    pub mouse: Option<(u32, u32)>,
    /// Whether the left mouse button is held down.
    pub mouse_down: bool,
}

/// The emulator side of the frontend.
pub trait App: 'static {
    /// Framebuffer size in pixels (e.g. 320×240). Called once.
    fn size(&self) -> (u32, u32);

    /// Advance the emulation by roughly one display frame (~16.7 ms of emulated time) and draw
    /// into `fb` (0x00RRGGBB, row-major, `width*height` pixels). Called once per redraw.
    fn frame(&mut self, fb: &mut [u32], input: &Input);

    /// Window title.
    fn title(&self) -> String {
        "emulator".into()
    }
}

/// Open a window scaled by `scale` (nearest-neighbour; also keeps aspect when the user resizes)
/// and drive `app` at ~60 Hz until the window closes or Escape is pressed.
///
/// Must be called on the main thread (a winit requirement on macOS). `App::frame` runs on that
/// same thread, so an [`AudioOut`] owned by the app can be fed from `frame`.
///
/// # Errors
/// Fails if the event loop, windowing context, window, or surface cannot be created, or if a
/// blit fails while running.
///
/// # Panics
/// Panics if `scale` is zero or the framebuffer size is zero.
pub fn run(app: impl App, scale: u32) -> Result<()> {
    let (fw, fh) = app.size();
    assert!(scale > 0, "scale must be at least 1");
    assert!(fw > 0 && fh > 0, "framebuffer size must be non-zero");

    let event_loop = EventLoop::new().context("creating event loop")?;
    let context = softbuffer::Context::new(event_loop.owned_display_handle())
        .map_err(|e| anyhow!("creating softbuffer context: {e}"))?;
    let mut handler = Handler {
        app,
        scale,
        fw,
        fh,
        fb: vec![0; fw as usize * fh as usize],
        context,
        window: None,
        surface: None,
        input: Input::default(),
        cursor: None,
        next_frame: Instant::now(),
        title: String::new(),
        error: None,
    };
    event_loop
        .run_app(&mut handler)
        .context("running event loop")?;
    handler.error.map_or(Ok(()), Err)
}

struct Handler<A: App> {
    app: A,
    scale: u32,
    fw: u32,
    fh: u32,
    fb: Vec<u32>,
    context: softbuffer::Context<OwnedDisplayHandle>,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<OwnedDisplayHandle, Rc<Window>>>,
    input: Input,
    /// Last known cursor position in window pixels.
    cursor: Option<PhysicalPosition<f64>>,
    next_frame: Instant,
    /// Title last set on the window, so it is only updated when [`App::title`] changes.
    title: String,
    /// First error hit inside a callback; returned from [`run`] once the loop exits.
    error: Option<anyhow::Error>,
}

impl<A: App> Handler<A> {
    /// Fail the run with `err` and stop the event loop.
    fn fail(&mut self, event_loop: &ActiveEventLoop, err: anyhow::Error) {
        self.error.get_or_insert(err);
        event_loop.exit();
    }

    /// Resize the softbuffer surface to match the window's current inner size.
    fn resize_surface(&mut self) -> Result<()> {
        let (Some(window), Some(surface)) = (self.window.as_ref(), self.surface.as_mut()) else {
            return Ok(());
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(()); // minimized or zero-sized: nothing to draw into
        };
        surface
            .resize(w, h)
            .map_err(|e| anyhow!("resizing surface: {e}"))
    }

    fn redraw(&mut self) -> Result<()> {
        let (Some(window), Some(surface)) = (self.window.as_ref(), self.surface.as_mut()) else {
            return Ok(());
        };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }

        self.input.mouse = self
            .cursor
            .and_then(|pos| window_to_framebuffer(pos, size, self.fw, self.fh));
        self.app.frame(&mut self.fb, &self.input);
        let title = self.app.title();
        if title != self.title {
            window.set_title(&title);
            self.title = title;
        }

        let mut buffer = surface
            .buffer_mut()
            .map_err(|e| anyhow!("acquiring surface buffer: {e}"))?;
        blit(
            &self.fb,
            (self.fw, self.fh),
            &mut buffer,
            (size.width, size.height),
        );
        buffer
            .present()
            .map_err(|e| anyhow!("presenting frame: {e}"))
    }
}

impl<A: App> ApplicationHandler for Handler<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title(self.app.title())
            .with_inner_size(LogicalSize::new(
                f64::from(self.fw * self.scale),
                f64::from(self.fh * self.scale),
            ))
            .with_min_inner_size(LogicalSize::new(f64::from(self.fw), f64::from(self.fh)));
        #[allow(deprecated)]
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Rc::new(window),
            Err(e) => return self.fail(event_loop, anyhow!("creating window: {e}")),
        };
        match softbuffer::Surface::new(&self.context, Rc::clone(&window)) {
            Ok(surface) => self.surface = Some(surface),
            Err(e) => return self.fail(event_loop, anyhow!("creating surface: {e}")),
        }
        self.window = Some(window);
        if let Err(e) = self.resize_surface() {
            self.fail(event_loop, e);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) => {
                if let Err(e) = self.resize_surface() {
                    self.fail(event_loop, e);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    match event.state {
                        ElementState::Pressed => {
                            if code == KeyCode::Escape {
                                event_loop.exit();
                            }
                            self.input.keys_down.insert(code);
                        }
                        ElementState::Released => {
                            self.input.keys_down.remove(&code);
                        }
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.cursor = Some(position),
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => self.input.mouse_down = state == ElementState::Pressed,
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.redraw() {
                    self.fail(event_loop, e);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_frame {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            self.next_frame = now + FRAME_TIME;
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}

/// Aspect-preserving, centred placement of the framebuffer inside the window, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Letterbox {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

fn letterbox(win_w: u32, win_h: u32, fw: u32, fh: u32) -> Letterbox {
    let (ww, wh) = (u64::from(win_w), u64::from(win_h));
    let (img_w, img_h) = (u64::from(fw), u64::from(fh));
    // Fit by width when the window is relatively wider than the image, else fit by height.
    let (w, h) = if ww * img_h <= wh * img_w {
        (ww, ww * img_h / img_w)
    } else {
        (wh * img_w / img_h, wh)
    };
    let (w, h) = (w as u32, h as u32);
    Letterbox {
        x: (win_w - w) / 2,
        y: (win_h - h) / 2,
        w,
        h,
    }
}

/// Map a cursor position in window pixels to framebuffer coordinates.
fn window_to_framebuffer(
    pos: PhysicalPosition<f64>,
    win: PhysicalSize<u32>,
    fw: u32,
    fh: u32,
) -> Option<(u32, u32)> {
    let lb = letterbox(win.width, win.height, fw, fh);
    if lb.w == 0 || lb.h == 0 {
        return None;
    }
    let px = pos.x - f64::from(lb.x);
    let py = pos.y - f64::from(lb.y);
    if px < 0.0 || py < 0.0 || px >= f64::from(lb.w) || py >= f64::from(lb.h) {
        return None;
    }
    let x = (px as u32 * fw / lb.w).min(fw - 1);
    let y = (py as u32 * fh / lb.h).min(fh - 1);
    Some((x, y))
}

/// Nearest-neighbour scale `fb` into the letterboxed area of `dst`, clearing the rest to black.
fn blit(fb: &[u32], (fw, fh): (u32, u32), dst: &mut [u32], (dw, dh): (u32, u32)) {
    dst.fill(0);
    let lb = letterbox(dw, dh, fw, fh);
    if lb.w == 0 || lb.h == 0 {
        return;
    }
    let (row_len, box_w, box_h) = (fw as usize, u64::from(lb.w), u64::from(lb.h));
    for row in 0..lb.h {
        let src_y = (u64::from(row) * u64::from(fh) / box_h) as usize;
        let src_row = &fb[src_y * row_len..(src_y + 1) * row_len];
        let start = (lb.y + row) as usize * dw as usize + lb.x as usize;
        let dst_row = &mut dst[start..start + lb.w as usize];
        for (col, pixel) in dst_row.iter_mut().enumerate() {
            let src_x = (col as u64 * u64::from(fw) / box_w) as usize;
            *pixel = src_row[src_x];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letterbox_fits_by_width_when_window_is_wider() {
        // 320x240 into 960x480: height-limited (2x), centred horizontally with 160 px bars.
        assert_eq!(
            letterbox(960, 480, 320, 240),
            Letterbox {
                x: 160,
                y: 0,
                w: 640,
                h: 480
            }
        );
        assert_eq!(
            letterbox(1000, 480, 320, 240),
            Letterbox {
                x: 180,
                y: 0,
                w: 640,
                h: 480
            }
        );
    }

    #[test]
    fn letterbox_fits_by_height_when_window_is_taller() {
        assert_eq!(
            letterbox(640, 960, 320, 240),
            Letterbox {
                x: 0,
                y: 240,
                w: 640,
                h: 480
            }
        );
    }

    #[test]
    fn mouse_maps_to_framebuffer_and_rejects_letterbox_bars() {
        let win = PhysicalSize::new(1000, 480);
        // Left bar (x < 180) is outside the image.
        assert_eq!(
            window_to_framebuffer(PhysicalPosition::new(10.0, 10.0), win, 320, 240),
            None
        );
        // Top-left of the image maps to (0, 0); bottom-right maps to the last pixel.
        assert_eq!(
            window_to_framebuffer(PhysicalPosition::new(180.0, 0.0), win, 320, 240),
            Some((0, 0))
        );
        assert_eq!(
            window_to_framebuffer(PhysicalPosition::new(819.0, 479.0), win, 320, 240),
            Some((319, 239))
        );
    }

    #[test]
    fn blit_scales_nearest_and_clears_bars() {
        let fb = [1u32, 2, 3, 4]; // 2x2
        let mut dst = vec![9u32; 6 * 2]; // 6x2 window: 2x2 image scaled to 2x2 centred -> fills x 2..4
        blit(&fb, (2, 2), &mut dst, (6, 2));
        assert_eq!(&dst[0..6], &[0, 0, 1, 2, 0, 0]);
        assert_eq!(&dst[6..12], &[0, 0, 3, 4, 0, 0]);
    }
}

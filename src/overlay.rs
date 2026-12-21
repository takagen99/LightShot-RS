//! The capture session: one fullscreen overlay per monitor showing the frozen desktop. Drag
//! out a selection on any monitor, move or resize it, annotate inside it, then copy or save.

use crate::annotate::{self, Canvas, Shape, Tool};
use crate::capture::{Frame, MonitorRect};
use crate::OverlayWindow;
use ab_glyph::FontArc;
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, SharedString};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

/// RoeSnip's default palette (Overlay/SwatchPalette.cs): red, orange, amber, green, cyan, blue,
/// purple, pink, white, black. Same order as `palette` in ui/app.slint.
pub const PALETTE: [[u8; 3]; 10] = [
    [0xE5, 0x39, 0x35],
    [0xFB, 0x8C, 0x00],
    [0xFF, 0xB3, 0x00],
    [0x43, 0xA0, 0x47],
    [0x00, 0xAC, 0xC1],
    [0x1E, 0x88, 0xE5],
    [0x8E, 0x24, 0xAA],
    [0xD8, 0x1B, 0x60],
    [0xFF, 0xFF, 0xFF],
    [0x21, 0x21, 0x21],
];
/// Stroke presets in pixels and font presets in points (RoeSnip's Overlay/SizeInput.cs).
pub const STROKES: [f32; 10] = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0];
pub const FONTS_PT: [f32; 9] = [8.0, 10.0, 12.0, 14.0, 18.0, 24.0, 36.0, 48.0, 72.0];

/// Points to logical pixels (96 per inch).
fn pt_to_px(pt: f32) -> f32 {
    pt * 96.0 / 72.0
}

/// Grab distance for the selection's edges and corners, in logical pixels.
const HANDLE_REACH: f32 = 8.0;
const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const TOP: u8 = 4;
const BOTTOM: u8 = 8;

/// A rectangle in monitor-image pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn from_points(a: (f32, f32), b: (f32, f32)) -> Rect {
        Rect { x: a.0.min(b.0), y: a.1.min(b.1), w: (a.0 - b.0).abs(), h: (a.1 - b.1).abs() }
    }

    pub fn contains(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.0 <= self.x + self.w && p.1 >= self.y && p.1 <= self.y + self.h
    }

    /// Cut to the image (for a drawn or resized selection).
    pub fn clip(self, width: f32, height: f32) -> Rect {
        let x0 = self.x.clamp(0.0, width);
        let y0 = self.y.clamp(0.0, height);
        let x1 = (self.x + self.w).clamp(0.0, width);
        let y1 = (self.y + self.h).clamp(0.0, height);
        Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }

    /// Slid back inside the image keeping its size (for a moved selection).
    pub fn keep_inside(self, width: f32, height: f32) -> Rect {
        Rect {
            x: self.x.clamp(0.0, (width - self.w).max(0.0)),
            y: self.y.clamp(0.0, (height - self.h).max(0.0)),
            ..self
        }
    }

    /// Whole pixels: (x, y, w, h), at least 1 x 1.
    pub fn pixels(&self) -> (u32, u32, u32, u32) {
        let x0 = self.x.round().max(0.0);
        let y0 = self.y.round().max(0.0);
        let x1 = (self.x + self.w).round().max(x0 + 1.0);
        let y1 = (self.y + self.h).round().max(y0 + 1.0);
        (x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32)
    }

    /// Which edges of the rectangle `p` grabs (LEFT | TOP for the top-left corner), 0 for none.
    pub fn edges_at(&self, p: (f32, f32), reach: f32) -> u8 {
        let inside_x = p.0 >= self.x - reach && p.0 <= self.x + self.w + reach;
        let inside_y = p.1 >= self.y - reach && p.1 <= self.y + self.h + reach;
        if !inside_x || !inside_y {
            return 0;
        }
        let mut edges = 0;
        if (p.0 - self.x).abs() <= reach {
            edges |= LEFT;
        } else if (p.0 - (self.x + self.w)).abs() <= reach {
            edges |= RIGHT;
        }
        if (p.1 - self.y).abs() <= reach {
            edges |= TOP;
        } else if (p.1 - (self.y + self.h)).abs() <= reach {
            edges |= BOTTOM;
        }
        edges
    }

    /// The rectangle with the grabbed `edges` moved by (dx, dy).
    pub fn resized(&self, edges: u8, dx: f32, dy: f32) -> Rect {
        let (mut x0, mut y0, mut x1, mut y1) = (self.x, self.y, self.x + self.w, self.y + self.h);
        if edges & LEFT != 0 {
            x0 += dx;
        }
        if edges & RIGHT != 0 {
            x1 += dx;
        }
        if edges & TOP != 0 {
            y0 += dy;
        }
        if edges & BOTTOM != 0 {
            y1 += dy;
        }
        Rect::from_points((x0, y0), (x1, y1))
    }
}

enum Drag {
    None,
    Select { origin: (f32, f32) },
    Move { grab: (f32, f32), start: Rect },
    Resize { edges: u8, grab: (f32, f32), start: Rect },
    Draw,
    /// Moving the picked shape. `before` is the shape list to go back to on Undo.
    ShapeMove { grab: (f32, f32), orig: Shape, before: Vec<Shape> },
    /// Resizing the picked shape by the box edges in `edges`.
    ShapeResize { edges: u8, grab: (f32, f32), orig: Shape, from: annotate::Bounds, before: Vec<Shape> },
    /// Dragging one end point (0 or 1) of the picked line or arrow.
    ShapeEnd { end: usize, before: Vec<Shape> },
}

/// One monitor's overlay.
struct Overlay {
    window: OverlayWindow,
    image: Canvas,
    selection: Option<Rect>,
    shapes: Vec<Shape>,
    /// Earlier shape lists for Undo, and lists Undo took back for Redo.
    past: Vec<Vec<Shape>>,
    future: Vec<Vec<Shape>>,
    /// The shape whose handles are shown (index into `shapes`).
    picked: Option<usize>,
    drawing: Option<Shape>,
    drag: Drag,
    text_at: Option<(f32, f32)>,
}

impl Overlay {
    fn new(window: OverlayWindow, image: Canvas) -> Overlay {
        Overlay {
            window,
            image,
            selection: None,
            shapes: Vec::new(),
            past: Vec::new(),
            future: Vec::new(),
            picked: None,
            drawing: None,
            drag: Drag::None,
            text_at: None,
        }
    }

    /// Records the current shapes for Undo before they change.
    fn checkpoint(&mut self) {
        self.past.push(self.shapes.clone());
        self.future.clear();
    }

    fn clear_annotations(&mut self) {
        self.shapes.clear();
        self.past.clear();
        self.future.clear();
        self.picked = None;
    }
}

/// The toolbar choices that persist between captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub tool: i32,
    pub color: usize,
    /// Index into STROKES.
    pub stroke: usize,
    /// Index into FONTS_PT.
    pub font_size: usize,
}

pub struct Options {
    pub save_dir: PathBuf,
    pub font: Option<FontArc>,
    pub prefs: Prefs,
}

pub struct Session {
    overlays: RefCell<Vec<Overlay>>,
    tool: Cell<Tool>,
    color: Cell<usize>,
    stroke: Cell<usize>,
    font_size: Cell<usize>,
    save_dir: PathBuf,
    font: Option<FontArc>,
    closing: Cell<bool>,
    /// The X11 window that had the keyboard before the overlay took it, to hand it back.
    #[cfg(target_os = "linux")]
    previous_focus: Option<u32>,
}

thread_local! {
    static SESSION: RefCell<Option<Rc<Session>>> = const { RefCell::new(None) };
    /// Overlay windows kept between captures (Windows). Reusing a window whose open/close
    /// animations are switched off is what makes the overlay appear and vanish instantly.
    static POOL: RefCell<Vec<OverlayWindow>> = const { RefCell::new(Vec::new()) };
}

/// Switches off Windows' fade/zoom animation for showing and hiding this window.
#[cfg(windows)]
fn disable_transitions(native: &winit::window::Window) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = native.window_handle() else { return };
    if let RawWindowHandle::Win32(h) = handle.as_raw() {
        let on: windows_sys::core::BOOL = 1;
        // SAFETY: the HWND belongs to a live window; the attribute takes a 4-byte BOOL read from
        // `on`, which outlives the call.
        unsafe {
            DwmSetWindowAttribute(
                h.hwnd.get() as windows_sys::Win32::Foundation::HWND,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&on as *const windows_sys::core::BOOL).cast(),
                size_of::<windows_sys::core::BOOL>() as u32,
            );
        }
    }
}

#[cfg(not(windows))]
fn disable_transitions(_native: &winit::window::Window) {}

/// Creates the overlay windows ahead of time (Windows): each is shown once far off screen, so
/// Windows' first-show animation happens where nobody sees it, has its animations switched off,
/// and is hidden into the pool. Call once the event loop runs.
pub fn prewarm() {
    if !cfg!(windows) {
        return;
    }
    let wanted = crate::capture::monitors().len().max(1);
    for _ in 0..wanted {
        crate::next_window(crate::WindowKind::OverlayPrewarm);
        let Ok(window) = OverlayWindow::new() else { return };
        window.window().set_position(slint::PhysicalPosition::new(-32000, -32000));
        window.window().set_size(slint::PhysicalSize::new(64, 64));
        if window.show().is_err() {
            return;
        }
        let _ = slint::spawn_local(async move {
            if let Ok(native) = window.window().winit_window().await {
                disable_transitions(&native);
            }
            let _ = window.hide();
            POOL.with(|p| p.borrow_mut().push(window));
        });
    }
}

/// A pooled overlay window, or a new one.
fn take_window() -> Result<(OverlayWindow, bool), String> {
    if let Some(w) = POOL.with(|p| p.borrow_mut().pop()) {
        reset(&w);
        return Ok((w, true));
    }
    crate::next_window(crate::WindowKind::Overlay);
    OverlayWindow::new().map(|w| (w, false)).map_err(|e| e.to_string())
}

/// Clears what a previous capture left in a reused window.
fn reset(w: &OverlayWindow) {
    w.set_has_sel(false);
    w.set_selecting(false);
    w.set_show_annotated(false);
    w.set_shape_picked(false);
    w.set_text_active(false);
    w.set_text_value(SharedString::new());
}

pub fn is_open() -> bool {
    SESSION.with(|s| s.borrow().is_some())
}

/// What the tray app does once a session ends.
pub enum Outcome {
    Cancelled,
    Copy(Canvas),
    Save(Canvas, PathBuf),
}

fn to_image(c: &Canvas) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&c.rgba, c.width, c.height))
}

/// Opens one overlay per monitor over the captured `frame`.
///
/// Where the monitor layout is known up front (Windows, X11) every window is created at its
/// monitor's position and size with the frozen image already in it, so it appears in place with
/// no resize animation. On Wayland the layout is only known once a first window exists.
pub fn open(frame: Frame, options: Options) -> Result<(), String> {
    let session = Rc::new(Session {
        overlays: RefCell::new(Vec::new()),
        tool: Cell::new(Tool::from_index(options.prefs.tool)),
        color: Cell::new(options.prefs.color.min(PALETTE.len() - 1)),
        stroke: Cell::new(options.prefs.stroke.min(STROKES.len() - 1)),
        font_size: Cell::new(options.prefs.font_size.min(FONTS_PT.len() - 1)),
        save_dir: options.save_dir,
        font: options.font,
        closing: Cell::new(false),
        #[cfg(target_os = "linux")]
        previous_focus: if crate::capture::is_wayland() { None } else { crate::x11_focus::current() },
    });
    SESSION.with(|s| *s.borrow_mut() = Some(session.clone()));
    let monitors = crate::capture::monitors();
    if !monitors.is_empty() {
        let opened = place_known(&session, &frame, &monitors);
        if opened.is_err() {
            SESSION.with(|s| s.borrow_mut().take());
        }
        return opened;
    }
    crate::next_window(crate::WindowKind::Overlay);
    let first = OverlayWindow::new().map_err(|e| e.to_string())?;
    first.show().map_err(|e| e.to_string())?;
    slint::spawn_local(async move {
        if let Err(e) = place_from_winit(&session, first, frame).await {
            crate::log::write(&format!("could not open the overlay: {e}"));
            session.close(Outcome::Cancelled);
        }
    })
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn place_known(session: &Rc<Session>, frame: &Frame, monitors: &[MonitorRect]) -> Result<(), String> {
    let crops = monitor_regions(frame, monitors);
    for (i, (m, crop)) in monitors.iter().zip(crops).enumerate() {
        let (window, pooled) = take_window()?;
        window.window().set_position(slint::PhysicalPosition::new(m.x, m.y));
        // On Windows a GL window that exactly covers its monitor gets switched by the driver
        // (NVIDIA in particular) to a direct fullscreen present mode on its next redraw, which
        // flashes the screen black as the first drag starts. One extra row hangs off the bottom
        // so it is never "fullscreen"; the backdrop is still drawn at the monitor's own size.
        let extra = if cfg!(windows) { 1 } else { 0 };
        window.window().set_size(slint::PhysicalSize::new(m.width, m.height + extra));
        // On X11 the overlay is override-redirect (see `select_backend`): it sits exactly where
        // it is put, above the panels, so it is not made fullscreen (that would animate).
        let image = frame.image.crop(crop.0, crop.1, crop.2, crop.3);
        window.set_backdrop(to_image(&image));
        window.set_text_available(session.font.is_some());
        wire(&window, Rc::downgrade(session), i);
        window.show().map_err(|e| e.to_string())?;
        if !pooled {
            // At least hiding it will not animate, and it joins the pool afterwards.
            let w = window.as_weak();
            let _ = slint::spawn_local(async move {
                if let Some(w) = w.upgrade()
                    && let Ok(native) = w.window().winit_window().await
                {
                    disable_transitions(&native);
                }
            });
        }
        session.overlays.borrow_mut().push(Overlay::new(window, image));
    }
    session.sync_toolbar();
    // Take the keyboard (Esc, Enter, Ctrl+C...) on the first overlay.
    let first = session.overlays.borrow().first().map(|o| o.window.clone_strong());
    if let Some(first) = first {
        first.invoke_focus_keys();
        let _ = slint::spawn_local(async move {
            if let Ok(native) = first.window().winit_window().await {
                native.focus_window();
                #[cfg(target_os = "linux")]
                if let Some(id) = x11_window_id(&native) {
                    take_keyboard(id, 50);
                }
            }
        });
    }
    Ok(())
}

/// The X11 id of a winit window; None on Wayland.
#[cfg(target_os = "linux")]
fn x11_window_id(native: &winit::window::Window) -> Option<u32> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match native.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(h) => Some(h.window as u32),
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        _ => None,
    }
}

/// Focuses the override-redirect overlay, which the window manager won't do. The window may not
/// be mapped yet, so this retries every 10 ms, `tries` times at most.
#[cfg(target_os = "linux")]
fn take_keyboard(id: u32, tries: u32) {
    if crate::x11_focus::focus(id) || tries == 0 || !is_open() {
        return;
    }
    slint::Timer::single_shot(std::time::Duration::from_millis(10), move || take_keyboard(id, tries - 1));
}

async fn place_from_winit(session: &Rc<Session>, first: OverlayWindow, frame: Frame) -> Result<(), String> {
    let first_native = first.window().winit_window().await.map_err(|e| e.to_string())?;
    let handles: Vec<winit::monitor::MonitorHandle> = first_native.available_monitors().collect();
    let rects: Vec<MonitorRect> = handles
        .iter()
        .map(|m| MonitorRect { x: m.position().x, y: m.position().y, width: m.size().width, height: m.size().height })
        .collect();
    let crops = if rects.is_empty() {
        vec![(0, 0, frame.image.width, frame.image.height)]
    } else {
        monitor_regions(&frame, &rects)
    };
    for (i, crop) in crops.into_iter().enumerate() {
        let monitor = handles.get(i).cloned();
        let (window, native) = if i == 0 {
            (first.clone_strong(), first_native.clone())
        } else {
            crate::next_window(crate::WindowKind::Overlay);
            let w = OverlayWindow::new().map_err(|e| e.to_string())?;
            w.show().map_err(|e| e.to_string())?;
            let native = w.window().winit_window().await.map_err(|e| e.to_string())?;
            (w, native)
        };
        native.set_fullscreen(Some(winit::window::Fullscreen::Borderless(monitor)));
        let image = frame.image.crop(crop.0, crop.1, crop.2, crop.3);
        window.set_backdrop(to_image(&image));
        window.set_text_available(session.font.is_some());
        wire(&window, Rc::downgrade(session), i);
        session.overlays.borrow_mut().push(Overlay::new(window, image));
    }
    session.sync_toolbar();
    first_native.focus_window();
    first.invoke_focus_keys();
    Ok(())
}

/// (x, y, width, height) in whole pixels.
type PixelRect = (u32, u32, u32, u32);

/// The part of the frame each monitor shows, in frame pixels. Windows and X11 frames match the
/// monitor layout 1:1; the Wayland portal's image may be scaled, so positions are then mapped
/// proportionally.
fn monitor_regions(frame: &Frame, monitors: &[MonitorRect]) -> Vec<PixelRect> {
    let (fw, fh) = (frame.image.width, frame.image.height);
    let min_x = monitors.iter().map(|m| m.x).min().unwrap_or(0);
    let min_y = monitors.iter().map(|m| m.y).min().unwrap_or(0);
    let max_x = monitors.iter().map(|m| m.x + m.width as i32).max().unwrap_or(1);
    let max_y = monitors.iter().map(|m| m.y + m.height as i32).max().unwrap_or(1);
    let same_space =
        frame.x == min_x && frame.y == min_y && fw as i32 == max_x - min_x && fh as i32 == max_y - min_y;
    let sx = fw as f64 / (max_x - min_x).max(1) as f64;
    let sy = fh as f64 / (max_y - min_y).max(1) as f64;
    monitors
        .iter()
        .map(|m| {
            if same_space {
                ((m.x - frame.x) as u32, (m.y - frame.y) as u32, m.width, m.height)
            } else {
                (
                    ((m.x - min_x) as f64 * sx).round() as u32,
                    ((m.y - min_y) as f64 * sy).round() as u32,
                    (m.width as f64 * sx).round() as u32,
                    (m.height as f64 * sy).round() as u32,
                )
            }
        })
        .collect()
}

fn wire(window: &OverlayWindow, session: Weak<Session>, index: usize) {
    window.on_press({
        let session = session.clone();
        move |x, y| {
            if let Some(s) = session.upgrade() {
                s.press(index, x, y)
            }
        }
    });
    window.on_drag({
        let session = session.clone();
        move |x, y| {
            if let Some(s) = session.upgrade() {
                s.drag(index, x, y)
            }
        }
    });
    window.on_release({
        let session = session.clone();
        move |_, _| {
            if let Some(s) = session.upgrade() {
                s.release(index)
            }
        }
    });
    window.on_key({
        let session = session.clone();
        move |text, ctrl, shift| {
            if let Some(s) = session.upgrade() {
                s.key(index, &text, ctrl, shift)
            }
        }
    });
    window.on_action({
        let session = session.clone();
        move |name| {
            if let Some(s) = session.upgrade() {
                s.action(index, &name)
            }
        }
    });
    window.on_tool_picked({
        let session = session.clone();
        move |t| {
            if let Some(s) = session.upgrade() {
                s.commit_text_everywhere();
                s.tool.set(Tool::from_index(t));
                s.sync_toolbar();
            }
        }
    });
    window.on_color_picked({
        let session = session.clone();
        move |c| {
            if let Some(s) = session.upgrade() {
                s.color.set((c as usize).min(PALETTE.len() - 1));
                s.sync_toolbar();
            }
        }
    });
    window.on_size_picked({
        let session = session.clone();
        move |i| {
            if let Some(s) = session.upgrade() {
                let i = i.max(0) as usize;
                if s.tool.get() == Tool::Text {
                    s.font_size.set(i.min(FONTS_PT.len() - 1));
                } else {
                    s.stroke.set(i.min(STROKES.len() - 1));
                }
                s.sync_toolbar();
            }
        }
    });
    // Enter commits what was typed; Esc sends "" and drops it.
    window.on_text_commit(move |text| {
        if let Some(s) = session.upgrade() {
            s.commit_text(index, text.to_string())
        }
    });
}

impl Session {
    /// Monitor-image pixels per logical pixel of this overlay's window.
    fn scale(o: &Overlay) -> f32 {
        let win = o.window.window();
        let logical_w = win.size().width as f32 / win.scale_factor();
        if logical_w > 0.0 { o.image.width as f32 / logical_w } else { 1.0 }
    }

    fn sync_toolbar(&self) {
        let (tool, color) = (self.tool.get(), self.color.get());
        let label = if tool == Tool::Text {
            format!("{} pt", FONTS_PT[self.font_size.get()])
        } else {
            format!("{} px", STROKES[self.stroke.get()])
        };
        for o in self.overlays.borrow().iter() {
            o.window.set_tool(tool.index());
            o.window.set_color_index(color as i32);
            o.window.set_size_label(label.clone().into());
        }
    }

    /// The drag that starts when `p` lands on the picked shape's handles or body, if it does.
    fn grab_picked(&self, o: &Overlay, p: (f32, f32), reach: f32) -> Option<Drag> {
        let shape = o.shapes.get(o.picked?)?;
        let font = self.font.as_ref();
        if shape.has_end_points() {
            for (end, q) in [shape.points.first()?, shape.points.last()?].into_iter().enumerate() {
                if ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt() <= reach {
                    return Some(Drag::ShapeEnd { end, before: o.shapes.clone() });
                }
            }
        } else if let Some(b) = shape.bounds(font) {
            let r = Rect::from_points((b.0, b.1), (b.2, b.3));
            let edges = r.edges_at(p, reach);
            if edges != 0 {
                return Some(Drag::ShapeResize { edges, grab: p, orig: shape.clone(), from: b, before: o.shapes.clone() });
            }
            if r.contains(p) {
                return Some(Drag::ShapeMove { grab: p, orig: shape.clone(), before: o.shapes.clone() });
            }
        }
        shape
            .hit(p, reach, font)
            .then(|| Drag::ShapeMove { grab: p, orig: shape.clone(), before: o.shapes.clone() })
    }

    /// The topmost shape under `p`.
    fn shape_at(&self, o: &Overlay, p: (f32, f32), reach: f32) -> Option<usize> {
        o.shapes.iter().rposition(|s| s.hit(p, reach, self.font.as_ref()))
    }

    fn press(&self, i: usize, x: f32, y: f32) {
        if self.closing.get() {
            return;
        }
        self.commit_text_everywhere();
        let mut overlays = self.overlays.borrow_mut();
        let k = Self::scale(&overlays[i]);
        let p = (x * k, y * k);
        let reach = HANDLE_REACH * k;
        let tool = self.tool.get();

        // Shapes first, with any tool: the picked shape's handles and body, then (on a stroke)
        // any other shape, which becomes the picked one.
        if overlays[i].selection.is_some() {
            if let Some(drag) = self.grab_picked(&overlays[i], p, reach) {
                overlays[i].drag = drag;
                self.update_view(&overlays[i]);
                return;
            }
            if let Some(idx) = self.shape_at(&overlays[i], p, reach) {
                let o = &mut overlays[i];
                o.picked = Some(idx);
                o.drag = Drag::ShapeMove { grab: p, orig: o.shapes[idx].clone(), before: o.shapes.clone() };
                self.update_view(o);
                return;
            }
        }

        let o = &mut overlays[i];
        o.picked = None;
        match o.selection {
            Some(r) if tool != Tool::Select && r.contains(p) => {
                if tool == Tool::Text {
                    o.text_at = Some(p);
                    o.window.set_text_value(SharedString::new());
                    o.window.set_text_x(p.0 / k);
                    o.window.set_text_y(p.1 / k);
                    o.window.set_text_size(pt_to_px(FONTS_PT[self.font_size.get()]));
                    o.window.set_text_active(true);
                    o.window.invoke_focus_text();
                } else {
                    o.drawing = Some(Shape {
                        tool,
                        color: PALETTE[self.color.get()],
                        width: STROKES[self.stroke.get()],
                        points: vec![p],
                        text: String::new(),
                    });
                    o.drag = Drag::Draw;
                }
            }
            // Outside the selection with drawings in place: keep them rather than throw them away.
            Some(_) if tool != Tool::Select && !o.shapes.is_empty() => {}
            Some(r) if tool == Tool::Select && r.edges_at(p, reach) != 0 => {
                o.drag = Drag::Resize { edges: r.edges_at(p, reach), grab: p, start: r };
            }
            Some(r) if tool == Tool::Select && r.contains(p) => {
                o.drag = Drag::Move { grab: p, start: r };
            }
            _ => {
                o.selection = None;
                o.clear_annotations();
                o.drag = Drag::Select { origin: p };
                // A selection lives on one monitor: starting one clears the others.
                for (j, other) in overlays.iter_mut().enumerate() {
                    if j != i && other.selection.is_some() {
                        other.selection = None;
                        other.clear_annotations();
                        self.update_view(other);
                    }
                }
            }
        }
        self.update_view(&overlays[i]);
    }

    fn drag(&self, i: usize, x: f32, y: f32) {
        let mut overlays = self.overlays.borrow_mut();
        let k = Self::scale(&overlays[i]);
        let o = &mut overlays[i];
        let p = (x * k, y * k);
        let (w, h) = (o.image.width as f32, o.image.height as f32);
        match &o.drag {
            Drag::None => return,
            Drag::Select { origin } => o.selection = Some(Rect::from_points(*origin, p).clip(w, h)),
            Drag::Move { grab, start } => {
                let moved = Rect { x: start.x + p.0 - grab.0, y: start.y + p.1 - grab.1, ..*start };
                o.selection = Some(moved.keep_inside(w, h));
            }
            Drag::Resize { edges, grab, start } => {
                o.selection = Some(start.resized(*edges, p.0 - grab.0, p.1 - grab.1).clip(w, h));
            }
            Drag::Draw => {
                if let Some(shape) = &mut o.drawing {
                    if shape.tool.is_freehand() {
                        shape.points.push(p);
                    } else {
                        shape.points.truncate(1);
                        shape.points.push(p);
                    }
                }
            }
            Drag::ShapeMove { grab, orig, .. } => {
                let moved = orig.translated(p.0 - grab.0, p.1 - grab.1);
                if let Some(s) = o.picked.and_then(|idx| o.shapes.get_mut(idx)) {
                    *s = moved;
                }
            }
            Drag::ShapeResize { edges, grab, orig, from, .. } => {
                let r = Rect::from_points((from.0, from.1), (from.2, from.3)).resized(*edges, p.0 - grab.0, p.1 - grab.1);
                let fitted = orig.fitted(*from, (r.x, r.y, r.x + r.w, r.y + r.h));
                if let Some(s) = o.picked.and_then(|idx| o.shapes.get_mut(idx)) {
                    *s = fitted;
                }
            }
            Drag::ShapeEnd { end, .. } => {
                let end = *end;
                if let Some(s) = o.picked.and_then(|idx| o.shapes.get_mut(idx)) {
                    let last = s.points.len().saturating_sub(1);
                    if let Some(q) = s.points.get_mut(if end == 0 { 0 } else { last }) {
                        *q = p;
                    }
                }
            }
        }
        self.update_view(o);
    }

    fn release(&self, i: usize) {
        let mut overlays = self.overlays.borrow_mut();
        let o = &mut overlays[i];
        match std::mem::replace(&mut o.drag, Drag::None) {
            Drag::Select { .. } => {
                // A click without a drag is not a selection.
                if o.selection.is_some_and(|r| r.w < 3.0 || r.h < 3.0) {
                    o.selection = None;
                }
            }
            Drag::Draw => {
                if let Some(shape) = o.drawing.take().filter(Shape::is_visible) {
                    o.checkpoint();
                    o.shapes.push(shape);
                    // The new shape shows its handles, ready to be moved or resized.
                    o.picked = Some(o.shapes.len() - 1);
                }
            }
            // A shape that moved or changed size can be put back with Undo.
            Drag::ShapeMove { before, .. } | Drag::ShapeResize { before, .. } | Drag::ShapeEnd { before, .. }
                if before != o.shapes =>
            {
                o.past.push(before);
                o.future.clear();
            }
            _ => {}
        }
        self.update_view(o);
    }

    fn key(&self, i: usize, text: &str, ctrl: bool, shift: bool) {
        let first = text.chars().next().unwrap_or('\0');
        match (ctrl, first.to_ascii_lowercase()) {
            (_, '\u{1b}') => self.finish(i, "close"),
            (false, '\n' | '\r') => self.finish(i, "copy"),
            (true, 'c') | (_, '\u{3}') => self.finish(i, "copy"),
            (true, 's') | (_, '\u{13}') => self.finish(i, "save"),
            (true, 'y') | (_, '\u{19}') => self.redo(i),
            (true, 'z') | (_, '\u{1a}') if shift => self.redo(i),
            (true, 'z') | (_, '\u{1a}') => self.undo(i),
            // Delete and Backspace remove the picked shape.
            (false, '\u{7f}' | '\u{8}') => self.delete_picked(i),
            _ => {}
        }
    }

    fn action(&self, i: usize, name: &str) {
        self.commit_text_everywhere();
        match name {
            "undo" => self.undo(i),
            "redo" => self.redo(i),
            other => self.finish(i, other),
        }
    }

    /// The overlay holding the selection (where the toolbar is); keys may come from any monitor.
    fn active(overlays: &[Overlay], i: usize) -> usize {
        overlays.iter().position(|o| o.selection.is_some()).unwrap_or(i)
    }

    fn undo(&self, i: usize) {
        let mut overlays = self.overlays.borrow_mut();
        let idx = Self::active(&overlays, i);
        let o = &mut overlays[idx];
        if let Some(previous) = o.past.pop() {
            o.future.push(std::mem::replace(&mut o.shapes, previous));
            o.picked = None;
        }
        self.update_view(o);
    }

    fn redo(&self, i: usize) {
        let mut overlays = self.overlays.borrow_mut();
        let idx = Self::active(&overlays, i);
        let o = &mut overlays[idx];
        if let Some(next) = o.future.pop() {
            o.past.push(std::mem::replace(&mut o.shapes, next));
            o.picked = None;
        }
        self.update_view(o);
    }

    fn delete_picked(&self, i: usize) {
        let mut overlays = self.overlays.borrow_mut();
        let idx = Self::active(&overlays, i);
        let o = &mut overlays[idx];
        if let Some(p) = o.picked.take().filter(|&p| p < o.shapes.len()) {
            o.checkpoint();
            o.shapes.remove(p);
        }
        self.update_view(o);
    }

    fn commit_text(&self, i: usize, text: String) {
        let mut overlays = self.overlays.borrow_mut();
        self.commit_text_on(&mut overlays[i], Some(text));
    }

    fn commit_text_everywhere(&self) {
        let mut overlays = self.overlays.borrow_mut();
        for o in overlays.iter_mut() {
            self.commit_text_on(o, None);
        }
    }

    /// Ends text entry with `text`, or with what the box holds when `text` is None.
    fn commit_text_on(&self, o: &mut Overlay, text: Option<String>) {
        let Some(at) = o.text_at.take() else {
            return;
        };
        let shape = Shape {
            tool: Tool::Text,
            color: PALETTE[self.color.get()],
            width: pt_to_px(FONTS_PT[self.font_size.get()]) * Self::scale(o),
            points: vec![at],
            text: text.unwrap_or_else(|| o.window.get_text_value().to_string()),
        };
        if shape.is_visible() {
            o.checkpoint();
            o.shapes.push(shape);
            o.picked = Some(o.shapes.len() - 1);
        }
        o.window.set_text_active(false);
        o.window.set_text_value(SharedString::new());
        o.window.invoke_focus_keys();
        self.update_view(o);
    }

    /// Pushes the overlay's state into its window and re-renders the annotated selection.
    fn update_view(&self, o: &Overlay) {
        let k = Self::scale(o);
        let w = &o.window;
        w.set_can_undo(!o.past.is_empty());
        w.set_can_redo(!o.future.is_empty());
        w.set_selecting(matches!(o.drag, Drag::Select { .. } | Drag::Move { .. } | Drag::Resize { .. }));
        self.show_picked(o, k);
        let Some(r) = o.selection else {
            w.set_has_sel(false);
            w.set_show_annotated(false);
            return;
        };
        w.set_has_sel(true);
        w.set_sel_x(r.x / k);
        w.set_sel_y(r.y / k);
        w.set_sel_w(r.w / k);
        w.set_sel_h(r.h / k);
        let (_, _, pw, ph) = r.pixels();
        w.set_size_text(format!("{pw} x {ph}").into());
        let annotated = !o.shapes.is_empty() || o.drawing.is_some();
        w.set_show_annotated(annotated);
        if annotated {
            w.set_annotated(to_image(&self.render(o, true)));
        }
    }

    /// The picked shape's frame and handles, in the window's logical pixels.
    fn show_picked(&self, o: &Overlay, k: f32) {
        let w = &o.window;
        let shape = o.picked.and_then(|idx| o.shapes.get(idx));
        let Some(shape) = shape.filter(|_| o.drawing.is_none()) else {
            w.set_shape_picked(false);
            return;
        };
        w.set_shape_picked(true);
        if shape.has_end_points() {
            w.set_shape_kind(1);
            let (a, b) = (shape.points[0], *shape.points.last().unwrap_or(&shape.points[0]));
            w.set_p0x(a.0 / k);
            w.set_p0y(a.1 / k);
            w.set_p1x(b.0 / k);
            w.set_p1y(b.1 / k);
        } else if let Some(b) = shape.bounds(self.font.as_ref()) {
            w.set_shape_kind(0);
            w.set_shape_x(b.0 / k);
            w.set_shape_y(b.1 / k);
            w.set_shape_w((b.2 - b.0) / k);
            w.set_shape_h((b.3 - b.1) / k);
        }
    }

    /// The selection with its annotations (and the one being drawn, for the preview).
    fn render(&self, o: &Overlay, with_drawing: bool) -> Canvas {
        let r = o.selection.unwrap_or(Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 });
        let (x, y, w, h) = r.pixels();
        let base = o.image.crop(x, y, w, h);
        let mut shapes: Vec<&Shape> = o.shapes.iter().collect();
        if with_drawing {
            shapes.extend(o.drawing.iter());
        }
        annotate::render(&base, &shapes, (x as f32, y as f32), self.font.as_ref())
    }

    /// Ends the session: "copy", "save" or "close".
    fn finish(&self, i: usize, how: &str) {
        if self.closing.replace(true) {
            return;
        }
        let outcome = {
            let overlays = self.overlays.borrow();
            let selected = overlays.iter().find(|o| o.selection.is_some());
            match (how, selected) {
                ("copy", Some(o)) => Outcome::Copy(self.render(o, false)),
                ("save", Some(o)) => Outcome::Save(self.render(o, false), self.save_dir.clone()),
                // Enter or Ctrl+C with nothing selected takes the whole monitor.
                ("copy", None) => Outcome::Copy(overlays[i].image.clone()),
                ("save", None) => Outcome::Save(overlays[i].image.clone(), self.save_dir.clone()),
                _ => Outcome::Cancelled,
            }
        };
        self.close(outcome);
    }

    /// Hides every overlay and hands `outcome` to the tray app.
    fn close(&self, outcome: Outcome) {
        self.closing.set(true);
        let prefs = Prefs {
            tool: self.tool.get().index(),
            color: self.color.get(),
            stroke: self.stroke.get(),
            font_size: self.font_size.get(),
        };
        // Close after the current callback returns: the windows may still be dispatching it.
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(session) = SESSION.with(|s| s.borrow_mut().take()) {
                for o in session.overlays.borrow().iter() {
                    let _ = o.window.hide();
                    if cfg!(windows) {
                        POOL.with(|p| p.borrow_mut().push(o.window.clone_strong()));
                    }
                }
                #[cfg(target_os = "linux")]
                if let Some(previous) = session.previous_focus {
                    crate::x11_focus::restore(previous);
                }
            }
            crate::session_finished(outcome, prefs);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_points_normalises() {
        let r = Rect::from_points((10.0, 20.0), (4.0, 2.0));
        assert_eq!(r, Rect { x: 4.0, y: 2.0, w: 6.0, h: 18.0 });
    }

    #[test]
    fn clip_and_keep_inside() {
        let r = Rect { x: -5.0, y: 90.0, w: 20.0, h: 20.0 };
        assert_eq!(r.clip(100.0, 100.0), Rect { x: 0.0, y: 90.0, w: 15.0, h: 10.0 });
        assert_eq!(r.keep_inside(100.0, 100.0), Rect { x: 0.0, y: 80.0, w: 20.0, h: 20.0 });
    }

    #[test]
    fn edges_and_corners_are_grabbed() {
        let r = Rect { x: 10.0, y: 10.0, w: 100.0, h: 50.0 };
        assert_eq!(r.edges_at((10.0, 10.0), 4.0), LEFT | TOP);
        assert_eq!(r.edges_at((110.0, 60.0), 4.0), RIGHT | BOTTOM);
        assert_eq!(r.edges_at((60.0, 58.0), 4.0), BOTTOM);
        assert_eq!(r.edges_at((60.0, 30.0), 4.0), 0, "the middle moves, not resizes");
        assert_eq!(r.edges_at((200.0, 10.0), 4.0), 0);
    }

    #[test]
    fn resizing_past_the_opposite_edge_flips() {
        let r = Rect { x: 10.0, y: 10.0, w: 20.0, h: 20.0 };
        assert_eq!(r.resized(RIGHT, 5.0, 0.0), Rect { x: 10.0, y: 10.0, w: 25.0, h: 20.0 });
        assert_eq!(r.resized(LEFT, 30.0, 0.0), Rect { x: 30.0, y: 10.0, w: 10.0, h: 20.0 });
    }

    #[test]
    fn pixels_are_whole_and_never_empty() {
        assert_eq!(Rect { x: 1.4, y: 1.6, w: 0.1, h: 0.1 }.pixels(), (1, 2, 1, 1));
        assert_eq!(Rect { x: 0.5, y: 0.0, w: 9.6, h: 3.0 }.pixels(), (1, 0, 9, 3));
    }
}

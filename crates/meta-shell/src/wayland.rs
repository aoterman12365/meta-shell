//! Minimal Wayland layer-shell backend for Slint.
//!
//! Uses `smithay-client-toolkit` for the protocol bindings and Slint's public
//! `renderer-software` (`MinimalSoftwareWindow`) for layout/painting. Every surface is
//! a `zwlr_layer_surface_v1` on `wl_shm` (Argb8888, 1x buffer scale).

use slint::platform::software_renderer::{
    PhysicalRegion, PremultipliedRgbaColor, RepaintBufferType, SoftwareRenderer,
};
use i_slint_core::cursor::MouseCursorInner;
use i_slint_core::items::BuiltInMouseCursor;
use i_slint_core::window::WindowAdapterInternal;
use slint::platform::{
    EventLoopProxy, Platform, PlatformError, PointerEventButton, Renderer, WindowAdapter,
    WindowEvent, WindowProperties,
};
use slint::{LogicalPosition, LogicalSize, PhysicalSize, Window, WindowSize};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::wl_output::{Transform, WlOutput};
use smithay_client_toolkit::reexports::client::protocol::wl_pointer;
use smithay_client_toolkit::reexports::client::protocol::wl_seat;
use smithay_client_toolkit::reexports::protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1};
use smithay_client_toolkit::reexports::client::protocol::wl_shm;
use smithay_client_toolkit::reexports::client::protocol::wl_surface;
use smithay_client_toolkit::reexports::client::{Connection, EventQueue, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::registry_handlers;
use smithay_client_toolkit::seat::pointer::cursor_shape::CursorShapeManager;
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer as WlrLayer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Overlay,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Anchors {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

impl Anchors {
    pub const TOP_EDGE: Self = Self { top: true, bottom: false, left: true, right: true };

    fn to_sctk(self) -> Anchor {
        let mut a = Anchor::empty();
        if self.top {
            a |= Anchor::TOP;
        }
        if self.bottom {
            a |= Anchor::BOTTOM;
        }
        if self.left {
            a |= Anchor::LEFT;
        }
        if self.right {
            a |= Anchor::RIGHT;
        }
        a
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Margins {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowSpec {
    pub namespace: String,
    pub layer: Layer,
    pub anchors: Anchors,
    pub margins: Margins,
    pub exclusive_zone: i32,
    pub click_through: bool,
    pub output: Option<u32>,
}

/// Render surfaces at 2x and tell the compositor via wl_surface.set_buffer_scale(2),
/// like the original meta-shell (RENDER_SCALE = 2), so text and icons stay sharp.
const SURFACE_SCALE: f32 = 2.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CursorShape {
    Default,
    Pointer,
}

#[derive(Clone, Debug)]
pub struct OutputInfo {
    pub id: u32,
    pub logical_width: i32,
    pub logical_height: i32,
}

struct WaylandWindow {
    cursor_shape: Rc<Cell<CursorShape>>,
    window: Window,
    renderer: SoftwareRenderer,
    needs_redraw: Cell<bool>,
    spec: RefCell<WindowSpec>,
    size: Cell<PhysicalSize>,
    preferred: Cell<(u32, u32)>,
    visible: Cell<bool>,
    mapped: Cell<bool>,
    configured: Cell<bool>,
    requested_size: Cell<(u32, u32)>,
    current_size: Cell<(u32, u32)>,
    layer: RefCell<Option<LayerSurface>>,
    pixels: RefCell<Vec<PremultipliedRgbaColor>>,
    force_full: Cell<bool>,
}

impl WaylandWindow {
    fn new(spec: WindowSpec, cursor_shape: Rc<Cell<CursorShape>>) -> Rc<Self> {
        Rc::new_cyclic(|weak| {
            let window = Window::new(weak.clone());
            window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: SURFACE_SCALE });
            Self {
                cursor_shape,
                window,
                renderer: SoftwareRenderer::new_with_repaint_buffer_type(RepaintBufferType::ReusedBuffer),
                needs_redraw: Cell::new(false),
                spec: RefCell::new(spec),
                size: Cell::new(PhysicalSize::default()),
                preferred: Cell::new((1, 1)),
                visible: Cell::new(false),
                mapped: Cell::new(false),
                configured: Cell::new(false),
                requested_size: Cell::new((0, 0)),
                current_size: Cell::new((0, 0)),
                layer: RefCell::new(None),
                pixels: RefCell::new(Vec::new()),
                force_full: Cell::new(true),
            }
        })
    }

    fn draw_if_needed(&self, render: impl FnOnce(&SoftwareRenderer) -> PhysicalRegion) -> Option<PhysicalRegion> {
        if self.needs_redraw.replace(false) {
            if self.force_full.replace(false) {
                // Reusing a buffer is only valid when the backing pixels are preserved. After
                // a (re)map or resize the window content is new, so repaint everything once.
                self.renderer.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
                let region = render(&self.renderer);
                self.renderer.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
                Some(region)
            } else {
                Some(render(&self.renderer))
            }
        } else {
            None
        }
    }

    fn resize_logical(&self, width: u32, height: u32) {
        if self.current_size.get() == (width, height) && self.size.get() != PhysicalSize::default() {
            return;
        }
        if (self.window().scale_factor() - SURFACE_SCALE).abs() > 0.01 {
            self.window().dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: SURFACE_SCALE });
        }
        self.current_size.set((width, height));
        let sf = SURFACE_SCALE;
        self.size.set(PhysicalSize::new(
            (width as f32 * sf).round().max(1.0) as u32,
            (height as f32 * sf).round().max(1.0) as u32,
        ));
        self.window().dispatch_event(WindowEvent::Resized {
            size: LogicalSize::new(width as f32, height as f32),
        });
    }

    fn matches_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.layer
            .borrow()
            .as_ref()
            .is_some_and(|layer| layer.wl_surface() == surface)
    }
}

impl WindowAdapter for WaylandWindow {
    fn window(&self) -> &Window {
        &self.window
    }

    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }

    fn size(&self) -> PhysicalSize {
        self.size.get()
    }

    fn set_size(&self, size: WindowSize) {
        let sf = SURFACE_SCALE;
        self.size.set(size.to_physical(sf));
        self.window().dispatch_event(WindowEvent::Resized { size: size.to_logical(sf) });
    }

    fn request_redraw(&self) {
        self.needs_redraw.set(true);
    }

    fn set_visible(&self, visible: bool) -> Result<(), PlatformError> {
        self.visible.set(visible);
        Ok(())
    }

    fn update_window_properties(&self, properties: WindowProperties<'_>) {
        let c = properties.layout_constraints();
        let w = c.preferred.width.max(1.0).ceil() as u32;
        let h = c.preferred.height.max(1.0).ceil() as u32;
        self.preferred.set((w.max(1), h.max(1)));
    }

    fn internal(&self, _: i_slint_core::InternalToken) -> Option<&dyn WindowAdapterInternal> {
        Some(self)
    }
}

impl WindowAdapterInternal for WaylandWindow {
    fn set_mouse_cursor(&self, cursor: MouseCursorInner) {
        let shape = match cursor {
            MouseCursorInner::BuiltIn(BuiltInMouseCursor::Pointer) => CursorShape::Pointer,
            _ => CursorShape::Default,
        };
        self.cursor_shape.set(shape);
    }
}

fn requested_size(spec: &WindowSpec, preferred: (u32, u32)) -> (u32, u32) {
    let width = if spec.anchors.left && spec.anchors.right { 0 } else { preferred.0.max(1) };
    let height = if spec.anchors.top && spec.anchors.bottom { 0 } else { preferred.1.max(1) };
    (width, height)
}

struct HostState {
    conn: Connection,
    qh: QueueHandle<HostState>,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    registry: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    pointer: Option<wl_pointer::WlPointer>,
    cursor_manager: Option<CursorShapeManager>,
    shape_device: Option<WpCursorShapeDeviceV1>,
    pointer_serial: Option<u32>,
    cursor_shape: Rc<Cell<CursorShape>>,
    osd_hover: Rc<Cell<bool>>,
    hot_edge_hover: Rc<Cell<bool>>,
    hotspot_hover: Rc<Cell<bool>>,
    pool: SlotPool,
    pending: VecDeque<WindowSpec>,
    windows: Vec<Rc<WaylandWindow>>,
}

impl HostState {
    fn outputs(&self) -> Vec<OutputInfo> {
        self.output_state
            .outputs()
            .filter_map(|output| {
                let info = self.output_state.info(&output)?;
                let (w, h) = match info.logical_size {
                    Some(s) => s,
                    None => {
                        let mode = info.modes.first().map(|m| (m.dimensions.0, m.dimensions.1)).unwrap_or((1920, 1080));
                        let scale = info.scale_factor.max(1);
                        (mode.0 / scale, mode.1 / scale)
                    }
                };
                Some(OutputInfo {
                    id: info.id,
                    logical_width: w,
                    logical_height: h,
                })
            })
            .collect()
    }

    fn output_for(&self, id: Option<u32>) -> Option<WlOutput> {
        let id = id?;
        self.output_state
            .outputs()
            .find(|output| self.output_state.info(output).is_some_and(|info| info.id == id))
    }

    fn fallback_size(&self, spec: &WindowSpec, preferred: (u32, u32)) -> (u32, u32) {
        let mut w = preferred.0.max(1);
        let mut h = preferred.1.max(1);
        if let Some(id) = spec.output {
            if let Some(info) = self.outputs().into_iter().find(|o| o.id == id) {
                if spec.anchors.left && spec.anchors.right && w <= 1 {
                    w = info.logical_width.max(1) as u32;
                }
                if spec.anchors.top && spec.anchors.bottom && h <= 1 {
                    h = info.logical_height.max(1) as u32;
                }
            }
        }
        (w, h)
    }

    fn process_windows(&mut self) {
        let windows = self.windows.clone();
        for win in windows {
            let shown = win.visible.get();
            if shown && !win.mapped.get() {
                self.map_window(&win);
            } else if !shown && win.mapped.get() {
                self.unmap_window(&win);
            }
            if shown && win.mapped.get() && win.configured.get() {
                let spec = win.spec.borrow().clone();
                let desired = requested_size(&spec, win.preferred.get());
                if desired != win.requested_size.get() {
                    if let Some(layer) = win.layer.borrow().as_ref() {
                        layer.set_size(desired.0, desired.1);
                        layer.wl_surface().commit();
                    }
                    win.requested_size.set(desired);
                    win.configured.set(false);
                }
            }
        }
    }

    fn map_window(&mut self, win: &Rc<WaylandWindow>) {
        let spec = win.spec.borrow().clone();
        let preferred = win.preferred.get();
        // Like the original frontend, always create a fresh layer surface for a new show.
        *win.layer.borrow_mut() = None;
        let surface = self.compositor.create_surface(&self.qh);
        surface.set_buffer_scale(SURFACE_SCALE as i32);
        let output = self.output_for(spec.output);
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            match spec.layer {
                Layer::Overlay => WlrLayer::Overlay,
            },
            Some(spec.namespace.clone()),
            output.as_ref(),
        );
        layer.set_anchor(spec.anchors.to_sctk());
        layer.set_margin(spec.margins.top, spec.margins.right, spec.margins.bottom, spec.margins.left);
        layer.set_exclusive_zone(spec.exclusive_zone);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        if spec.click_through {
            if let Ok(region) = smithay_client_toolkit::compositor::Region::new(&self.compositor) {
                layer.wl_surface().set_input_region(Some(region.wl_region()));
            }
        }
        let desired = requested_size(&spec, preferred);
        layer.set_size(desired.0, desired.1);
        layer.wl_surface().commit();
        win.requested_size.set(desired);
        *win.layer.borrow_mut() = Some(layer);
        win.mapped.set(true);
        win.configured.set(false);
        win.current_size.set((0, 0));
        win.force_full.set(true);
    }

    fn unmap_window(&mut self, win: &Rc<WaylandWindow>) {
        // Drop the layer surface entirely (destroys the wl_surface), matching the
        // original frontend's destroy_surface/create_surface lifecycle.
        *win.layer.borrow_mut() = None;
        win.mapped.set(false);
        win.configured.set(false);
        win.current_size.set((0, 0));
        win.pixels.borrow_mut().clear();
        win.force_full.set(true);
    }

    fn render_windows(&mut self) {
        let windows = self.windows.clone();
        for win in windows {
            if !win.visible.get() || !win.mapped.get() || !win.configured.get() {
                continue;
            }
            let (logical_w, logical_h) = win.current_size.get();
            if logical_w == 0 || logical_h == 0 {
                continue;
            }
            let sf = win.window().scale_factor().max(1.0);
            let w = (logical_w as f32 * sf).round().max(1.0) as u32;
            let h = (logical_h as f32 * sf).round().max(1.0) as u32;
            let len = w as usize * h as usize;
            let rendered = {
                let mut pixels = win.pixels.borrow_mut();
                if pixels.len() != len {
                    pixels.clear();
                    pixels.resize(len, PremultipliedRgbaColor { red: 0, green: 0, blue: 0, alpha: 0 });
                    win.force_full.set(true);
                }
                // Partial rendering: only items whose properties changed are repainted into the
                // persistent backing buffer. The complete backing buffer is then copied into the
                // (possibly different) shm slot so no stale pixels from older frames survive.
                win.draw_if_needed(|renderer| renderer.render(&mut pixels[..], w as usize))
            };
            let Some(region) = rendered else { continue };
            let Some(layer) = win.layer.borrow().clone() else { continue };
            let stride = w as i32 * 4;
            match self.pool.create_buffer(w as i32, h as i32, stride, wl_shm::Format::Argb8888) {
                Ok((buffer, canvas)) => {
                    if region.iter().next().is_none() {
                        continue;
                    }
                    {
                        let pixels = win.pixels.borrow();
                        let row_px = w as usize;
                        for y in 0..h as usize {
                            let start = y * row_px;
                            let src = &pixels[start..start + row_px];
                            let dst = &mut canvas[start * 4..(start + row_px) * 4];
                            for (chunk, p) in dst.chunks_exact_mut(4).zip(src.iter()) {
                                chunk[0] = p.blue;
                                chunk[1] = p.green;
                                chunk[2] = p.red;
                                chunk[3] = p.alpha;
                            }
                        }
                    }
                    let surface = layer.wl_surface();
                    surface.damage_buffer(0, 0, w as i32, h as i32);
                    if buffer.attach_to(surface).is_ok() {
                        surface.commit();
                    }
                }
                Err(e) => log::warn!("cannot allocate shm buffer {w}x{h}: {e}"),
            }
        }
    }

    fn apply_cursor(&self) {
        let (Some(device), Some(serial)) = (&self.shape_device, self.pointer_serial) else {
            return;
        };
        let shape = match self.cursor_shape.get() {
            CursorShape::Pointer => Shape::Pointer,
            CursorShape::Default => Shape::Default,
        };
        device.set_shape(serial, shape);
    }

    fn dispatch_pointer(&mut self, events: &[PointerEvent]) {
        use PointerEventKind::*;
        for event in events {
            if let Enter { serial } = event.kind {
                self.pointer_serial = Some(serial);
            }
            let Some(win) = self
                .windows
                .iter()
                .find(|w| w.matches_surface(&event.surface))
                .cloned()
            else {
                continue;
            };
            let ns = win.spec.borrow().namespace.clone();
            let hover = match &event.kind {
                Enter { .. } | Motion { .. } => Some(true),
                Leave { .. } => Some(false),
                _ => None,
            };
            if let Some(hover) = hover {
                match ns.as_str() {
                    "meta-shell" => self.osd_hover.set(hover),
                    "meta-shell-hotedge" => self.hot_edge_hover.set(hover),
                    "meta-shell-bar-hotspot" => self.hotspot_hover.set(hover),
                    _ => {}
                }
            }
            let position = LogicalPosition::new(event.position.0 as f32, event.position.1 as f32);
            let button = |b: u32| match b {
                0x110 => PointerEventButton::Left,
                0x111 => PointerEventButton::Right,
                0x112 => PointerEventButton::Middle,
                0x113 => PointerEventButton::Back,
                0x114 => PointerEventButton::Forward,
                _ => PointerEventButton::Other,
            };
            let window_event = match &event.kind {
                Enter { .. } | Motion { .. } => WindowEvent::PointerMoved { position },
                Leave { .. } => WindowEvent::PointerExited,
                Press { button: b, .. } => {
                    WindowEvent::PointerPressed { position, button: button(*b) }
                }
                Release { button: b, .. } => {
                    WindowEvent::PointerReleased { position, button: button(*b) }
                }
                Axis { horizontal, vertical, .. } => WindowEvent::PointerScrolled {
                    position,
                    delta_x: if horizontal.absolute == 0.0 { 0.0 } else { -horizontal.absolute as f32 },
                    delta_y: if vertical.absolute == 0.0 { 0.0 } else { -vertical.absolute as f32 },
                },
            };
            win.window().dispatch_event(window_event);
        }
        self.apply_cursor();
    }
}

impl ProvidesRegistryState for HostState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(HostState);
delegate_dispatch2!(HostState);

impl ShmHandler for HostState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl OutputHandler for HostState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl CompositorHandler for HostState {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl LayerShellHandler for HostState {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(win) = self.windows.iter().find(|w| w.matches_surface(layer.wl_surface())) {
            log::warn!("compositor closed {}", win.spec.borrow().namespace);
            win.visible.set(false);
            win.mapped.set(false);
            win.configured.set(false);
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let Some(win) = self
            .windows
            .iter()
            .find(|w| w.matches_surface(layer.wl_surface()))
            .cloned()
        else {
            return;
        };
        let spec = win.spec.borrow().clone();
        let preferred = win.preferred.get();
        let fallback = self.fallback_size(&spec, preferred);
        let mut w = configure.new_size.0;
        let mut h = configure.new_size.1;
        if w == 0 {
            w = fallback.0;
        }
        if h == 0 {
            h = fallback.1;
        }
        win.resize_logical(w.max(1), h.max(1));
        win.configured.set(true);
        win.force_full.set(true);
        win.window().request_redraw();
    }
}

impl SeatHandler for HostState {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            if let Ok(pointer) = self.seat_state.get_pointer(qh, &seat) {
                if let Some(manager) = &self.cursor_manager {
                    self.shape_device = Some(manager.get_shape_device(&pointer, qh));
                }
                self.pointer = Some(pointer);
            }
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            if let Some(pointer) = self.pointer.take() {
                pointer.release();
            }
            self.shape_device = None;
            self.pointer_serial = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for HostState {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        self.dispatch_pointer(events);
    }
}

struct ProxyState {
    queue: Mutex<VecDeque<Box<dyn FnOnce() + Send>>>,
    quit: AtomicBool,
    pipe_read: RawFd,
    pipe_write: RawFd,
}

#[derive(Clone)]
struct ProxyHandle {
    inner: Arc<ProxyState>,
}

impl ProxyHandle {
    fn wake(&self) {
        let byte = 1u8;
        unsafe {
            libc::write(self.inner.pipe_write, &byte as *const u8 as *const libc::c_void, 1);
        }
    }
    fn run_events(&self) {
        loop {
            let next = self.inner.queue.lock().ok().and_then(|mut q| q.pop_front());
            let Some(event) = next else { break };
            event();
        }
    }
    fn drain_pipe(&self) {
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe {
                libc::read(self.inner.pipe_read, buf.as_mut_ptr() as *mut libc::c_void, buf.len())
            };
            if n <= 0 {
                break;
            }
        }
    }
}

impl EventLoopProxy for ProxyHandle {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        self.inner.quit.store(true, Ordering::SeqCst);
        self.wake();
        Ok(())
    }
    fn invoke_from_event_loop(&self, event: Box<dyn FnOnce() + Send>) -> Result<(), slint::EventLoopError> {
        if self.inner.quit.load(Ordering::SeqCst) {
            return Err(slint::EventLoopError::EventLoopTerminated);
        }
        if let Ok(mut q) = self.inner.queue.lock() {
            q.push_back(event);
        }
        self.wake();
        Ok(())
    }
}

struct WaylandPlatform {
    host: Rc<RefCell<HostState>>,
    conn: Connection,
    queue: RefCell<Option<EventQueue<HostState>>>,
    proxy: ProxyHandle,
}

impl Platform for WaylandPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let spec = self
            .host
            .borrow_mut()
            .pending
            .pop_front()
            .ok_or_else(|| PlatformError::from("no window specification prepared"))?;
        let cursor_shape = self.host.borrow().cursor_shape.clone();
        let window = WaylandWindow::new(spec, cursor_shape);
        self.host.borrow_mut().windows.push(window.clone());
        Ok(window)
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(self.proxy.clone()))
    }

    fn run_event_loop(&self) -> Result<(), PlatformError> {
        loop {
            if self.proxy.inner.quit.load(Ordering::SeqCst) {
                break;
            }
            self.proxy.run_events();
            {
                let mut state = self.host.borrow_mut();
                let mut queue = self.queue.borrow_mut();
                if let Some(queue) = queue.as_mut() {
                    if let Err(e) = queue.dispatch_pending(&mut *state) {
                        log::warn!("wayland dispatch error: {e}");
                    }
                }
                let _ = state.conn.flush();
            }
            slint::platform::update_timers_and_animations();
            self.proxy.run_events();
            {
                let mut state = self.host.borrow_mut();
                state.process_windows();
                state.render_windows();
                let _ = state.conn.flush();
            }
            let timeout = slint::platform::duration_until_next_timer_update()
                .unwrap_or(Duration::from_millis(50))
                .min(Duration::from_millis(50));
            let timeout_ms = timeout.as_millis().clamp(1, 1000) as i32;
            let mut notify = false;
            {
                let queue = self.queue.borrow();
                let Some(queue) = queue.as_ref() else { continue };
                let Some(guard) = queue.prepare_read() else {
                    std::thread::sleep(timeout);
                    continue;
                };
                let wl_fd = self.conn.as_fd().as_raw_fd();
                let mut fds = [
                    libc::pollfd { fd: wl_fd, events: libc::POLLIN, revents: 0 },
                    libc::pollfd {
                        fd: self.proxy.inner.pipe_read,
                        events: libc::POLLIN,
                        revents: 0,
                    },
                ];
                let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout_ms) };
                if rc > 0 && fds[0].revents != 0 {
                    match guard.read() {
                        Ok(_) => {}
                        Err(e) => {
                            log::warn!("wayland read error: {e}");
                            break;
                        }
                    }
                } else {
                    drop(guard);
                }
                if rc > 0 && fds[1].revents != 0 {
                    self.proxy.drain_pipe();
                    notify = true;
                }
            }
            if notify {
                self.proxy.run_events();
            }
        }
        Ok(())
    }
}

/// Frontend handle to the running Wayland host.
#[derive(Clone)]
pub struct Host {
    state: Rc<RefCell<HostState>>,
}

impl Host {
    pub fn outputs(&self) -> Vec<OutputInfo> {
        self.state.borrow().outputs()
    }

    /// Queues the layer-shell description for the next `Component::new()`.
    pub fn prepare_window(&self, spec: WindowSpec) {
        self.state.borrow_mut().pending.push_back(spec);
    }

    /// Replaces the layer-shell description of an existing window; a mapped surface is
    /// recreated on the next loop iteration.
    pub fn update_spec(&self, namespace: &str, spec: WindowSpec) {
        let mut state = self.state.borrow_mut();
        let windows = state.windows.clone();
        let Some(win) = windows.iter().find(|w| w.spec.borrow().namespace == namespace) else {
            return;
        };
        if *win.spec.borrow() == spec {
            return;
        }
        *win.spec.borrow_mut() = spec;
        if win.mapped.get() {
            state.unmap_window(win);
        }
    }

    /// Returns (pointer over OSD, over hot edge, over bar hotspot).
    pub fn pointer_targets(&self) -> (bool, bool, bool) {
        let state = self.state.borrow();
        (
            state.osd_hover.get(),
            state.hot_edge_hover.get(),
            state.hotspot_hover.get(),
        )
    }
}

pub fn init() -> Result<Host, PlatformError> {
    let conn = Connection::connect_to_env()
        .map_err(|e| PlatformError::from(format!("cannot connect to Wayland: {e}")))?;
    let (globals, mut queue) = registry_queue_init::<HostState>(&conn)
        .map_err(|e| PlatformError::from(format!("wayland registry: {e}")))?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)
        .map_err(|e| PlatformError::from(format!("wl_compositor: {e}")))?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| PlatformError::from(format!("wl_shm: {e}")))?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .map_err(|e| PlatformError::from(format!("zwlr_layer_shell_v1 unavailable: {e}")))?;
    let cursor_manager = CursorShapeManager::bind(&globals, &qh).ok();
    let registry = RegistryState::new(&globals);
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);
    let pool = SlotPool::new(64 * 64 * 4, &shm)
        .map_err(|e| PlatformError::from(format!("shm pool: {e}")))?;

    let (pipe_read, pipe_write) = {
        let mut fds = [0i32; 2];
        let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) };
        if rc != 0 {
            return Err(PlatformError::from("cannot create wake pipe"));
        }
        (fds[0], fds[1])
    };
    let proxy = ProxyHandle {
        inner: Arc::new(ProxyState {
            queue: Mutex::new(VecDeque::new()),
            quit: AtomicBool::new(false),
            pipe_read,
            pipe_write,
        }),
    };

    let mut state = HostState {
        conn: conn.clone(),
        qh,
        compositor,
        shm,
        layer_shell,
        registry,
        output_state,
        seat_state,
        pointer: None,
        cursor_manager,
        shape_device: None,
        pointer_serial: None,
        cursor_shape: Rc::new(Cell::new(CursorShape::Default)),
        osd_hover: Rc::new(Cell::new(false)),
        hot_edge_hover: Rc::new(Cell::new(false)),
        hotspot_hover: Rc::new(Cell::new(false)),
        pool,
        pending: VecDeque::new(),
        windows: Vec::new(),
    };
    // Populate outputs and seat capabilities before handing the loop to Slint.
    let _ = queue.roundtrip(&mut state);
    let _ = state.conn.flush();

    let host = Rc::new(RefCell::new(state));
    let platform = WaylandPlatform {
        host: host.clone(),
        conn,
        queue: RefCell::new(Some(queue)),
        proxy,
    };
    slint::platform::set_platform(Box::new(platform))
        .map_err(|e| PlatformError::from(format!("cannot install Slint platform: {e}")))?;
    Ok(Host { state: host })
}

use std::collections::HashSet;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_region, wl_seat, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1, zwp_keyboard_shortcuts_inhibitor_v1,
};
use wayland_protocols::wp::pointer_constraints::zv1::client::{
    zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use wayland_protocols::wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1;
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1, zwlr_layer_surface_v1,
};

use crate::media::{CapturedInput, CapturedInputQueue};

const US_POSITION_KEYS: [u16; 128] = [
    0x00, 0x00, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x30, 0xbd, 0xbb, 0x00, 0x00,
    0x51, 0x57, 0x45, 0x52, 0x54, 0x59, 0x55, 0x49, 0x4f, 0x50, 0xdb, 0xdd, 0x00, 0x00, 0x41, 0x53,
    0x44, 0x46, 0x47, 0x48, 0x4a, 0x4b, 0x4c, 0xba, 0xde, 0xc0, 0x00, 0xdc, 0x5a, 0x58, 0x43, 0x56,
    0x42, 0x4e, 0x4d, 0xbc, 0xbe, 0xbf, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xe2, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

struct WlState {
    compositor: Option<wl_compositor::WlCompositor>,
    surface: Option<wl_surface::WlSurface>,
    layer_surface: Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1>,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    xdg_toplevel: Option<xdg_toplevel::XdgToplevel>,
    viewport: Option<wp_viewport::WpViewport>,
    region: Option<wl_region::WlRegion>,
    empty_region: Option<wl_region::WlRegion>,
    blank_buffer: Option<wl_buffer::WlBuffer>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    constraints: Option<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1>,
    relative_manager: Option<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1>,
    inhibit_manager: Option<zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1>,
    locked_pointer: Option<zwp_locked_pointer_v1::ZwpLockedPointerV1>,
    relative_pointer: Option<zwp_relative_pointer_v1::ZwpRelativePointerV1>,
    inhibitor: Option<zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1>,
    configured: (u32, u32),
    capture_enabled: bool,
    modifiers: u32,
    pressed: HashSet<u32>,
    residual_x: f64,
    residual_y: f64,
    axis_x: f64,
    axis_y: f64,
    saw_value120: bool,
    wheel_x: i32,
    wheel_y: i32,
    queue: Arc<CapturedInputQueue>,
    stop: Arc<AtomicBool>,
}

impl WlState {
    fn new(queue: Arc<CapturedInputQueue>, stop: Arc<AtomicBool>) -> Self {
        Self {
            compositor: None,
            surface: None,
            layer_surface: None,
            xdg_surface: None,
            xdg_toplevel: None,
            viewport: None,
            region: None,
            empty_region: None,
            blank_buffer: None,
            seat: None,
            keyboard: None,
            pointer: None,
            constraints: None,
            relative_manager: None,
            inhibit_manager: None,
            locked_pointer: None,
            relative_pointer: None,
            inhibitor: None,
            configured: (0, 0),
            capture_enabled: true,
            modifiers: 0,
            pressed: HashSet::new(),
            residual_x: 0.0,
            residual_y: 0.0,
            axis_x: 0.0,
            axis_y: 0.0,
            saw_value120: false,
            wheel_x: 0,
            wheel_y: 0,
            queue,
            stop,
        }
    }

    fn release_all_keys(&mut self) {
        for &scancode in &self.pressed {
            if let Some(virtual_key) = virtual_key(scancode) {
                self.queue.push(CapturedInput::Key {
                    virtual_key,
                    modifiers: 0,
                    pressed: false,
                });
            }
        }
        self.pressed.clear();
    }

    fn release_captures(&mut self) {
        if let Some(locked) = self.locked_pointer.take() {
            locked.destroy();
        }
        if let Some(relative) = self.relative_pointer.take() {
            relative.destroy();
        }
        if let Some(inhibitor) = self.inhibitor.take() {
            inhibitor.destroy();
        }
        self.release_all_keys();
    }

    fn set_capture(&mut self, enabled: bool, qh: &QueueHandle<Self>) {
        self.capture_enabled = enabled;
        if !enabled {
            self.release_captures();
            if let Some(layer) = &self.layer_surface {
                layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
            }
            if let Some(surface) = &self.surface {
                if let Some(region) = &self.empty_region {
                    surface.set_input_region(Some(region));
                }
                surface.commit();
            }
            eprintln!("[wl-input] capture disabled");
            return;
        }
        eprintln!("[wl-input] capture enabled");
        if let Some(layer) = &self.layer_surface {
            layer.set_keyboard_interactivity(
                zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
            );
        }
        if let Some(surface) = &self.surface {
            if let Some(region) = &self.region {
                surface.set_input_region(Some(region));
            }
            surface.commit();
        }
        self.acquire_inhibitor(qh);
        self.acquire_pointer_locks(qh);
    }

    fn acquire_inhibitor(&mut self, qh: &QueueHandle<Self>) {
        if self.inhibitor.is_some() || !self.capture_enabled {
            return;
        }
        if let (Some(manager), Some(surface), Some(seat)) = (
            &self.inhibit_manager,
            &self.surface,
            &self.seat,
        ) {
            let inhibitor = manager.inhibit_shortcuts(surface, seat, qh, ());
            self.inhibitor = Some(inhibitor);
            eprintln!("[wl-input] shortcut inhibitor requested");
        }
    }

    fn acquire_pointer_locks(&mut self, qh: &QueueHandle<Self>) {
        if !self.capture_enabled || self.locked_pointer.is_some() {
            return;
        }
        if let (Some(constraints), Some(relative_manager), Some(surface), Some(pointer)) = (
            &self.constraints,
            &self.relative_manager,
            &self.surface,
            &self.pointer,
        ) {
            let locked = constraints.lock_pointer(
                surface,
                pointer,
                None,
                zwp_pointer_constraints_v1::Lifetime::Persistent,
                qh,
                (),
            );
            let relative = relative_manager.get_relative_pointer(pointer, qh, ());
            self.locked_pointer = Some(locked);
            self.relative_pointer = Some(relative);
            eprintln!("[wl-input] pointer lock and relative motion requested");
        }
    }

    fn process_key(&mut self, scancode: u32, key_state: WEnum<wl_keyboard::KeyState>, qh: &QueueHandle<Self>) {
        let pressed = matches!(key_state, WEnum::Value(wl_keyboard::KeyState::Pressed));
        let vk = virtual_key(scancode);
        if pressed && vk == Some(0x47) && (self.modifiers & 0x06) == 0x06 {
            self.set_capture(!self.capture_enabled, qh);
            return;
        }
        if !self.capture_enabled {
            return;
        }
        if pressed {
            self.pressed.insert(scancode);
        } else if !self.pressed.remove(&scancode) {
            return;
        }
        if let Some(virtual_key) = vk {
            self.queue.push(CapturedInput::Key {
                virtual_key,
                modifiers: wire_modifiers(self.modifiers, virtual_key),
                pressed,
            });
        }
    }
}

fn virtual_key(scancode: u32) -> Option<u16> {
    let vk = US_POSITION_KEYS.get(scancode as usize).copied().unwrap_or(0);
    (vk != 0).then_some(vk)
}

fn wire_modifiers(state: u32, virtual_key: u16) -> u16 {
    let mut bits = 0_u16;
    if state & 0x01 != 0 && !matches!(virtual_key, 0xa0 | 0xa1) {
        bits |= 0x01;
    }
    if state & 0x04 != 0 && virtual_key != 0xa2 {
        bits |= 0x02;
    }
    if state & 0x08 != 0 && virtual_key != 0xa4 {
        bits |= 0x04;
    }
    if state & 0x40 != 0 && !matches!(virtual_key, 0x5b | 0x5c) {
        bits |= 0x08;
    }
    if state & 0x80 != 0 {
        bits |= 0x06;
    }
    bits
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for WlState {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for WlState {
    fn event(_: &mut Self, _: &wl_compositor::WlCompositor, _: wl_compositor::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_surface::WlSurface, ()> for WlState {
    fn event(_: &mut Self, _: &wl_surface::WlSurface, _: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_region::WlRegion, ()> for WlState {
    fn event(_: &mut Self, _: &wl_region::WlRegion, _: wl_region::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_buffer::WlBuffer, ()> for WlState {
    fn event(_: &mut Self, _: &wl_buffer::WlBuffer, _: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wp_viewporter::WpViewporter, ()> for WlState {
    fn event(_: &mut Self, _: &wp_viewporter::WpViewporter, _: wp_viewporter::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wp_viewport::WpViewport, ()> for WlState {
    fn event(_: &mut Self, _: &wp_viewport::WpViewport, _: wp_viewport::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1, ()> for WlState {
    fn event(_: &mut Self, _: &wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1, _: wp_single_pixel_buffer_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<zwlr_layer_shell_v1::ZwlrLayerShellV1, ()> for WlState {
    fn event(_: &mut Self, _: &zwlr_layer_shell_v1::ZwlrLayerShellV1, _: zwlr_layer_shell_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for WlState {
    fn event(
        state: &mut Self,
        proxy: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            proxy.ack_configure(serial);
            state.configured = (width, height);
            if let (Some(surface), Some(viewport), Some(buffer), Some(region)) = (
                &state.surface,
                &state.viewport,
                &state.blank_buffer,
                &state.region,
            ) {
                viewport.set_destination(width as i32, height as i32);
                region.add(0, 0, width as i32, height as i32);
                surface.attach(Some(buffer), 0, 0);
                surface.set_input_region(Some(region));
                surface.commit();
                eprintln!("[wl-input] overlay configured {width}x{height}");
                if state.capture_enabled {
                    state.acquire_inhibitor(qh);
                }
            }
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for WlState {
    fn event(
        _: &mut Self,
        proxy: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            proxy.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for WlState {
    fn event(
        state: &mut Self,
        proxy: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            proxy.ack_configure(serial);
            if let (Some(surface), Some(viewport), Some(buffer), Some(region)) = (
                &state.surface,
                &state.viewport,
                &state.blank_buffer,
                &state.region,
            ) {
                let (width, height) = state.configured;
                if width > 0 && height > 0 {
                    viewport.set_destination(width as i32, height as i32);
                    region.add(0, 0, width as i32, height as i32);
                }
                surface.attach(Some(buffer), 0, 0);
                surface.set_input_region(Some(region));
                surface.commit();
                eprintln!("[wl-input] toplevel overlay configured {width}x{height}");
                if state.capture_enabled {
                    state.acquire_inhibitor(qh);
                }
            }
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for WlState {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Configure { width, height, .. } = event {
            state.configured = (width as u32, height as u32);
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for WlState {
    fn event(
        state: &mut Self,
        proxy: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
        if let WEnum::Value(capabilities) = capabilities {
            if capabilities.contains(wl_seat::Capability::Keyboard)
                && state.keyboard.is_none()
            {
                state.keyboard = Some(proxy.get_keyboard(qh, ()));
            }
            if capabilities.contains(wl_seat::Capability::Pointer)
                && state.pointer.is_none()
            {
                state.pointer = Some(proxy.get_pointer(qh, ()));
            }
        }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for WlState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { .. } => {
                if state.capture_enabled {
                    state.acquire_inhibitor(qh);
                }
            }
            wl_keyboard::Event::Leave { .. } => {
                state.release_all_keys();
            }
            wl_keyboard::Event::Key { key, state: key_state, .. } => {
                state.process_key(key, key_state, qh);
            }
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                state.modifiers = mods_depressed;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for WlState {
    fn event(
        state: &mut Self,
        proxy: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter { serial, .. } => {
                if state.capture_enabled {
                    proxy.set_cursor(serial, None, 0, 0);
                    state.acquire_pointer_locks(qh);
                }
            }
            wl_pointer::Event::Leave { .. } => {
                if let Some(locked) = state.locked_pointer.take() {
                    locked.destroy();
                }
                if let Some(relative) = state.relative_pointer.take() {
                    relative.destroy();
                }
            }
            wl_pointer::Event::Button { state: button_state, button, .. } => {
                if !state.capture_enabled {
                    return;
                }
                let mapped = match button {
                    0x110 => Some(1),
                    0x111 => Some(3),
                    0x112 => Some(2),
                    0x113 => Some(4),
                    0x114 => Some(5),
                    _ => None,
                };
                if let Some(button) = mapped {
                    state.queue.push(CapturedInput::MouseButton {
                        button,
                        pressed: matches!(button_state, WEnum::Value(wl_pointer::ButtonState::Pressed)),
                    });
                }
            }
            wl_pointer::Event::Axis { axis, value, .. } => {
                if !state.capture_enabled {
                    return;
                }
                match axis {
                    WEnum::Value(wl_pointer::Axis::VerticalScroll) => state.axis_y += value,
                    WEnum::Value(wl_pointer::Axis::HorizontalScroll) => state.axis_x += value,
                    _ => {}
                }
            }
            wl_pointer::Event::AxisValue120 { axis, value120 } => {
                if !state.capture_enabled {
                    return;
                }
                state.saw_value120 = true;
                match axis {
                    WEnum::Value(wl_pointer::Axis::VerticalScroll) => state.wheel_y += value120 as i32,
                    WEnum::Value(wl_pointer::Axis::HorizontalScroll) => state.wheel_x += value120 as i32,
                    _ => {}
                }
            }
            wl_pointer::Event::Frame => {
                if !state.saw_value120 {
                    state.wheel_y += (state.axis_y / 12.0).round() as i32 * 120;
                    state.wheel_x += (state.axis_x / 12.0).round() as i32 * 120;
                }
                state.axis_x = 0.0;
                state.axis_y = 0.0;
                state.saw_value120 = false;
                let (delta_x, delta_y) = (
                    state.wheel_x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                    state.wheel_y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                );
                state.wheel_x = 0;
                state.wheel_y = 0;
                if delta_x != 0 || delta_y != 0 {
                    state.queue.push(CapturedInput::MouseWheel { delta_x, delta_y });
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, ()> for WlState {
    fn event(_: &mut Self, _: &zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, _: zwp_pointer_constraints_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<zwp_locked_pointer_v1::ZwpLockedPointerV1, ()> for WlState {
    fn event(
        _: &mut Self,
        _: &zwp_locked_pointer_v1::ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_locked_pointer_v1::Event::Locked => eprintln!("[wl-input] pointer locked"),
            zwp_locked_pointer_v1::Event::Unlocked => eprintln!("[wl-input] pointer unlocked"),
            _ => {}
        }
    }
}

impl Dispatch<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, ()> for WlState {
    fn event(_: &mut Self, _: &zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, _: zwp_relative_pointer_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<zwp_relative_pointer_v1::ZwpRelativePointerV1, ()> for WlState {
    fn event(
        state: &mut Self,
        _: &zwp_relative_pointer_v1::ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        {
            if !state.capture_enabled {
                return;
            }
            state.residual_x += dx_unaccel;
            state.residual_y += dy_unaccel;
            let dx = state.residual_x.trunc() as i16;
            let dy = state.residual_y.trunc() as i16;
            state.residual_x -= dx as f64;
            state.residual_y -= dy as f64;
            if dx != 0 || dy != 0 {
                state.queue.push(CapturedInput::MouseMove {
                    delta_x: dx,
                    delta_y: dy,
                });
            }
        }
    }
}

impl Dispatch<zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1, ()>
    for WlState
{
    fn event(_: &mut Self, _: &zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1, _: zwp_keyboard_shortcuts_inhibit_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1, ()>
    for WlState
{
    fn event(
        _: &mut Self,
        _: &zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
        event: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_keyboard_shortcuts_inhibitor_v1::Event::Active => {
                eprintln!("[wl-input] shortcut inhibitor active")
            }
            zwp_keyboard_shortcuts_inhibitor_v1::Event::Inactive => {
                eprintln!("[wl-input] shortcut inhibitor inactive")
            }
            _ => {}
        }
    }
}

pub fn start(queue: Arc<CapturedInputQueue>, stop: Arc<AtomicBool>) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|error| format!("Wayland connect: {error}"))?;
    let mut state = WlState::new(queue, stop);
    let (globals, mut event_queue) =
        registry_queue_init::<WlState>(&conn).map_err(|error| format!("Wayland registry: {error}"))?;
    let qh = event_queue.handle();

    let compositor: wl_compositor::WlCompositor = globals
        .bind(&qh, 1..=6, ())
        .map_err(|_| "wl_compositor unavailable")?;
    let region = compositor.create_region(&qh, ());
    let empty_region = compositor.create_region(&qh, ());
    let surface = compositor.create_surface(&qh, ());
    let viewporter: wp_viewporter::WpViewporter = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "wp_viewporter unavailable")?;
    let viewport = viewporter.get_viewport(&surface, &qh, ());
    let pixel_manager: wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "wp_single_pixel_buffer_manager_v1 unavailable")?;
    let blank_buffer = pixel_manager.create_u32_rgba_buffer(0, 0, 0, 0, &qh, ());
    let seat: wl_seat::WlSeat = globals
        .bind(&qh, 1..=9, ())
        .map_err(|_| "wl_seat unavailable")?;
    let constraints: zwp_pointer_constraints_v1::ZwpPointerConstraintsV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "zwp_pointer_constraints_v1 unavailable")?;
    let relative_manager: zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "zwp_relative_pointer_manager_v1 unavailable")?;
    let inhibit_manager: zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1 =
        globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| "zwp_keyboard_shortcuts_inhibit_manager_v1 unavailable")?;

    let toplevel_surface = std::env::var("OPENNOW_INPUT_SURFACE")
        .map(|value| value.trim().eq_ignore_ascii_case("toplevel"))
        .unwrap_or(false);
    let (layer_surface, xdg_surface, xdg_toplevel) = if toplevel_surface {
        let wm_base: xdg_wm_base::XdgWmBase = globals
            .bind(&qh, 1..=6, ())
            .map_err(|_| "xdg_wm_base unavailable")?;
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
        let xdg_toplevel = xdg_surface.get_toplevel(&qh, ());
        xdg_toplevel.set_title("gfn-shore-input".to_owned());
        xdg_toplevel.set_fullscreen(None);
        surface.commit();
        eprintln!("[wl-input] xdg_toplevel fullscreen overlay created");
        (None, Some(xdg_surface), Some(xdg_toplevel))
    } else {
        let layer_shell: zwlr_layer_shell_v1::ZwlrLayerShellV1 = globals
            .bind(&qh, 1..=4, ())
            .map_err(|_| "zwlr_layer_shell_v1 unavailable")?;
        let layer_surface = layer_shell.get_layer_surface(
            &surface,
            None,
            zwlr_layer_shell_v1::Layer::Overlay,
            "gfn-shore-input".to_owned(),
            &qh,
            (),
        );
        layer_surface.set_anchor(
            zwlr_layer_surface_v1::Anchor::Top
                | zwlr_layer_surface_v1::Anchor::Bottom
                | zwlr_layer_surface_v1::Anchor::Left
                | zwlr_layer_surface_v1::Anchor::Right,
        );
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_keyboard_interactivity(
            zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
        );
        surface.commit();
        eprintln!("[wl-input] native Wayland layer overlay created, waiting for configure");
        (Some(layer_surface), None, None)
    };
    state.compositor = Some(compositor);
    state.surface = Some(surface);
    state.layer_surface = layer_surface;
    state.xdg_surface = xdg_surface;
    state.xdg_toplevel = xdg_toplevel;
    state.viewport = Some(viewport);
    state.region = Some(region);
    state.empty_region = Some(empty_region);
    state.blank_buffer = Some(blank_buffer);
    state.seat = Some(seat);
    state.constraints = Some(constraints);
    state.relative_manager = Some(relative_manager);
    state.inhibit_manager = Some(inhibit_manager);

    eprintln!("[wl-input] native Wayland overlay created, waiting for configure");

    let fd = conn.backend().poll_fd().as_raw_fd();
    while !state.stop.load(Ordering::Acquire) {
        let mut poll_fd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let result = unsafe { libc::poll(&mut poll_fd, 1, 100) };
        if result < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if let Err(error) = event_queue.dispatch_pending(&mut state) {
            return Err(format!("Wayland dispatch failed: {error}"));
        }
        let _ = conn.flush();
    }
    state.release_captures();
    if let Some(layer) = state.layer_surface.take() {
        layer.destroy();
    }
    if let Some(toplevel) = state.xdg_toplevel.take() {
        toplevel.destroy();
    }
    let _ = conn.flush();
    Ok(())
}

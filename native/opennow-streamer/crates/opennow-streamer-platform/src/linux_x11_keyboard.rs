use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use x11_dl::xlib;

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

fn virtual_key(keycode: u32) -> u16 {
    let evdev = keycode.saturating_sub(8) as usize;
    US_POSITION_KEYS.get(evdev).copied().unwrap_or(0)
}

fn modifiers(state: u32, keycode: u32) -> u16 {
    let vk = virtual_key(keycode);
    let mut bits = 0_u16;
    if state & xlib::ShiftMask != 0 && !matches!(vk, 0xa0 | 0xa1) {
        bits |= 0x01;
    }
    if state & xlib::ControlMask != 0 && vk != 0xa2 {
        bits |= 0x02;
    }
    if state & xlib::Mod1Mask != 0 && vk != 0xa4 {
        bits |= 0x04;
    }
    if state & xlib::Mod4Mask != 0 && !matches!(vk, 0x5b | 0x5c) {
        bits |= 0x08;
    }
    if state & 0x80 != 0 {
        bits |= 0x06;
    }
    bits
}

unsafe fn find_window(xlib: &xlib::Xlib, display: *mut xlib::Display, pid: u32) -> u64 {
    let root = (xlib.XDefaultRootWindow)(display);
    let mut children_root = 0;
    let mut parent = 0;
    let mut children: *mut xlib::Window = std::ptr::null_mut();
    let mut count = 0_u32;
    if (xlib.XQueryTree)(
        display,
        root,
        &mut children_root,
        &mut parent,
        &mut children,
        &mut count,
    ) == 0
    {
        return 0;
    }
    let net_pid = (xlib.XInternAtom)(display, b"_NET_WM_PID\0".as_ptr().cast(), 1);
    let mut found = 0;
    for index in 0..count as isize {
        let window = *children.offset(index);
        let mut type_ = 0;
        let mut format = 0;
        let mut items = 0;
        let mut remaining = 0;
        let mut data: *mut u8 = std::ptr::null_mut();
        if (xlib.XGetWindowProperty)(
            display,
            window,
            net_pid,
            0,
            1,
            0,
            xlib::XA_CARDINAL,
            &mut type_,
            &mut format,
            &mut items,
            &mut remaining,
            &mut data,
        ) == xlib::Success as i32
            && format == 32
            && items >= 1
            && !data.is_null()
        {
            let owner = *(data.cast::<u64>());
            if owner == pid as u64 {
                found = window;
            }
        }
        if !data.is_null() {
            (xlib.XFree)(data.cast());
        }
        if found != 0 {
            break;
        }
    }
    if !children.is_null() {
        (xlib.XFree)(children.cast());
    }
    found
}

unsafe fn active_window(xlib: &xlib::Xlib, display: *mut xlib::Display) -> u64 {
    let atom = (xlib.XInternAtom)(display, b"_NET_ACTIVE_WINDOW\0".as_ptr().cast(), 1);
    let mut type_ = 0;
    let mut format = 0;
    let mut items = 0;
    let mut remaining = 0;
    let mut data: *mut u8 = std::ptr::null_mut();
    let mut result = 0;
    if (xlib.XGetWindowProperty)(
        display,
        (xlib.XDefaultRootWindow)(display),
        atom,
        0,
        1,
        0,
        xlib::XA_WINDOW,
        &mut type_,
        &mut format,
        &mut items,
        &mut remaining,
        &mut data,
    ) == xlib::Success as i32
        && format == 32
        && items >= 1
        && !data.is_null()
    {
        result = *(data.cast::<u64>());
    }
    if !data.is_null() {
        (xlib.XFree)(data.cast());
    }
    result
}

unsafe fn activate(xlib: &xlib::Xlib, display: *mut xlib::Display, window: u64) {
    let atom = (xlib.XInternAtom)(display, b"_NET_ACTIVE_WINDOW\0".as_ptr().cast(), 0);
    let mut message: xlib::XEvent = std::mem::zeroed();
    message.client_message.type_ = xlib::ClientMessage;
    message.client_message.window = window;
    message.client_message.message_type = atom;
    message.client_message.format = 32;
    {
        let longs = message.client_message.data.as_longs_mut();
        longs[0] = 2;
        longs[1] = xlib::CurrentTime as libc::c_long;
    }
    (xlib.XSendEvent)(
        display,
        (xlib.XDefaultRootWindow)(display),
        0,
        xlib::SubstructureRedirectMask | xlib::SubstructureNotifyMask,
        &mut message,
    );
    (xlib.XSetInputFocus)(
        display,
        window,
        xlib::RevertToParent,
        xlib::CurrentTime,
    );
    (xlib.XFlush)(display);
}

pub fn start(
    mpv_pid: u32,
    queue: Arc<CapturedInputQueue>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let xlib = xlib::Xlib::open().map_err(|error| format!("Xlib unavailable: {error}"))?;
    unsafe {
        let display = (xlib.XOpenDisplay)(std::ptr::null());
        if display.is_null() {
            return Err("X11 display unavailable".to_owned());
        }
        let x_fd = (xlib.XConnectionNumber)(display);
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut window = 0;
        while Instant::now() < deadline && !stop.load(Ordering::Acquire) {
            window = find_window(&xlib, display, mpv_pid);
            if window != 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if window == 0 {
            (xlib.XCloseDisplay)(display);
            return Err("mpv X11 window not found".to_owned());
        }
        eprintln!("[mpv-out] X11 keyboard capture on window 0x{window:x} pid={mpv_pid}");
        (xlib.XSelectInput)(
            display,
            window,
            xlib::KeyPressMask | xlib::KeyReleaseMask | xlib::StructureNotifyMask,
        );
        activate(&xlib, display, window);
        let grab = (xlib.XGrabKeyboard)(
            display,
            window,
            0,
            xlib::GrabModeAsync,
            xlib::GrabModeAsync,
            xlib::CurrentTime,
        );
        if grab == xlib::AlreadyGrabbed {
            (xlib.XUngrabKeyboard)(display, xlib::CurrentTime);
            (xlib.XSync)(display, 0);
            (xlib.XGrabKeyboard)(
                display,
                window,
                0,
                xlib::GrabModeAsync,
                xlib::GrabModeAsync,
                xlib::CurrentTime,
            );
        }
        let mut last_activation = Instant::now();
        loop {
            if stop.load(Ordering::Acquire) {
                break;
            }
            if last_activation.elapsed() >= Duration::from_millis(400) {
                last_activation = Instant::now();
                let mut focused = 0;
                let mut revert = 0;
                (xlib.XGetInputFocus)(display, &mut focused, &mut revert);
                if active_window(&xlib, display) != window || focused != window {
                    activate(&xlib, display, window);
                    (xlib.XGrabKeyboard)(
                        display,
                        window,
                        0,
                        xlib::GrabModeAsync,
                        xlib::GrabModeAsync,
                        xlib::CurrentTime,
                    );
                }
            }
            let mut fds = [libc::pollfd {
                fd: x_fd,
                events: libc::POLLIN,
                revents: 0,
            }];
            let queued = (xlib.XPending)(display) > 0;
            let poll_result = libc::poll(
                fds.as_mut_ptr(),
                fds.len() as _,
                if queued { 0 } else { 50 },
            );
            if poll_result < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            while (xlib.XPending)(display) > 0 {
                let mut event: xlib::XEvent = std::mem::zeroed();
                (xlib.XNextEvent)(display, &mut event);
                let event_type = event.type_;
                if event_type == xlib::KeyPress || event_type == xlib::KeyRelease {
                    let key = event.key;
                    let vk = virtual_key(key.keycode);
                    if vk != 0 {
                        queue.push(CapturedInput::Key {
                            virtual_key: vk,
                            modifiers: modifiers(key.state, key.keycode),
                            pressed: event_type == xlib::KeyPress,
                        });
                    }
                } else if event_type == xlib::DestroyNotify {
                    (xlib.XCloseDisplay)(display);
                    return Ok(());
                }
            }
        }
        (xlib.XUngrabKeyboard)(display, xlib::CurrentTime);
        (xlib.XCloseDisplay)(display);
    }
    Ok(())
}

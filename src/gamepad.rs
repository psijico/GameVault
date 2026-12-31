#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GamepadEvent {
    Up,
    Down,
    Left,
    Right,
    Confirm,     // A
    Back,        // B
    QuickAction, // X
    Surprise,    // Y
    PrevScope,   // LB
    NextScope,   // RB
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavDir {
    None,
    Up,
    Down,
    Left,
    Right,
}

#[cfg(any(windows, target_os = "linux"))]
fn push_dir(out: &mut Vec<GamepadEvent>, dir: NavDir) {
    match dir {
        NavDir::Up => out.push(GamepadEvent::Up),
        NavDir::Down => out.push(GamepadEvent::Down),
        NavDir::Left => out.push(GamepadEvent::Left),
        NavDir::Right => out.push(GamepadEvent::Right),
        NavDir::None => {}
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::{c_char, c_void};
    use std::time::{Duration, Instant};

    use super::{push_dir, GamepadEvent, NavDir};

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct XInputGamepad {
        w_buttons: u16,
        b_left_trigger: u8,
        b_right_trigger: u8,
        s_thumb_lx: i16,
        s_thumb_ly: i16,
        s_thumb_rx: i16,
        s_thumb_ry: i16,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct XInputState {
        dw_packet_number: u32,
        gamepad: XInputGamepad,
    }

    type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

    extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const c_char) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const c_char) -> *mut c_void;
    }

    const ERROR_SUCCESS: u32 = 0;

    const DPAD_UP: u16 = 0x0001;
    const DPAD_DOWN: u16 = 0x0002;
    const DPAD_LEFT: u16 = 0x0004;
    const DPAD_RIGHT: u16 = 0x0008;
    const LEFT_SHOULDER: u16 = 0x0100;
    const RIGHT_SHOULDER: u16 = 0x0200;
    const BTN_A: u16 = 0x1000;
    const BTN_B: u16 = 0x2000;
    const BTN_X: u16 = 0x4000;
    const BTN_Y: u16 = 0x8000;

    const STICK_DEADZONE: i16 = 12_000;

    pub struct GamepadPoller {
        get_state: Option<XInputGetStateFn>,
        pub connected: bool,
        active_slot: Option<u32>,
        next_scan: Instant,
        prev_buttons: u16,
        last_dir: NavDir,
        next_repeat: Instant,
    }

    impl GamepadPoller {
        pub fn new() -> Self {
            let get_state = unsafe {
                let dll = LoadLibraryA(c"xinput1_4.dll".as_ptr());
                let dll = if dll.is_null() {
                    LoadLibraryA(c"xinput9_1_0.dll".as_ptr())
                } else {
                    dll
                };
                if dll.is_null() {
                    None
                } else {
                    let proc = GetProcAddress(dll, c"XInputGetState".as_ptr());
                    if proc.is_null() {
                        None
                    } else {
                        Some(std::mem::transmute::<*mut c_void, XInputGetStateFn>(proc))
                    }
                }
            };

            Self {
                get_state,
                connected: false,
                active_slot: None,
                next_scan: Instant::now(),
                prev_buttons: 0,
                last_dir: NavDir::None,
                next_repeat: Instant::now(),
            }
        }

        pub fn poll(&mut self) -> Vec<GamepadEvent> {
            let mut events = Vec::new();
            let Some(get_state) = self.get_state else {
                self.connected = false;
                self.active_slot = None;
                return events;
            };

            let now = Instant::now();
            let active_state: Option<XInputGamepad> = if let Some(slot) = self.active_slot {
                let mut st = XInputState::default();
                let res = unsafe { get_state(slot, &mut st) };
                if res == ERROR_SUCCESS {
                    Some(st.gamepad)
                } else {
                    None
                }
            } else if now >= self.next_scan {
                self.next_scan = now + Duration::from_millis(1500);
                let mut found = None;
                for idx in 0..4u32 {
                    let mut st = XInputState::default();
                    let res = unsafe { get_state(idx, &mut st) };
                    if res == ERROR_SUCCESS {
                        self.active_slot = Some(idx);
                        found = Some(st.gamepad);
                        break;
                    }
                }
                found
            } else {
                return events;
            };

            let Some(gp) = active_state else {
                self.connected = false;
                self.active_slot = None;
                self.next_scan = now + Duration::from_millis(1500);
                self.prev_buttons = 0;
                self.last_dir = NavDir::None;
                return events;
            };
            self.connected = true;

            let btns = gp.w_buttons;
            let pressed = btns & !self.prev_buttons;
            self.prev_buttons = btns;

            if pressed & BTN_A != 0 {
                events.push(GamepadEvent::Confirm);
            }
            if pressed & BTN_B != 0 {
                events.push(GamepadEvent::Back);
            }
            if pressed & BTN_X != 0 {
                events.push(GamepadEvent::QuickAction);
            }
            if pressed & BTN_Y != 0 {
                events.push(GamepadEvent::Surprise);
            }
            if pressed & LEFT_SHOULDER != 0 {
                events.push(GamepadEvent::PrevScope);
            }
            if pressed & RIGHT_SHOULDER != 0 {
                events.push(GamepadEvent::NextScope);
            }

            let dir = if btns & DPAD_UP != 0 || gp.s_thumb_ly > STICK_DEADZONE {
                NavDir::Up
            } else if btns & DPAD_DOWN != 0 || gp.s_thumb_ly < -STICK_DEADZONE {
                NavDir::Down
            } else if btns & DPAD_LEFT != 0 || gp.s_thumb_lx < -STICK_DEADZONE {
                NavDir::Left
            } else if btns & DPAD_RIGHT != 0 || gp.s_thumb_lx > STICK_DEADZONE {
                NavDir::Right
            } else {
                NavDir::None
            };

            let now = Instant::now();
            if dir == NavDir::None {
                self.last_dir = NavDir::None;
            } else if dir != self.last_dir {
                self.last_dir = dir;
                self.next_repeat = now + Duration::from_millis(260);
                push_dir(&mut events, dir);
            } else if now >= self.next_repeat {
                self.next_repeat = now + Duration::from_millis(115);
                push_dir(&mut events, dir);
            }

            events
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::fs::{File, OpenOptions};
    use std::io::{ErrorKind, Read};
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};

    use super::{push_dir, GamepadEvent, NavDir};

    const O_NONBLOCK: i32 = 0x800;
    const JS_EVENT_BUTTON: u8 = 0x01;
    const JS_EVENT_AXIS: u8 = 0x02;
    const JS_EVENT_INIT: u8 = 0x80;
    const STICK_DEADZONE: i16 = 12_000;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct JsEvent {
        _time: u32,
        value: i16,
        event_type: u8,
        number: u8,
    }

    pub struct GamepadPoller {
        file: Option<File>,
        pub connected: bool,
        next_scan: Instant,
        axis_x: i16,
        axis_y: i16,
        dpad_x: i16,
        dpad_y: i16,
        last_dir: NavDir,
        next_repeat: Instant,
    }

    impl GamepadPoller {
        pub fn new() -> Self {
            Self {
                file: None,
                connected: false,
                next_scan: Instant::now(),
                axis_x: 0,
                axis_y: 0,
                dpad_x: 0,
                dpad_y: 0,
                last_dir: NavDir::None,
                next_repeat: Instant::now(),
            }
        }

        fn try_open_device() -> Option<File> {
            for idx in 0..4u32 {
                let path = format!("/dev/input/js{idx}");
                if let Ok(f) = OpenOptions::new()
                    .read(true)
                    .custom_flags(O_NONBLOCK)
                    .open(&path)
                {
                    return Some(f);
                }
            }
            None
        }

        fn reset_state(&mut self) {
            self.file = None;
            self.connected = false;
            self.axis_x = 0;
            self.axis_y = 0;
            self.dpad_x = 0;
            self.dpad_y = 0;
            self.last_dir = NavDir::None;
        }

        pub fn poll(&mut self) -> Vec<GamepadEvent> {
            let mut events = Vec::new();
            let now = Instant::now();

            if self.file.is_none() {
                if now >= self.next_scan {
                    self.next_scan = now + Duration::from_secs(2);
                    if let Some(f) = Self::try_open_device() {
                        self.file = Some(f);
                        self.connected = true;
                    }
                }
                return events;
            }

            let mut disconnected = false;
            let mut buf = [0u8; std::mem::size_of::<JsEvent>()];
            if let Some(ref mut file) = self.file {
                loop {
                    match file.read_exact(&mut buf) {
                        Ok(()) => {
                            let ev = JsEvent {
                                _time: u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]),
                                value: i16::from_ne_bytes([buf[4], buf[5]]),
                                event_type: buf[6],
                                number: buf[7],
                            };
                            let is_init = (ev.event_type & JS_EVENT_INIT) != 0;
                            let kind = ev.event_type & !JS_EVENT_INIT;
                            match kind {
                                JS_EVENT_BUTTON if !is_init && ev.value == 1 => {
                                    match ev.number {
                                        0 => events.push(GamepadEvent::Confirm),
                                        1 => events.push(GamepadEvent::Back),
                                        2 => events.push(GamepadEvent::QuickAction),
                                        3 => events.push(GamepadEvent::Surprise),
                                        4 => events.push(GamepadEvent::PrevScope),
                                        5 => events.push(GamepadEvent::NextScope),
                                        _ => {}
                                    }
                                }
                                JS_EVENT_AXIS => match ev.number {
                                    0 => self.axis_x = ev.value,
                                    1 => self.axis_y = ev.value,
                                    6 => self.dpad_x = ev.value,
                                    7 => self.dpad_y = ev.value,
                                    _ => {}
                                },
                                _ => {}
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(_) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
            }

            if disconnected {
                self.reset_state();
                self.next_scan = now + Duration::from_secs(2);
                return events;
            }

            let dir = if self.dpad_y < -STICK_DEADZONE || self.axis_y < -STICK_DEADZONE {
                NavDir::Up
            } else if self.dpad_y > STICK_DEADZONE || self.axis_y > STICK_DEADZONE {
                NavDir::Down
            } else if self.dpad_x < -STICK_DEADZONE || self.axis_x < -STICK_DEADZONE {
                NavDir::Left
            } else if self.dpad_x > STICK_DEADZONE || self.axis_x > STICK_DEADZONE {
                NavDir::Right
            } else {
                NavDir::None
            };

            if dir == NavDir::None {
                self.last_dir = NavDir::None;
            } else if dir != self.last_dir {
                self.last_dir = dir;
                self.next_repeat = now + Duration::from_millis(260);
                push_dir(&mut events, dir);
            } else if now >= self.next_repeat {
                self.next_repeat = now + Duration::from_millis(115);
                push_dir(&mut events, dir);
            }

            events
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::GamepadEvent;

    pub struct GamepadPoller {
        pub connected: bool,
    }

    impl GamepadPoller {
        pub fn new() -> Self {
            Self { connected: false }
        }

        pub fn poll(&mut self) -> Vec<GamepadEvent> {
            Vec::new()
        }
    }
}

pub use platform::GamepadPoller;

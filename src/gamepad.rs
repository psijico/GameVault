use std::ffi::c_void;
use std::time::{Duration, Instant};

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
    fn LoadLibraryA(lp_lib_file_name: *const u8) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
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

pub struct GamepadPoller {
    get_state: Option<XInputGetStateFn>,
    pub connected: bool,
    prev_buttons: u16,
    last_dir: NavDir,
    next_repeat: Instant,
}

impl GamepadPoller {
    pub fn new() -> Self {
        let get_state = unsafe {
            let dll = LoadLibraryA(b"xinput1_4.dll\0".as_ptr());
            let dll = if dll.is_null() {
                LoadLibraryA(b"xinput9_1_0.dll\0".as_ptr())
            } else {
                dll
            };
            if dll.is_null() {
                None
            } else {
                let proc = GetProcAddress(dll, b"XInputGetState\0".as_ptr());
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
            prev_buttons: 0,
            last_dir: NavDir::None,
            next_repeat: Instant::now(),
        }
    }

    pub fn poll(&mut self) -> Vec<GamepadEvent> {
        let mut events = Vec::new();
        let Some(get_state) = self.get_state else {
            self.connected = false;
            return events;
        };

        let mut active_state: Option<XInputGamepad> = None;
        for idx in 0..4u32 {
            let mut st = XInputState::default();
            let res = unsafe { get_state(idx, &mut st) };
            if res == ERROR_SUCCESS {
                active_state = Some(st.gamepad);
                break;
            }
        }

        let Some(gp) = active_state else {
            self.connected = false;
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

        // Directional input (D-Pad or Left Stick) with smooth key repeat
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
            Self::push_dir(&mut events, dir);
        } else if now >= self.next_repeat {
            self.next_repeat = now + Duration::from_millis(115);
            Self::push_dir(&mut events, dir);
        }

        events
    }

    fn push_dir(out: &mut Vec<GamepadEvent>, dir: NavDir) {
        match dir {
            NavDir::Up => out.push(GamepadEvent::Up),
            NavDir::Down => out.push(GamepadEvent::Down),
            NavDir::Left => out.push(GamepadEvent::Left),
            NavDir::Right => out.push(GamepadEvent::Right),
            NavDir::None => {}
        }
    }
}

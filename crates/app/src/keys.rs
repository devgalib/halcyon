//! Key names for profiles and Linux key codes for the guest keyboard.
use winit::keyboard::KeyCode;

macro_rules! keys {
    ($($name:ident $code:literal $label:literal),* $(,)?) => {
        /// Name used in key mapping profiles.
        pub fn name(k: KeyCode) -> Option<&'static str> {
            match k { $(KeyCode::$name => Some($label),)* _ => None }
        }
        /// Linux input event code.
        pub fn code(k: KeyCode) -> Option<u16> {
            match k { $(KeyCode::$name => Some($code),)* _ => None }
        }
    };
}

keys! {
    Escape 1 "Esc", Digit1 2 "1", Digit2 3 "2", Digit3 4 "3", Digit4 5 "4", Digit5 6 "5",
    Digit6 7 "6", Digit7 8 "7", Digit8 9 "8", Digit9 10 "9", Digit0 11 "0", Minus 12 "-",
    Equal 13 "Equal", Backspace 14 "Backspace", Tab 15 "Tab", KeyQ 16 "Q", KeyW 17 "W",
    KeyE 18 "E", KeyR 19 "R", KeyT 20 "T", KeyY 21 "Y", KeyU 22 "U", KeyI 23 "I", KeyO 24 "O",
    KeyP 25 "P", BracketLeft 26 "[", BracketRight 27 "]", Enter 28 "Enter",
    ControlLeft 29 "LCtrl", KeyA 30 "A", KeyS 31 "S", KeyD 32 "D", KeyF 33 "F", KeyG 34 "G",
    KeyH 35 "H", KeyJ 36 "J", KeyK 37 "K", KeyL 38 "L", Semicolon 39 ";", Quote 40 "'",
    Backquote 41 "`", ShiftLeft 42 "LShift", Backslash 43 "\\", KeyZ 44 "Z", KeyX 45 "X",
    KeyC 46 "C", KeyV 47 "V", KeyB 48 "B", KeyN 49 "N", KeyM 50 "M", Comma 51 ",", Period 52 ".",
    Slash 53 "/", ShiftRight 54 "RShift", AltLeft 56 "LAlt", Space 57 "Space",
    CapsLock 58 "CapsLock", F1 59 "F1", F2 60 "F2", F3 61 "F3", F4 62 "F4", F5 63 "F5", F6 64 "F6",
    ControlRight 97 "RCtrl", AltRight 100 "RAlt", Home 102 "Home", ArrowUp 103 "Up",
    PageUp 104 "PageUp", ArrowLeft 105 "Left", ArrowRight 106 "Right", End 107 "End",
    ArrowDown 108 "Down", PageDown 109 "PageDown", Insert 110 "Insert", Delete 111 "Delete",
}

pub const VOLUME_DOWN: u16 = 114;
pub const VOLUME_UP: u16 = 115;
pub const BACK: u16 = 158;

//! A small terminal emulator and framebuffer renderer.
//!
//! This crate is a Rust rewrite of Flanterm.  It does not depend on the C
//! runtime and can be used in `std` or `no_std` environments.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod framebuffer;

pub const CB_DEC: u64 = 10;
pub const CB_BELL: u64 = 20;
pub const CB_PRIVATE_ID: u64 = 30;
pub const CB_STATUS_REPORT: u64 = 40;
pub const CB_POS_REPORT: u64 = 50;
pub const CB_KBD_LEDS: u64 = 60;
pub const CB_MODE: u64 = 70;
pub const CB_LINUX: u64 = 80;
pub const CB_OSC: u64 = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Dec {
        params: [u32; 16],
        count: usize,
        set: bool,
    },
    Bell,
    PrivateId,
    StatusReport,
    CursorPosition {
        row: usize,
        column: usize,
    },
    KeyboardLed(u32),
    Mode {
        params: [u32; 16],
        count: usize,
        set: bool,
    },
    Linux {
        params: [u32; 16],
        count: usize,
    },
    Osc {
        number: u32,
        payload: [u8; 256],
        len: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalError {
    InvalidDimensions,
    InvalidPitch,
    InvalidPixelFormat,
    AllocationFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelFormat {
    pub red_mask_size: u8,
    pub red_mask_shift: u8,
    pub green_mask_size: u8,
    pub green_mask_shift: u8,
    pub blue_mask_size: u8,
    pub blue_mask_shift: u8,
}

impl PixelFormat {
    pub fn rgb888() -> Self {
        Self {
            red_mask_size: 8,
            red_mask_shift: 16,
            green_mask_size: 8,
            green_mask_shift: 8,
            blue_mask_size: 8,
            blue_mask_shift: 0,
        }
    }

    pub fn pack(&self, rgb: u32) -> u32 {
        let r = ((rgb >> 16) & 0xff) as u32;
        let g = ((rgb >> 8) & 0xff) as u32;
        let b = (rgb & 0xff) as u32;
        let rm = (1u32 << self.red_mask_size) - 1;
        let gm = (1u32 << self.green_mask_size) - 1;
        let bm = (1u32 << self.blue_mask_size) - 1;
        let rs = self.red_mask_size as u32;
        let gs = self.green_mask_size as u32;
        let bs = self.blue_mask_size as u32;
        let r = if rs >= 8 {
            (r << (rs - 8)) & rm
        } else {
            (r >> (8 - rs)) & rm
        };
        let g = if gs >= 8 {
            (g << (gs - 8)) & gm
        } else {
            (g >> (8 - gs)) & gm
        };
        let b = if bs >= 8 {
            (b << (bs - 8)) & bm
        } else {
            (b >> (8 - bs)) & bm
        };
        (r << self.red_mask_shift) | (g << self.green_mask_shift) | (b << self.blue_mask_shift)
    }

    pub fn validate(&self) -> bool {
        [
            self.red_mask_size,
            self.green_mask_size,
            self.blue_mask_size,
        ]
        .iter()
        .all(|&size| (8..=16).contains(&size))
            && self.red_mask_size == self.green_mask_size
            && self.red_mask_size == self.blue_mask_size
            && self.red_mask_shift as u32 + self.red_mask_size as u32 <= 32
            && self.green_mask_shift as u32 + self.green_mask_size as u32 <= 32
            && self.blue_mask_shift as u32 + self.blue_mask_size as u32 <= 32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rotation {
    Rotate0,
    Rotate90,
    Rotate180,
    Rotate270,
}

#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub ch: char,
    pub fg: u32,
    pub bg: u32,
    pub fg_default: bool,
    pub bg_default: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: 0,
            bg: 0,
            fg_default: true,
            bg_default: true,
        }
    }
}

pub(crate) struct ParserState {
    pub tab_size: usize,
    pub autoflush: bool,
    pub cursor_enabled: bool,
    pub wrap_enabled: bool,
    pub insert_mode: bool,
    pub control_sequence: bool,
    pub escape: bool,
    pub osc: bool,
    pub osc_escape: bool,
    pub osc_overflow: bool,
    pub osc_buf: [u8; 256],
    pub osc_len: usize,
    pub esc_values: [u32; 16],
    pub esc_values_len: usize,
    pub bold: bool,
    pub bg_bold: bool,
    pub reverse_video: bool,
    pub dec_private: bool,
    pub saved_cursor: (usize, usize),
}

impl ParserState {
    pub fn new() -> Self {
        Self {
            tab_size: 8,
            autoflush: true,
            cursor_enabled: true,
            wrap_enabled: true,
            insert_mode: false,
            control_sequence: false,
            escape: false,
            osc: false,
            osc_escape: false,
            osc_overflow: false,
            osc_buf: [0; 256],
            osc_len: 0,
            esc_values: [0; 16],
            esc_values_len: 0,
            bold: false,
            bg_bold: false,
            reverse_video: false,
            dec_private: false,
            saved_cursor: (0, 0),
        }
    }
}

//! Framebuffer terminal backend.

use alloc::vec;
use alloc::vec::Vec;
use core::cmp::min;

use crate::{Cell, Event, ParserState, PixelFormat, Rotation, TerminalError};

include!(concat!(env!("OUT_DIR"), "/builtin_font.rs"));

pub type EventCallback = fn(Event);

#[derive(Clone, Copy, Debug)]
pub struct FramebufferConfig {
    pub format: PixelFormat,
    pub pitch: usize,
    pub font_width: usize,
    pub font_height: usize,
    pub font_spacing: usize,
    pub font_scale_x: usize,
    pub font_scale_y: usize,
    pub margin: usize,
    pub rotation: Rotation,
    pub autoflush: bool,
    pub ansi_colours: [u32; 8],
    pub ansi_bright_colours: [u32; 8],
    pub default_bg: u32,
    pub default_fg: u32,
    pub default_bg_bright: u32,
    pub default_fg_bright: u32,
}

impl Default for FramebufferConfig {
    fn default() -> Self {
        Self {
            format: PixelFormat::rgb888(),
            pitch: 0,
            font_width: 8,
            font_height: 16,
            font_spacing: 0,
            font_scale_x: 0,
            font_scale_y: 0,
            margin: 0,
            rotation: Rotation::Rotate0,
            autoflush: true,
            ansi_colours: [
                0x000000, 0xAA0000, 0x00AA00, 0xAA5500, 0x0000AA, 0xAA00AA, 0x00AAAA, 0xAAAAAA,
            ],
            ansi_bright_colours: [
                0x555555, 0xFF5555, 0x55FF55, 0xFFFF55, 0x5555FF, 0xFF55FF, 0x55FFFF, 0xFFFFFF,
            ],
            default_bg: 0x000000,
            default_fg: 0xAAAAAA,
            default_bg_bright: 0x555555,
            default_fg_bright: 0xFFFFFF,
        }
    }
}

pub struct FramebufferTerminal<'a> {
    framebuffer: &'a mut [u32],
    phys_width: usize,
    phys_height: usize,
    pitch: usize,
    logical_width: usize,
    logical_height: usize,
    format: PixelFormat,
    rotation: Rotation,
    font_width: usize,
    font_height: usize,
    font_spacing: usize,
    scale_x: usize,
    scale_y: usize,
    margin: usize,
    cols: usize,
    rows: usize,
    cursor_x: usize,
    cursor_y: usize,
    grid: Vec<Cell>,
    dirty: Vec<bool>,
    config: FramebufferConfig,
    parser: ParserState,
    callback: Option<EventCallback>,
    text_fg: u32,
    text_bg: u32,
    text_fg_default: bool,
    text_bg_default: bool,
    scroll_top: usize,
    scroll_bottom: usize,
}

impl<'a> FramebufferTerminal<'a> {
    pub fn new(
        framebuffer: &'a mut [u32],
        width: usize,
        height: usize,
        mut config: FramebufferConfig,
    ) -> Result<Self, TerminalError> {
        if width == 0 || height == 0 {
            return Err(TerminalError::InvalidDimensions);
        }
        if config.pitch == 0 {
            config.pitch = width * 4;
        }
        if config.pitch < width * 4 || config.pitch % 4 != 0 {
            return Err(TerminalError::InvalidPitch);
        }
        if config.format.validate() == false {
            return Err(TerminalError::InvalidPixelFormat);
        }
        let needed = height
            .checked_mul(config.pitch / 4)
            .ok_or(TerminalError::InvalidDimensions)?;
        if framebuffer.len() < needed {
            return Err(TerminalError::InvalidDimensions);
        }

        let (logical_width, logical_height) = match config.rotation {
            Rotation::Rotate90 | Rotation::Rotate270 => (height, width),
            Rotation::Rotate0 | Rotation::Rotate180 => (width, height),
        };
        if config.margin * 2 >= logical_width || config.margin * 2 >= logical_height {
            return Err(TerminalError::InvalidDimensions);
        }
        let usable_width = logical_width - config.margin * 2;
        let usable_height = logical_height - config.margin * 2;

        let (mut scale_x, mut scale_y) = (config.font_scale_x, config.font_scale_y);
        if scale_x == 0 || scale_y == 0 {
            if logical_width >= 5120 && logical_height >= 2880 {
                scale_x = 4;
                scale_y = 4;
            } else if logical_width >= 2560 && logical_height >= 1440 {
                scale_x = 2;
                scale_y = 2;
            } else {
                scale_x = 1;
                scale_y = 1;
            }
        }

        let font_width = if config.font_width >= 8 {
            config.font_width
        } else {
            8
        };
        let font_height = if config.font_height >= 1 {
            config.font_height
        } else {
            16
        };
        let glyph_width = (font_width + config.font_spacing) * scale_x;
        let glyph_height = font_height * scale_y;
        if glyph_width == 0 || glyph_height == 0 {
            return Err(TerminalError::InvalidDimensions);
        }
        let cols = usable_width / glyph_width;
        let rows = usable_height / glyph_height;
        if cols == 0 || rows == 0 {
            return Err(TerminalError::InvalidDimensions);
        }
        let grid_len = cols
            .checked_mul(rows)
            .ok_or(TerminalError::AllocationFailed)?;
        let mut grid = vec![Cell::default(); grid_len];
        let dirty = vec![false; grid_len];
        for cell in &mut grid {
            cell.fg = config.default_fg;
            cell.bg = config.default_bg;
        }

        let mut parser = ParserState::new();
        parser.autoflush = config.autoflush;

        let mut this = Self {
            framebuffer,
            phys_width: width,
            phys_height: height,
            pitch: config.pitch,
            logical_width,
            logical_height,
            format: config.format,
            rotation: config.rotation,
            font_width,
            font_height,
            font_spacing: config.font_spacing,
            scale_x,
            scale_y,
            margin: config.margin,
            cols,
            rows,
            cursor_x: 0,
            cursor_y: 0,
            grid,
            dirty,
            config,
            parser,
            callback: None,
            text_fg: config.default_fg,
            text_bg: config.default_bg,
            text_fg_default: true,
            text_bg_default: true,
            scroll_top: 0,
            scroll_bottom: rows.saturating_sub(1),
        };
        this.clear(true);
        if config.autoflush {
            this.flush();
        }
        Ok(this)
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    pub fn cursor_position(&self) -> (usize, usize) {
        (self.cursor_x, self.cursor_y)
    }

    pub fn set_cursor_position(&mut self, x: usize, y: usize) {
        self.cursor_x = min(x, self.cols.saturating_sub(1));
        self.cursor_y = min(y, self.rows.saturating_sub(1));
    }

    pub fn set_autoflush(&mut self, enabled: bool) {
        self.parser.autoflush = enabled;
    }

    pub fn set_callback(&mut self, callback: Option<EventCallback>) {
        self.callback = callback;
    }

    pub fn set_text_fg(&mut self, colour: usize, bright: bool) -> bool {
        if colour >= 8 {
            return false;
        }
        self.text_fg = if bright {
            self.config.ansi_bright_colours[colour]
        } else {
            self.config.ansi_colours[colour]
        };
        self.text_fg_default = false;
        true
    }

    pub fn set_text_bg(&mut self, colour: usize, bright: bool) -> bool {
        if colour >= 8 {
            return false;
        }
        self.text_bg = if bright {
            self.config.ansi_bright_colours[colour]
        } else {
            self.config.ansi_colours[colour]
        };
        self.text_bg_default = false;
        true
    }

    pub fn reset_text_fg(&mut self) {
        self.text_fg_default = true;
        self.text_fg = if self.parser.bold {
            self.config.default_fg_bright
        } else {
            self.config.default_fg
        };
    }

    pub fn reset_text_bg(&mut self) {
        self.text_bg_default = true;
        self.text_bg = if self.parser.bg_bold {
            self.config.default_bg_bright
        } else {
            self.config.default_bg
        };
    }

    pub fn clear(&mut self, move_cursor: bool) {
        let fg_default = self.text_fg_default;
        let bg_default = self.text_bg_default;
        let fg = self.text_fg;
        let bg = self.text_bg;
        for (i, cell) in self.grid.iter_mut().enumerate() {
            *cell = Cell {
                ch: ' ',
                fg,
                bg,
                fg_default,
                bg_default,
            };
            self.dirty[i] = true;
        }
        if move_cursor {
            self.cursor_x = 0;
            self.cursor_y = 0;
        }
    }

    pub fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.put_byte(byte);
        }
        if self.parser.autoflush {
            self.flush();
        }
    }

    pub fn write_str(&mut self, text: &str) {
        self.write(text.as_bytes());
    }

    pub fn flush(&mut self) {
        for y in 0..self.rows {
            for x in 0..self.cols {
                let i = y * self.cols + x;
                if self.dirty[i] {
                    self.plot_cell(x, y);
                    self.dirty[i] = false;
                }
            }
        }
    }

    pub fn full_refresh(&mut self) {
        for dirty in &mut self.dirty {
            *dirty = true;
        }
        self.flush();
    }

    pub fn set_framebuffer(&mut self, framebuffer: &'a mut [u32]) {
        self.framebuffer = framebuffer;
    }

    pub fn cell(&self, x: usize, y: usize) -> Option<Cell> {
        if x < self.cols && y < self.rows {
            Some(self.grid[y * self.cols + x])
        } else {
            None
        }
    }

    fn put_byte(&mut self, byte: u8) {
        if self.parser.osc {
            if byte == 0x07 {
                self.finish_osc();
                return;
            }
            if byte == 0x1b {
                self.parser.osc_escape = true;
                return;
            }
            if self.parser.osc_escape {
                if byte == b'\\' {
                    self.finish_osc();
                    return;
                }
                self.parser.osc_escape = false;
                if !self.parser.osc_overflow && self.parser.osc_len < self.parser.osc_buf.len() {
                    self.parser.osc_buf[self.parser.osc_len] = 0x1b;
                    self.parser.osc_len += 1;
                }
            }
            if self.parser.osc_len < self.parser.osc_buf.len() {
                self.parser.osc_buf[self.parser.osc_len] = byte;
                self.parser.osc_len += 1;
            } else {
                self.parser.osc_overflow = true;
            }
            return;
        }

        if self.parser.control_sequence {
            self.put_csi(byte);
            return;
        }
        if self.parser.escape {
            match byte {
                b'[' => {
                    self.parser.control_sequence = true;
                    self.parser.escape = false;
                    self.parser.dec_private = false;
                    self.parser.esc_values_len = 0;
                    self.parser.esc_values = [0; 16];
                }
                b']' => {
                    self.parser.escape = false;
                    self.parser.osc = true;
                    self.parser.osc_escape = false;
                    self.parser.osc_overflow = false;
                    self.parser.osc_len = 0;
                }
                b'7' => {
                    self.parser.saved_cursor = (self.cursor_x, self.cursor_y);
                    self.parser.escape = false;
                }
                b'8' => {
                    let (x, y) = self.parser.saved_cursor;
                    self.set_cursor_position(x, y);
                    self.parser.escape = false;
                }
                b'D' => {
                    self.line_feed();
                    self.parser.escape = false;
                }
                b'M' => {
                    self.reverse_index();
                    self.parser.escape = false;
                }
                b'c' => {
                    self.full_reset();
                    self.parser.escape = false;
                }
                b'Z' => {
                    self.emit(Event::PrivateId);
                    self.parser.escape = false;
                }
                b'(' | b')' => {
                    self.parser.escape = false;
                }
                _ => {
                    self.parser.escape = false;
                }
            }
            return;
        }

        match byte {
            0x1b => self.parser.escape = true,
            b'\r' => self.cursor_x = 0,
            b'\n' => self.line_feed(),
            b'\t' => {
                self.cursor_x = min(
                    ((self.cursor_x / self.parser.tab_size) + 1) * self.parser.tab_size,
                    self.cols.saturating_sub(1),
                )
            }
            0x08 => self.cursor_x = self.cursor_x.saturating_sub(1),
            0x07 => self.emit(Event::Bell),
            0x00..=0x1f | 0x7f => {}
            0x20..=0x7e => self.print_char(byte as char),
            0x80..=0xff => self.print_char(core::char::from_u32(byte as u32).unwrap_or('\u{fffd}')),
        }
    }

    fn put_csi(&mut self, byte: u8) {
        if byte == b'?' && self.parser.esc_values_len == 0 {
            self.parser.dec_private = true;
            return;
        }
        if byte.is_ascii_digit() {
            let i = if self.parser.esc_values_len == 0 {
                0
            } else {
                self.parser.esc_values_len - 1
            };
            if self.parser.esc_values_len == 0 {
                self.parser.esc_values_len = 1;
            }
            let value = self.parser.esc_values[i]
                .saturating_mul(10)
                .saturating_add((byte - b'0') as u32);
            self.parser.esc_values[i] = value;
            return;
        }
        if byte == b';' {
            if self.parser.esc_values_len < self.parser.esc_values.len() {
                self.parser.esc_values_len += 1;
            }
            return;
        }
        if byte.is_ascii_alphabetic() || matches!(byte, b'~' | b'@' | b'`' | b'n') {
            let final_byte = byte;
            let private = self.parser.dec_private;
            let params = self.parser.esc_values;
            let count = self.parser.esc_values_len;
            self.execute_csi(final_byte, private, params, count);
            self.parser.control_sequence = false;
            self.parser.esc_values_len = 0;
            self.parser.esc_values = [0; 16];
        } else if byte.is_ascii_graphic() {
            self.parser.control_sequence = false;
            self.parser.esc_values_len = 0;
        }
    }

    fn execute_csi(&mut self, final_byte: u8, private: bool, params: [u32; 16], count: usize) {
        let first = || {
            if count == 0 {
                1
            } else {
                params[0].max(1) as usize
            }
        };
        match final_byte {
            b'A' => self.cursor_y = self.cursor_y.saturating_sub(first()),
            b'B' | b'e' => self.cursor_y = min(self.cursor_y + first(), self.rows - 1),
            b'C' | b'a' => self.cursor_x = min(self.cursor_x + first(), self.cols - 1),
            b'D' => self.cursor_x = self.cursor_x.saturating_sub(first()),
            b'E' => {
                self.cursor_x = 0;
                self.cursor_y = min(self.cursor_y + first(), self.rows - 1);
            }
            b'F' => {
                self.cursor_x = 0;
                self.cursor_y = self.cursor_y.saturating_sub(first());
            }
            b'H' | b'f' => {
                let row = if count == 0 {
                    1
                } else {
                    params[0].max(1) as usize
                };
                let col = if count > 1 {
                    params[1].max(1) as usize
                } else {
                    1
                };
                self.set_cursor_position(col - 1, row - 1);
            }
            b'd' => {
                self.cursor_y = min(
                    if count == 0 {
                        0
                    } else {
                        (params[0].max(1) - 1) as usize
                    },
                    self.rows - 1,
                )
            }
            b'G' | b'`' => {
                self.cursor_x = min(
                    if count == 0 {
                        0
                    } else {
                        (params[0].max(1) - 1) as usize
                    },
                    self.cols - 1,
                )
            }
            b'J' => self.erase_display(if count == 0 { 0 } else { params[0] }),
            b'K' => self.erase_line(if count == 0 { 0 } else { params[0] }),
            b'S' => self.scroll_up(first()),
            b'T' => self.scroll_down(first()),
            b'L' => self.insert_lines(first()),
            b'M' => self.delete_lines(first()),
            b'P' => self.delete_chars(first()),
            b'@' => self.insert_chars(first()),
            b'm' => self.sgr(params, count),
            b'r' => {
                let top = if count == 0 {
                    0
                } else {
                    (params[0].max(1) - 1) as usize
                };
                let bottom = if count > 1 {
                    min((params[1].max(1) - 1) as usize, self.rows - 1)
                } else {
                    self.rows - 1
                };
                if top <= bottom {
                    self.scroll_top = top;
                    self.scroll_bottom = bottom;
                    self.set_cursor_position(0, if private { top } else { 0 });
                }
            }
            b'h' | b'l' => {
                let set = final_byte == b'h';
                if private {
                    self.emit(Event::Dec { params, count, set });
                    for i in 0..count {
                        match params[i] {
                            25 => self.parser.cursor_enabled = set,
                            1049 => self.full_reset(),
                            _ => {}
                        }
                    }
                } else {
                    for i in 0..count {
                        match params[i] {
                            4 => self.parser.insert_mode = set,
                            _ => {}
                        }
                    }
                    self.emit(Event::Mode { params, count, set });
                }
            }
            b'c' => self.emit(Event::PrivateId),
            b'5' if false => {}
            b'n' => {
                if count == 0 {
                    self.emit(Event::StatusReport);
                } else if params[0] == 5 {
                    self.emit(Event::StatusReport);
                } else if params[0] == 6 {
                    self.emit(Event::CursorPosition {
                        row: self.cursor_y + 1,
                        column: self.cursor_x + 1,
                    });
                }
            }
            b'q' => {
                if count > 0 {
                    self.emit(Event::KeyboardLed(params[0]));
                }
            }
            _ => {}
        }
    }

    fn sgr(&mut self, params: [u32; 16], count: usize) {
        if count == 0 {
            self.parser.bold = false;
            self.parser.bg_bold = false;
            self.parser.reverse_video = false;
            self.reset_text_fg();
            self.reset_text_bg();
            return;
        }
        for i in 0..count {
            match params[i] {
                0 => {
                    self.parser.bold = false;
                    self.parser.bg_bold = false;
                    self.parser.reverse_video = false;
                    self.reset_text_fg();
                    self.reset_text_bg();
                }
                1 => {
                    self.parser.bold = true;
                    self.reset_text_fg();
                }
                22 => {
                    self.parser.bold = false;
                    self.reset_text_fg();
                }
                7 => {
                    self.parser.reverse_video = true;
                }
                27 => {
                    self.parser.reverse_video = false;
                }
                30..=37 => {
                    let c = (params[i] - 30) as usize;
                    self.set_text_fg(c, self.parser.bold);
                }
                40..=47 => {
                    let c = (params[i] - 40) as usize;
                    self.set_text_bg(c, self.parser.bg_bold);
                }
                90..=97 => {
                    let c = (params[i] - 90) as usize;
                    self.set_text_fg(c, true);
                }
                100..=107 => {
                    let c = (params[i] - 100) as usize;
                    self.set_text_bg(c, true);
                }
                39 => self.reset_text_fg(),
                49 => self.reset_text_bg(),
                _ => {}
            }
        }
    }

    fn emit(&mut self, event: Event) {
        if let Some(callback) = self.callback {
            callback(event);
        }
    }

    fn finish_osc(&mut self) {
        let payload = self.parser.osc_buf;
        let len = self.parser.osc_len;
        self.parser.osc = false;
        self.parser.osc_escape = false;
        let mut number = 0u32;
        let mut semicolon = len;
        for i in 0..len {
            if payload[i] == b';' {
                semicolon = i;
                break;
            }
        }
        for i in 0..semicolon {
            if payload[i].is_ascii_digit() {
                number = number
                    .saturating_mul(10)
                    .saturating_add((payload[i] - b'0') as u32);
            } else {
                number = 0;
                break;
            }
        }
        let start = if semicolon < len { semicolon + 1 } else { 0 };
        let mut payload_out = [0u8; 256];
        let out_len = if start < len { len - start } else { 0 };
        payload_out[..out_len.min(256)].copy_from_slice(&payload[start..start + out_len.min(256)]);
        self.emit(Event::Osc {
            number,
            payload: payload_out,
            len: out_len,
        });
    }

    fn print_char(&mut self, ch: char) {
        if self.cursor_x >= self.cols {
            if self.parser.wrap_enabled {
                self.cursor_x = 0;
                self.line_feed();
            } else {
                self.cursor_x = self.cols - 1;
            }
        }
        let i = self.cursor_y * self.cols + self.cursor_x;
        if self.parser.insert_mode {
            self.insert_chars(1);
        }
        self.grid[i] = Cell {
            ch,
            fg: self.text_fg,
            bg: self.text_bg,
            fg_default: self.text_fg_default,
            bg_default: self.text_bg_default,
        };
        self.dirty[i] = true;
        self.cursor_x += 1;
    }

    fn line_feed(&mut self) {
        if self.cursor_y == self.scroll_bottom {
            self.scroll_up(1);
        } else if self.cursor_y < self.rows - 1 {
            self.cursor_y += 1;
        }
    }

    fn scroll_up(&mut self, count: usize) {
        let count = min(count, self.scroll_bottom - self.scroll_top + 1);
        for y in self.scroll_top..=self.scroll_bottom {
            for x in 0..self.cols {
                let dst = y * self.cols + x;
                let src = if y + count <= self.scroll_bottom {
                    (y + count) * self.cols + x
                } else {
                    self.scroll_bottom * self.cols + x
                };
                self.grid[dst] = if y + count <= self.scroll_bottom {
                    self.grid[src]
                } else {
                    blank_cell(
                        self.text_fg,
                        self.text_bg,
                        self.text_fg_default,
                        self.text_bg_default,
                    )
                };
                self.dirty[dst] = true;
            }
        }
    }

    fn scroll_down(&mut self, count: usize) {
        let count = min(count, self.scroll_bottom - self.scroll_top + 1);
        for y in (self.scroll_top..=self.scroll_bottom).rev() {
            for x in 0..self.cols {
                let dst = y * self.cols + x;
                let src_y = y.saturating_sub(count);
                self.grid[dst] = if y >= self.scroll_top + count {
                    self.grid[src_y * self.cols + x]
                } else {
                    blank_cell(
                        self.text_fg,
                        self.text_bg,
                        self.text_fg_default,
                        self.text_bg_default,
                    )
                };
                self.dirty[dst] = true;
            }
        }
    }

    fn reverse_index(&mut self) {
        if self.cursor_y == self.scroll_top {
            self.scroll_down(1);
        } else {
            self.cursor_y = self.cursor_y.saturating_sub(1);
        }
    }

    fn erase_display(&mut self, mode: u32) {
        match mode {
            0 => {
                let i = self.cursor_y * self.cols + self.cursor_x;
                for cell in &mut self.grid[i..] {
                    *cell = blank_cell(
                        self.text_fg,
                        self.text_bg,
                        self.text_fg_default,
                        self.text_bg_default,
                    );
                }
            }
            1 => {
                let i = self.cursor_y * self.cols + self.cursor_x;
                for cell in &mut self.grid[..=i] {
                    *cell = blank_cell(
                        self.text_fg,
                        self.text_bg,
                        self.text_fg_default,
                        self.text_bg_default,
                    );
                }
            }
            2 | 3 => self.clear(false),
            _ => {}
        }
        self.mark_all_dirty();
    }

    fn erase_line(&mut self, mode: u32) {
        let start = self.cursor_y * self.cols;
        match mode {
            0 => {
                for x in self.cursor_x..self.cols {
                    let i = start + x;
                    self.grid[i] = blank_cell(
                        self.text_fg,
                        self.text_bg,
                        self.text_fg_default,
                        self.text_bg_default,
                    );
                    self.dirty[i] = true;
                }
            }
            1 => {
                for x in 0..=self.cursor_x {
                    let i = start + x;
                    self.grid[i] = blank_cell(
                        self.text_fg,
                        self.text_bg,
                        self.text_fg_default,
                        self.text_bg_default,
                    );
                    self.dirty[i] = true;
                }
            }
            2 => {
                for x in 0..self.cols {
                    let i = start + x;
                    self.grid[i] = blank_cell(
                        self.text_fg,
                        self.text_bg,
                        self.text_fg_default,
                        self.text_bg_default,
                    );
                    self.dirty[i] = true;
                }
            }
            _ => {}
        }
    }

    fn insert_lines(&mut self, count: usize) {
        if self.cursor_y < self.scroll_top || self.cursor_y > self.scroll_bottom {
            return;
        }
        let old_bottom = self.scroll_bottom;
        self.scroll_bottom = old_bottom;
        let count = min(count, old_bottom - self.cursor_y + 1);
        for y in (self.cursor_y..=old_bottom).rev() {
            for x in 0..self.cols {
                let dst = y * self.cols + x;
                if y >= self.cursor_y + count {
                    self.grid[dst] = self.grid[(y - count) * self.cols + x];
                } else {
                    self.grid[dst] = blank_cell(
                        self.text_fg,
                        self.text_bg,
                        self.text_fg_default,
                        self.text_bg_default,
                    );
                }
                self.dirty[dst] = true;
            }
        }
    }

    fn delete_lines(&mut self, count: usize) {
        if self.cursor_y < self.scroll_top || self.cursor_y > self.scroll_bottom {
            return;
        }
        let count = min(count, self.scroll_bottom - self.cursor_y + 1);
        for y in self.cursor_y..=self.scroll_bottom {
            for x in 0..self.cols {
                let dst = y * self.cols + x;
                if y + count <= self.scroll_bottom {
                    self.grid[dst] = self.grid[(y + count) * self.cols + x];
                } else {
                    self.grid[dst] = blank_cell(
                        self.text_fg,
                        self.text_bg,
                        self.text_fg_default,
                        self.text_bg_default,
                    );
                }
                self.dirty[dst] = true;
            }
        }
    }

    fn insert_chars(&mut self, count: usize) {
        let count = min(count, self.cols - self.cursor_x);
        let start = self.cursor_y * self.cols;
        for x in ((self.cursor_x + count)..self.cols).rev() {
            self.grid[start + x] = self.grid[start + x - count];
            self.dirty[start + x] = true;
        }
        for x in self.cursor_x..self.cursor_x + count {
            self.grid[start + x] = blank_cell(
                self.text_fg,
                self.text_bg,
                self.text_fg_default,
                self.text_bg_default,
            );
            self.dirty[start + x] = true;
        }
    }

    fn delete_chars(&mut self, count: usize) {
        let count = min(count, self.cols - self.cursor_x);
        let start = self.cursor_y * self.cols;
        for x in self.cursor_x..self.cols {
            let dst = start + x;
            if x + count < self.cols {
                self.grid[dst] = self.grid[dst + count];
            } else {
                self.grid[dst] = blank_cell(
                    self.text_fg,
                    self.text_bg,
                    self.text_fg_default,
                    self.text_bg_default,
                );
            }
            self.dirty[dst] = true;
        }
    }

    fn mark_all_dirty(&mut self) {
        for dirty in &mut self.dirty {
            *dirty = true;
        }
    }

    fn full_reset(&mut self) {
        self.parser = ParserState::new();
        self.parser.autoflush = self.config.autoflush;
        self.cursor_x = 0;
        self.cursor_y = 0;
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.reset_text_fg();
        self.reset_text_bg();
        self.clear(true);
        self.full_refresh();
    }

    fn plot_cell(&mut self, x: usize, y: usize) {
        let cell = self.grid[y * self.cols + x];
        let offset_x = self.margin + x * ((self.font_width + self.font_spacing) * self.scale_x);
        let offset_y = self.margin + y * (self.font_height * self.scale_y);
        let fg_rgb = if cell.fg_default {
            self.config.default_fg
        } else {
            cell.fg
        };
        let bg_rgb = if cell.bg_default {
            self.config.default_bg
        } else {
            cell.bg
        };
        let fg = self.format.pack(fg_rgb);
        let bg = self.format.pack(bg_rgb);

        let glyph_width = (self.font_width + self.font_spacing) * self.scale_x;
        let glyph_height = self.font_height * self.scale_y;
        for py in 0..glyph_height {
            for px in 0..glyph_width {
                let pixel = if px < self.font_width * self.scale_x {
                    let source_x = px / self.scale_x;
                    let source_y = py / self.scale_y;
                    glyph_pixel(cell.ch, source_x, source_y)
                } else {
                    false
                };
                self.plot_physical(offset_x + px, offset_y + py, if pixel { fg } else { bg });
            }
        }
    }

    fn plot_physical(&mut self, logical_x: usize, logical_y: usize, pixel: u32) {
        let (x, y) = match self.rotation {
            Rotation::Rotate0 => (logical_x, logical_y),
            Rotation::Rotate90 => (
                logical_y,
                self.logical_width
                    .saturating_sub(1)
                    .saturating_sub(logical_x),
            ),
            Rotation::Rotate180 => (
                self.logical_width
                    .saturating_sub(1)
                    .saturating_sub(logical_x),
                self.logical_height
                    .saturating_sub(1)
                    .saturating_sub(logical_y),
            ),
            Rotation::Rotate270 => (
                self.logical_height
                    .saturating_sub(1)
                    .saturating_sub(logical_y),
                logical_x,
            ),
        };
        if x >= self.phys_width || y >= self.phys_height {
            return;
        }
        let index = y * (self.pitch / 4) + x;
        if index < self.framebuffer.len() {
            self.framebuffer[index] = pixel;
        }
    }
}

fn blank_cell(fg: u32, bg: u32, fg_default: bool, bg_default: bool) -> Cell {
    Cell {
        ch: ' ',
        fg,
        bg,
        fg_default,
        bg_default,
    }
}

fn glyph_pixel(ch: char, x: usize, y: usize) -> bool {
    let c = ch as usize;
    if c < 256 && y < 16 && x < 8 {
        return (BUILTIN_FONT[c * 16 + y] & (0x80 >> x)) != 0;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_and_writes() {
        let mut pixels = [0u32; 640 * 480];
        let mut config = FramebufferConfig::default();
        config.pitch = 640 * 4;
        config.autoflush = true;
        let mut terminal = FramebufferTerminal::new(&mut pixels, 640, 480, config).unwrap();
        assert!(terminal.dimensions().0 > 0);
        terminal.write_str("Hi");
        assert_eq!(terminal.cursor_position(), (2, 0));
        assert_eq!(terminal.cell(0, 0).unwrap().ch, 'H');
        assert_eq!(terminal.cell(1, 0).unwrap().ch, 'i');
    }

    #[test]
    fn supports_cursor_csi() {
        let mut pixels = [0u32; 320 * 240];
        let mut config = FramebufferConfig::default();
        config.pitch = 320 * 4;
        let mut terminal = FramebufferTerminal::new(&mut pixels, 320, 240, config).unwrap();
        terminal.write(b"\x1b[3;4H");
        assert_eq!(terminal.cursor_position(), (3, 2));
    }

    #[test]
    fn rejects_small_or_mismatched_framebuffers() {
        let mut pixels = [0u32; 8];
        let mut config = FramebufferConfig::default();
        config.pitch = 32;
        assert!(FramebufferTerminal::new(&mut pixels, 8, 8, config).is_err());
    }
}

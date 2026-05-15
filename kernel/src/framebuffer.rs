use crate::interrupt::without_interrupts;
use core::{fmt, ptr};
use font_constants::BACKUP_CHAR;
use lazy_static::lazy_static;
use noto_sans_mono_bitmap::{
    FontWeight, RasterHeight, RasterizedChar, get_raster, get_raster_width,
};
use spin::Mutex;

const LINE_SPACING: usize = 2;
const LETTER_SPACING: usize = 0;
const BORDER_PADDING: usize = 1;

mod font_constants {
    use super::*;

    pub const CHAR_RASTER_HEIGHT: RasterHeight = RasterHeight::Size16;
    pub const CHAR_RASTER_WIDTH: usize = get_raster_width(FontWeight::Regular, CHAR_RASTER_HEIGHT);
    pub const BACKUP_CHAR: char = '�';
    pub const FONT_WEIGHT: FontWeight = FontWeight::Regular;
}

fn get_char_raster(c: char) -> RasterizedChar {
    fn get(c: char) -> Option<RasterizedChar> {
        get_raster(
            c,
            font_constants::FONT_WEIGHT,
            font_constants::CHAR_RASTER_HEIGHT,
        )
    }
    get(c).unwrap_or_else(|| get(BACKUP_CHAR).expect("Should get raster of backup char."))
}

// ── Extracted framebuffer metadata ──────────────────────────────────────────
// Limine's Framebuffer is not Send/Sync and tied to the response lifetime,
// so we snapshot everything we need into plain integers at init time.

struct FbInfo {
    addr: *mut u8,
    width: usize,
    height: usize,
    pitch: usize, // bytes per row (replaces stride * bpp)
    bytes_per_pixel: usize,
    // Limine gives us explicit RGB bit positions — no need for a PixelFormat enum.
    red_shift: u8,
    green_shift: u8,
    blue_shift: u8,
}

// SAFETY: we only ever access this through the Mutex-guarded FrameBufferWriter.
unsafe impl Send for FbInfo {}
unsafe impl Sync for FbInfo {}

// ── Writer ───────────────────────────────────────────────────────────────────

pub struct FrameBufferWriter {
    fb: FbInfo,
    x_pos: usize,
    y_pos: usize,
}

impl FrameBufferWriter {
    fn new(fb: FbInfo) -> Self {
        let mut w = Self {
            fb,
            x_pos: 0,
            y_pos: 0,
        };
        w.clear();
        w
    }

    fn newline(&mut self) {
        self.y_pos += font_constants::CHAR_RASTER_HEIGHT.val() + LINE_SPACING;
        self.carriage_return();
    }

    fn carriage_return(&mut self) {
        self.x_pos = BORDER_PADDING;
    }

    pub fn clear(&mut self) {
        self.x_pos = BORDER_PADDING;
        self.y_pos = BORDER_PADDING;
        // Zero every byte in the framebuffer
        let len = self.fb.pitch * self.fb.height;
        unsafe {
            ptr::write_bytes(self.fb.addr, 0, len);
        }
    }

    fn write_char(&mut self, c: char) {
        match c {
            '\n' => self.newline(),
            '\r' => self.carriage_return(),
            c => {
                if self.x_pos + font_constants::CHAR_RASTER_WIDTH >= self.fb.width {
                    self.newline();
                }
                if self.y_pos + font_constants::CHAR_RASTER_HEIGHT.val() + BORDER_PADDING
                    >= self.fb.height
                {
                    self.clear();
                }
                self.write_rendered_char(get_char_raster(c));
            }
        }
    }

    fn write_rendered_char(&mut self, rendered_char: RasterizedChar) {
        for (y, row) in rendered_char.raster().iter().enumerate() {
            for (x, &intensity) in row.iter().enumerate() {
                self.write_pixel(self.x_pos + x, self.y_pos + y, intensity);
            }
        }
        self.x_pos += rendered_char.width() + LETTER_SPACING;
    }

    fn write_pixel(&mut self, x: usize, y: usize, intensity: u8) {
        // Build a 32-bit colour from the per-channel bit positions Limine reports.
        // We use the intensity value for all three channels → white-on-black text.
        let i = intensity as u32;
        let color: u32 =
            (i << self.fb.red_shift) | (i << self.fb.green_shift) | (i << self.fb.blue_shift);

        let byte_offset = y * self.fb.pitch + x * self.fb.bytes_per_pixel;

        unsafe {
            let pixel = self.fb.addr.add(byte_offset) as *mut u32;
            ptr::write_volatile(pixel, color);
        }
    }
}

unsafe impl Send for FrameBufferWriter {}
unsafe impl Sync for FrameBufferWriter {}

impl fmt::Write for FrameBufferWriter {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for c in s.chars() {
            self.write_char(c);
        }
        Ok(())
    }
}

// ── Global writer + Limine request ───────────────────────────────────────────

lazy_static! {
    pub static ref WRITER: Mutex<Option<FrameBufferWriter>> = Mutex::new(None);
}

/// Call once from `kernel_main`, before any `print!`/`println!`.
use limine::response::FramebufferResponse;

pub fn init(response: &FramebufferResponse) {
    let fb = response
        .framebuffers()
        .next()
        .expect("No framebuffers found");

    let info = FbInfo {
        addr: fb.addr() as *mut u8,
        width: fb.width() as usize,
        height: fb.height() as usize,
        pitch: fb.pitch() as usize,
        bytes_per_pixel: (fb.bpp() / 8) as usize,
        red_shift: fb.red_mask_shift(),
        green_shift: fb.green_mask_shift(),
        blue_shift: fb.blue_mask_shift(),
    };

    *WRITER.lock() = Some(FrameBufferWriter::new(info));
}

// ── Internal print helper ─────────────────────────────────────────────────────

#[doc(hidden)]
pub fn _print(args: fmt::Arguments) {
    use fmt::Write;
    without_interrupts(|| {
        if let Some(writer) = WRITER.lock().as_mut() {
            writer.write_fmt(args).unwrap();
        }
    });
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => ($crate::framebuffer::_print(format_args!($($arg)*)));
}

#[macro_export]
macro_rules! println {
    () => ($crate::print!("\n"));
    ($($arg:tt)*) => ($crate::print!("{}\n", format_args!($($arg)*)));
}

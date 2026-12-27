use crate::interrupt::without_interrupts;
use core::{
    fmt,
    ptr::{self},
};
use lazy_static::lazy_static;
use limine::request::FramebufferRequest;
use noto_sans_mono_bitmap::{FontWeight, RasterHeight, get_raster};
use spin::Mutex;

const SCROLL_DELAY: i32 = 100000;

struct FrameBufferWriter {
    width: usize,
    height: usize,
    addr: *mut u8,
    font_weight: FontWeight,
    raster_height: RasterHeight,
    ypos: usize,
    xpos: usize,
    pixel_width: usize,
    pitch: usize,
    red_mask_size: u8,
    red_mask_shift: u8,
    green_mask_size: u8,
    green_mask_shift: u8,
    blue_mask_size: u8,
    blue_mask_shift: u8,
}

impl FrameBufferWriter {
    fn putpixel(&mut self, x: usize, y: usize, color: usize, intensity: u8) {
        let loc = x * self.pixel_width + y * self.pitch;
        let r = {
            let r = (color >> self.red_mask_shift) & ((1 << self.red_mask_size) - 1);
            (r * intensity as usize) / 255
        };
        let g = {
            let g = (color >> self.green_mask_shift) & ((1 << self.green_mask_size) - 1);
            (g * intensity as usize) / 255
        };
        let b = {
            let b = (color >> self.blue_mask_shift) & ((1 << self.blue_mask_size) - 1);
            (b * intensity as usize) / 255
        };

        unsafe {
            self.addr.add(loc).write_volatile(b as u8);
            self.addr.add(loc + 1).write_volatile(g as u8);
            self.addr.add(loc + 2).write_volatile(r as u8);
        }
    }

    fn scroll(&mut self) {
        let line_height = RasterHeight::Size16 as usize;
        let rows_to_scroll_bytes = line_height * self.pitch;

        let total_bytes = self.width * self.height * self.pixel_width;

        if total_bytes <= rows_to_scroll_bytes {
            return;
        }

        let elements_to_move = total_bytes - rows_to_scroll_bytes;

        unsafe {
            let base_ptr = self.addr;

            let src = base_ptr.add(rows_to_scroll_bytes);
            let dst = base_ptr;

            ptr::copy(src, dst, elements_to_move);

            let tail_ptr = base_ptr.add(elements_to_move);
            ptr::write_bytes(tail_ptr, 0, rows_to_scroll_bytes);
        }
        for _ in 0..SCROLL_DELAY {
            core::hint::spin_loop();
        }
        self.ypos = self.ypos.saturating_sub(line_height);
        self.xpos = 0;
    }
    fn clear(&mut self) {
        self.xpos = 0;
        self.ypos = 0;
        unsafe {
            self.addr.write_bytes(0, self.width * self.height);
        }
    }

    fn newline(&mut self) {
        let line_height = RasterHeight::Size16 as usize;
        self.xpos = 0;

        if self.ypos + line_height * 2 > self.height {
            self.scroll();
        } else {
            self.ypos += line_height;
        }
    }

    pub fn cr(&mut self) {
        self.xpos = 0;
    }

    fn write_char(&mut self, c: char) {
        match c {
            '\n' => self.newline(),
            '\r' => self.cr(),
            c => {
                // don't panic on a missing glyph: WRITER is locked here, so the
                // panic handler's println! would deadlock
                let raster = get_raster(c, self.font_weight, self.raster_height)
                    .or_else(|| get_raster('?', self.font_weight, self.raster_height))
                    .expect("Unable to get raster for the character");

                if self.xpos + raster.width() >= self.width {
                    self.newline();
                }

                if self.ypos + raster.height() >= self.height {
                    self.scroll();
                }

                let font_arr = raster.raster();

                for (y, row) in font_arr.iter().enumerate() {
                    for (x, &intensity) in row.iter().enumerate() {
                        self.putpixel(self.xpos + x, self.ypos + y, 0xffffff, intensity);
                    }
                }
                self.xpos += raster.width() + 2;
                if self.xpos >= self.width {
                    self.newline();
                }
            }
        }
    }
}

impl fmt::Write for FrameBufferWriter {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for c in s.chars() {
            self.write_char(c);
        }
        Ok(())
    }
}

#[used]
#[unsafe(link_section = ".requests")]
static FRAMEBUFFER_REQUEST: FramebufferRequest = FramebufferRequest::new();

unsafe impl Send for FrameBufferWriter {}
unsafe impl Sync for FrameBufferWriter {}

lazy_static! {
    static ref WRITER: Mutex<FrameBufferWriter> = {
        let fb_response = FRAMEBUFFER_REQUEST
            .get_response()
            .expect("no framebuffer from limine");

        let fb = fb_response.framebuffers().next().unwrap();
        let width = fb.width() as usize;
        let height = fb.height() as usize;
        Mutex::new(FrameBufferWriter {
            width,
            height,
            addr: fb.addr(),
            red_mask_size: fb.red_mask_size(),
            red_mask_shift: fb.red_mask_shift(),
            green_mask_size: fb.green_mask_size(),
            green_mask_shift: fb.green_mask_shift(),
            blue_mask_size: fb.blue_mask_size(),
            blue_mask_shift: fb.blue_mask_shift(),
            font_weight: FontWeight::Regular,
            raster_height: RasterHeight::Size16,
            pitch: fb.pitch() as usize,
            pixel_width: fb.bpp() as usize >> 3,
            xpos: 0,
            ypos: 0,
        })
    };
}

#[doc(hidden)]
pub fn _print(args: fmt::Arguments) {
    use fmt::Write;
    without_interrupts(|| {
        let mut guard = WRITER.lock();
        guard.write_fmt(args).unwrap();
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

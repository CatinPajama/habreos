use spin::Mutex;

use crate::port::PortIO;

pub struct Keyboard<const N: usize> {
    buffer: [u8; N],
    start: usize,
    end: usize,
    len: usize,
}

lazy_static::lazy_static! {
    pub static ref KEYBOARD : Mutex<Keyboard<64>> = Mutex::new(Keyboard::new());
}

impl<const N: usize> Keyboard<N> {
    fn new() -> Keyboard<N> {
        Keyboard {
            buffer: [0; N],
            start: 0,
            end: 0,
            len: 0,
        }
    }
    pub fn write(&mut self) {
        let scancode: u8 = unsafe { PortIO::read(0x60) };
        self.buffer[self.end] = scancode;
        self.end = (self.end + 1) % N;
        self.len += 1;
    }
    pub fn read(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let chr = self.buffer[self.start];
        self.start = (self.start + 1) % N;
        self.len -= 1;
        Some(chr)
    }
}

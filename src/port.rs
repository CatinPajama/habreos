use core::arch::asm;
/*
pub struct Port {
    port: u16,
}

impl Port {
    pub fn new(port: u16) -> Port {
        Port { port }
    }
    pub fn write(&mut self, val: u32) {
        unsafe {
            asm!(
                "out dx, eax",
                in("dx") self.port,
                in("eax") val
            )
        }
    }
    pub fn read()
}
*/
use core::marker::PhantomData;

pub struct Port<T: PortIO> {
    port: u16,
    _phantom: PhantomData<T>,
}

impl<T: PortIO> Port<T> {
    pub const fn new(port: u16) -> Self {
        Port {
            port,
            _phantom: PhantomData,
        }
    }

    pub fn write(&mut self, value: T) {
        unsafe { T::write(self.port, value) };
    }

    pub fn read(&self) -> T {
        unsafe { T::read(self.port) }
    }
}
pub trait PortIO {
    unsafe fn write(port: u16, value: Self);
    unsafe fn read(port: u16) -> Self;
}

impl PortIO for u8 {
    unsafe fn write(port: u16, value: Self) {
        unsafe {
            asm!("out dx, al", in("dx") port, in("al") value);
        }
    }
    unsafe fn read(port: u16) -> Self {
        let value: u8;
        unsafe {
            asm!("in al, dx", out("al") value, in("dx") port);
        }
        value
    }
}

impl PortIO for u16 {
    unsafe fn write(port: u16, value: Self) {
        unsafe {
            asm!("out dx, ax", in("dx") port, in("ax") value);
        }
    }
    unsafe fn read(port: u16) -> Self {
        let value: u16;
        unsafe {
            core::arch::asm!("in ax, dx", out("ax") value, in("dx") port);
        }
        value
    }
}

impl PortIO for u32 {
    unsafe fn write(port: u16, value: Self) {
        unsafe {
            asm!("out dx, eax", in("dx") port, in("eax") value);
        }
    }
    unsafe fn read(port: u16) -> Self {
        let value: u32;
        unsafe {
            core::arch::asm!("in eax, dx", out("eax") value, in("dx") port);
        }
        value
    }
}

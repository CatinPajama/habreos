use crate::port::{Port, PortIO};
use lazy_static::lazy_static;
use spin::Mutex;
pub struct Serial {
    port: u16,
}

lazy_static! {
    pub static ref SERIAL1: Mutex<Serial> = Mutex::new(Serial::new(0x3F8));
}

impl Serial {
    fn new(port: u16) -> Serial {
        Self::init_serial(port);
        Serial { port }
    }
    fn init_serial(port: u16) {
        unsafe {
            PortIO::write(port + 1, 0x00 as u8);
            PortIO::write(port + 3, 0x80 as u8);
            PortIO::write(port + 0, 0x03 as u8);
            PortIO::write(port + 1, 0x00 as u8);
            PortIO::write(port + 3, 0x03 as u8);
            PortIO::write(port + 2, 0xC7 as u8);
            PortIO::write(port + 4, 0x0B as u8);
            PortIO::write(port + 4, 0x1E as u8);
            PortIO::write(port + 0, 0xAE as u8);

            let data: u8 = PortIO::read(port + 0);
            if data != 0xAE as u8 {
                panic!("Error reading port {}", port);
            }

            PortIO::write(port + 4, 0x0F as u8);
        }
    }

    fn _serial_received(port: u16) -> bool {
        let received: u8 = unsafe { PortIO::read(port + 5) };
        return received & 1 == 1;
    }

    fn read(&self) -> u8 {
        while !Self::_serial_received(self.port) {}
        unsafe { PortIO::read(self.port) }
    }

    fn is_transmit_empty(port: u16) -> bool {
        let received: u8 = unsafe { PortIO::read(port + 5) };
        return received & 0x20 > 0;
    }

    fn write_serial(&self, a: u8) {
        while !Self::is_transmit_empty(self.port) {}
        unsafe { PortIO::write(self.port, a) };
    }
}

impl core::fmt::Write for Serial {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for c in s.bytes() {
            self.write_serial(c);
        }
        Ok(())
    }
}

#[doc(hidden)]
pub fn _print(args: ::core::fmt::Arguments) {
    use core::fmt::Write;
    SERIAL1
        .lock()
        .write_fmt(args)
        .expect("Printing to serial failed");
}

/// Prints to the host through the serial interface.
#[macro_export]
macro_rules! serial_print {
    ($($arg:tt)*) => {
        $crate::serial::_print(format_args!($($arg)*));
    };
}

/// Prints to the host through the serial interface, appending a newline.
#[macro_export]
macro_rules! serial_println {
    () => ($crate::serial_print!("\n"));
    ($fmt:expr) => ($crate::serial_print!(concat!($fmt, "\n")));
    ($fmt:expr, $($arg:tt)*) => ($crate::serial_print!(
        concat!($fmt, "\n"), $($arg)*));
}

use crate::port::outb;
use lazy_static::lazy_static;
use spin::Mutex;

const PIC1: u16 = 0x20;
const PIC2: u16 = 0xA0;

const PIC1_COMMAND: u16 = PIC1;
const PIC1_DATA: u16 = PIC1 + 1;
const PIC2_COMMAND: u16 = PIC2;
const PIC2_DATA: u16 = PIC2 + 1;

const ICW1_ICW4: u8 = 0x01;
// const ICW1_SINGLE: u8 = 0x02;
// const ICW1_INTERVAL4: u8 = 0x04;
// const ICW1_LEVEL: u8 = 0x08;
const ICW1_INIT: u8 = 0x10;
const ICW4_8086: u8 = 0x01;
// const ICW4_AUTO: u8 = 0x02;
// const ICW4_BUF_SLAVE: u8 = 0x08;
// const ICW4_BUF_MASTER: u8 = 0x0C;
// const ICW4_SFNM: u8 = 0x10;
const CASCADE_IRQ: u8 = 2;
const PIC_EOI: u8 = 0x20;

pub struct Pic;

lazy_static! {
    pub static ref PIC: Mutex<Pic> = Mutex::new(Pic {});
}
fn io_wait() {
    unsafe {
        outb(0x80, 0);
    };
}
impl Pic {
    pub fn init(&self, offset1: u8, offset2: u8) {
        unsafe {
            outb(PIC1_COMMAND, ICW1_INIT | ICW1_ICW4);
            io_wait();
            outb(PIC2_COMMAND, ICW1_INIT | ICW1_ICW4);
            io_wait();
            outb(PIC1_DATA, offset1);
            io_wait();
            outb(PIC2_DATA, offset2);
            io_wait();
            outb(PIC1_DATA, 1 << CASCADE_IRQ);
            io_wait();
            outb(PIC2_DATA, 2);
            io_wait();
            outb(PIC1_DATA, ICW4_8086);
            io_wait();
            outb(PIC2_DATA, ICW4_8086);
            io_wait();

            outb(PIC1_DATA, 0);
            outb(PIC2_DATA, 0);
        }
    }

    pub fn pic_send_eoi(&self, irq: u8) {
        if irq >= 8 {
            unsafe {
                outb(PIC2_COMMAND, PIC_EOI);
            };
        }
        unsafe {
            outb(PIC1_COMMAND, PIC_EOI);
        }
    }
}

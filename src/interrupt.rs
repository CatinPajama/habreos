use crate::keyboard::KEYBOARD;
use crate::port::PortIO;
use crate::registers::rflag;
use crate::{pic::PIC, print};
use core::arch::asm;

use crate::println;
use lazy_static::lazy_static;
use spin::Mutex;

pub fn enable() {
    unsafe { asm!("sti") }
}

pub fn are_interrupts_enabled() -> bool {
    let rflag = rflag::Rflag::read();
    rflag.0 & rflag::RflagDescription::InterruptEnableFlag as u64 != 0
}

pub fn without_interrupts<F: FnOnce()>(f: F) {
    let interrupt_enabled = are_interrupts_enabled();
    if interrupt_enabled {
        unsafe { asm!("cli") }
    }
    f();
    if interrupt_enabled {
        enable();
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct IdtEntry {
    fptr_lower: u16,
    gdt_selector: u16,
    options: u16,
    fptr_middle: u16,
    fptr_top: u32,
    reserved: u32,
}
#[repr(transparent)]
pub struct Idt([IdtEntry; 256]);

lazy_static! {
    pub static ref IDT: Mutex<Idt> = Mutex::new(Idt::new());
}

#[repr(C, packed)]
pub struct Idtr {
    pub limit: u16,
    pub base: u64,
}

impl Idt {
    fn new() -> Idt {
        let buffer = [IdtEntry::default(); 256];
        let mut idt = Idt(buffer);
        idt.add(3, breakpoint_handler as *const () as u64);
        idt.add(8, double_fault_handler as *const () as u64);
        idt.add(0x20, timer_handler as *const () as u64);
        idt.add(0x21, keyboard_interrupt_handler as *const () as u64);
        idt
    }
    fn add(&mut self, vec_no: u8, fptr: u64) {
        let fptr_top = (fptr >> 32) as u32;
        let fptr_middle = (fptr >> 16) as u16;
        let fptr_lower = fptr as u16;
        self.0[vec_no as usize] = IdtEntry {
            fptr_lower,
            gdt_selector: 0x08,
            options: 0x8E01,
            fptr_middle,
            fptr_top,
            reserved: 0,
        }
    }

    pub fn init(&self) {
        let idtr = Idtr {
            limit: 4095,
            base: &raw const *self as u64,
        };

        unsafe {
            asm!(
                "lidt [{}]",
                in(reg) &idtr,
            );
        }
    }
}
#[repr(C)]
#[derive(Debug)]
struct InterruptStackFrame {
    ss: u64,
    rsp: u64,
    rflags: u64,
    cs: u64,
    rip: u64,
}

extern "x86-interrupt" fn breakpoint_handler(stack_frame: InterruptStackFrame) {
    println!("Breakpoint \n{:#?}", stack_frame);
}

extern "x86-interrupt" fn timer_handler(_stack_frame: InterruptStackFrame) {
    print!(".");
    PIC.lock().pic_send_eoi(0x20);
}

extern "x86-interrupt" fn keyboard_interrupt_handler(_stack_frame: InterruptStackFrame) {
    print!(".");
    KEYBOARD.lock().write();
    PIC.lock().pic_send_eoi(0x21);
}

extern "x86-interrupt" fn double_fault_handler(
    stack_frame: InterruptStackFrame,
    _error_code: u64,
) -> ! {
    panic!("Double Fault Occurred \n{:#?}", stack_frame);
}

#[test_case]
fn test_breakpoint_exception() {
    unsafe {
        core::arch::asm!("int3");
    }
}

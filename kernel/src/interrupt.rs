use crate::keyboard::KEYBOARD;
use crate::pic::PIC;
use crate::registers::cr2::ErrorCode;
use crate::registers::{cr2, rflag};
use core::arch::asm;

use crate::{halt, println};
use lazy_static::lazy_static;
use spin::Mutex;

pub fn enable() {
    unsafe { asm!("sti") }
}

pub fn are_interrupts_enabled() -> bool {
    let rflag = rflag::Rflag::read();

    rflag
        .flags()
        .contains(rflag::RflagFlags::InterruptEnableFlag)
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
    pub static ref IDT: Idt = Idt::new();
}

#[repr(C, packed)]
pub struct Idtr {
    pub limit: u16,
    pub base: u64,
}

#[repr(C)]
enum InterruptVectorNumber {
    Breakpoint = 3,
    DoubleFault = 8,
    Timer = 0x20,
    Keyboard = 0x21,
    PageFault = 0xE,
}
impl Idt {
    fn new() -> Idt {
        let buffer = [IdtEntry::default(); 256];
        let mut idt = Idt(buffer);
        idt.add(
            InterruptVectorNumber::Breakpoint,
            breakpoint_handler as *const () as u64,
            0xEE00,
        );
        idt.add(
            InterruptVectorNumber::DoubleFault,
            double_fault_handler as *const () as u64,
            0x8E01,
        );
        idt.add(
            InterruptVectorNumber::Timer,
            timer_handler as *const () as u64,
            0x8E00,
        );

        idt.add(
            InterruptVectorNumber::Keyboard,
            keyboard_interrupt_handler as *const () as u64,
            0x8E00,
        );
        idt.add(
            InterruptVectorNumber::PageFault,
            page_fault_handler as *const () as u64,
            0x8E00,
        );
        idt
    }
    fn add(&mut self, vector: InterruptVectorNumber, fptr: u64, options: u16) {
        let fptr_top = (fptr >> 32) as u32;
        let fptr_middle = (fptr >> 16) as u16;
        let fptr_lower = fptr as u16;
        self.0[vector as usize] = IdtEntry {
            fptr_lower,
            gdt_selector: 0x08,
            options,
            fptr_middle,
            fptr_top,
            reserved: 0,
        }
    }

    pub fn init(&self) {
        let idtr = Idtr {
            limit: size_of::<Idt>() as u16 - 1,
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
    rip: u64,
    cs: u64,
    rflags: u64,
    rsp: u64,
    ss: u64,
}

extern "x86-interrupt" fn breakpoint_handler(stack_frame: InterruptStackFrame) {
    println!("Breakpoint \n{:#?}", stack_frame);
}

extern "x86-interrupt" fn timer_handler(_stack_frame: InterruptStackFrame) {
    // print!(".");
    PIC.lock().pic_send_eoi(0x20);
}

extern "x86-interrupt" fn keyboard_interrupt_handler(_stack_frame: InterruptStackFrame) {
    KEYBOARD.lock().write();
    PIC.lock().pic_send_eoi(0x21);
}

extern "x86-interrupt" fn double_fault_handler(
    stack_frame: InterruptStackFrame,
    _error_code: u64,
) -> ! {
    panic!("Double Fault Occurred \n{:#?}", stack_frame);
}

extern "x86-interrupt" fn page_fault_handler(stack_frame: InterruptStackFrame, error_code: u32) {
    println!("EXCEPTION: PAGE FAULT");
    println!("Accessed Address: {:x}", cr2::read());

    println!("Error Code: {:?}", error_code);
    println!("{:#?}", stack_frame);
    halt();
}

#[test_case]
fn test_breakpoint_exception() {
    unsafe {
        core::arch::asm!("int3");
    }
}

use core::arch::asm;

use crate::println;
use lazy_static::lazy_static;
use spin::Mutex;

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
        idt.add(3);
        idt
    }
    fn add(&mut self, vec_no: u8) {
        let fptr = breakpoint_handler as u64;
        let fptr_top = (fptr >> 32) as u32;
        let fptr_middle = (fptr >> 16) as u16;
        let fptr_lower = fptr as u16;
        self.0[vec_no as usize] = IdtEntry {
            fptr_lower,
            gdt_selector: 0x08,
            options: 0x8E00,
            fptr_middle,
            fptr_top,
            reserved: 0,
        }
    }
    /*
    pub fn init(&mut self) {
        unsafe {
            asm!(
                "lidt [{}]",     // Load IDT from the address in the register
                in(reg) &idtr,   // Pass the address of the idtr struct
                options(readonly, nostack, preserves_flags)
            );
            core::arch::asm!("sti");
        }
    }
    */
    pub fn init(&self) {
        let idtr = Idtr {
            limit: 4095,
            base: self as *const _ as u64,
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

#[test_case]
fn test_breakpoint_exception() {
    unsafe {
        core::arch::asm!("int3");
    }
}

use crate::keyboard::KEYBOARD;
use crate::page::PHYS_MEM_OFFSET;
use crate::pci::DISK_MANAGER;
use crate::pic::PIC;
use crate::registers::{cr2, rflag};
use crate::userspace::{Pid, TASK_QUEUE};
use core::arch::{asm, naked_asm};

use crate::{halt, println, serial_println};
use alloc::string::String;
use lazy_static::lazy_static;

pub fn enable() {
    unsafe { asm!("sti") }
}

pub fn are_interrupts_enabled() -> bool {
    let rflag = rflag::Rflag::read();

    rflag
        .flags()
        .contains(rflag::RflagFlags::InterruptEnableFlag)
}

pub fn without_interrupts<F: FnOnce() -> R, R>(f: F) -> R {
    let interrupt_enabled = are_interrupts_enabled();
    if interrupt_enabled {
        unsafe { asm!("cli") }
    }
    let result = f();
    if interrupt_enabled {
        enable();
    }
    result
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
    AtaDma = 0x2E,
    AtaDma2 = 0x2F,
}
impl Idt {
    fn new() -> Self {
        let buffer = [IdtEntry::default(); 256];
        let mut idt = Self(buffer);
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
        idt.add(
            InterruptVectorNumber::AtaDma,
            ata_handler as *const () as u64,
            0x8E00,
        );
        idt.add(
            InterruptVectorNumber::AtaDma2,
            ata_handler_2 as *const () as u64,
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
            limit: size_of::<Self>() as u16 - 1,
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

extern "x86-interrupt" fn ata_handler_2(stack_frame: InterruptStackFrame) {
    serial_println!("LOOOL");
}

extern "x86-interrupt" fn ata_handler(_stack_frame: InterruptStackFrame) {
    let mut guard = DISK_MANAGER.lock();

    let disk_manager = guard.as_mut().unwrap();

    let disk_request = disk_manager
        .complete_current()
        .expect("ATA interrupt with no pending request");
    let buffer_index = disk_request.buffer_index;

    // if disk_request.pid == Pid(0) {
    disk_manager.update_superblock(
        u32::try_from(
            disk_manager
                .buffer(buffer_index)
                .expect("completed request has no kernel buffer")
                .phys_addr()
                .0,
        )
        .expect("KernelBuffer is not DMA addressable"),
    );
    // }

    // println!("Disk request : {:?}", disk_request);

    //     if let Some(buffer) = disk_manager.buffer(buffer_index) {
    //         let addr = buffer.as_ptr();
    //         let len = buffer.len().min(50);
    //         let str = unsafe { core::slice::from_raw_parts(addr, len) };
    //         str.chunks(16).for_each(|c| {
    //             println!(
    //                 "{}",
    //                 c.iter()
    //                     .map(|&b| if (0x20..0x7f).contains(&b) {
    //                         b as char
    //                     } else {
    //                         '.'
    //                     })
    //                     .collect::<String>()
    //             )
    //         });
    //     }
    //
    disk_manager.reset();
    TASK_QUEUE.lock().wake(disk_request.pid);
    let _ = disk_manager.start_dma();
    PIC.lock().pic_send_eoi(0x20);
}

#[unsafe(naked)]
fn timer_handler() {
    naked_asm!(
        "push r15; push r14; push r13; push r12; push r11; push r10; push r9;\
         push r8; push rdi; push rsi; push rdx; push rcx; push rbx; push rax; push rbp;\
         mov rdi, rsp;\
         call {};\
         mov rsp ,rax;\
         pop rbp; pop rax; pop rbx; pop rcx; pop rdx; pop rsi; pop rdi; pop r8; pop r9;\
         pop r10; pop r11; pop r12; pop r13; pop r14; pop r15; iretq",
         sym switch_task
    );
}

#[unsafe(no_mangle)]
extern "C" fn switch_task(rsp: u64) -> u64 {
    // let ctx: *const Context = rsp as *const Context;
    TASK_QUEUE.lock().save_context(rsp);
    PIC.lock().pic_send_eoi(0x20);

    TASK_QUEUE.lock().clear_zombies();
    let rsp = TASK_QUEUE.lock().run_next().unwrap_or(rsp);

    // println!("switching task {rsp}");
    rsp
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

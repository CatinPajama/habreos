use core::arch::{asm, naked_asm};

use alloc::vec::Vec;

use crate::{
    page::{BootInfoFrameAllocator, PageTableEntryFlags, PhysFrame, map_page, translate_addr},
    println,
};

const MSR_STAR: usize = 0xc0000081;
const MSR_LSTAR: usize = 0xc0000082;
const MSR_FMASK: usize = 0xc0000084;

pub unsafe fn init_syscalls() {
    let handler_addr = handle_syscall as *const () as u64;
    unsafe {
        asm!("mov ecx, 0xC0000080", "rdmsr", "or eax, 1", "wrmsr",);
        asm!(
            "xor rdx, rdx",
            "mov rax, 0x200",
            "wrmsr",
            in("rcx") MSR_FMASK
        );
        asm!(
            "mov rdx, rax",
            "shr rdx, 32",
            "wrmsr",
            in("rax") handler_addr,
            in("rcx") MSR_LSTAR
        );
        asm!(
            "xor rax, rax",
            "mov rdx, 0x230008",
            "wrmsr",
            in("rcx") MSR_STAR
        );
    }
}

#[unsafe(naked)]
unsafe fn handle_syscall() {
    unsafe {
        naked_asm!(
            "push rcx",
            "push r11",
            "push rbp",
            "push rbx",
            "push r12",
            "push r13",
            "push r14",
            "push r15",

            "push rax",
            "call {}",
            "pop rax",

            "pop r15",
            "pop r14",
            "pop r13",
            "pop r12",
            "pop rbx",
            "pop rbp",
            "pop r11",
            "pop rcx",
            "sysretq",
            sym syscall_inner
        );
    }
}

#[unsafe(no_mangle)]
fn syscall_inner() {
    let standard_array = [10, 20, 30, 40, 50];
    let mut accumulator = 0;
    for &val in standard_array.iter() {
        accumulator += val * 2;
    }

    // Now try to read your syscall arguments
    let syscall: u64;
    let arg0: u64;
    let arg1: u64;
    let arg2: u64;
    let arg3: u64;
    unsafe {
        asm!("nop", out("rax") syscall, out("rdi") arg0, out("rsi") arg1, out("rdx") arg2, out("r10") arg3);
    }

    // Print the values AND our dummy accumulator so the compiler doesn't optimize it away
    println!("{syscall} {arg0} {arg1} {arg2} {arg3} (acc: {accumulator})");
}

pub unsafe fn jmp_to_usermode(code: u64, stack_end: u64) {
    const USER_CS: u64 = 0x33;
    const USER_SS: u64 = 0x2B;

    unsafe {
        core::arch::asm!(
            "push {ss}",
            "push {rsp}",
            "pushfq",
            "push {cs}",
            "push {rip}",
            "iretq",
            ss  = in(reg) USER_SS,
            rsp = in(reg) stack_end,
            cs  = in(reg) USER_CS,
            rip = in(reg) code,
        );
    }
}

// #[inline(never)]
// pub extern "C" fn user_fn() -> ! {
//     unsafe {
//         asm!("syscall");
//     }
//     loop {}
// }
//
pub unsafe fn user_fn() {
    asm!(
        "\
        3:
        mov rax, 0xCA11
        mov rdi, 10
        mov rsi, 20
        mov rdx, 30
        mov r10, 40
        syscall
        jmp 3b
    "
    );
}

pub fn exec_fn_in_userspace(
    fn_virt_addr: u64,
    mut boot_info_frame_allocator: &mut BootInfoFrameAllocator,
    phys_mem_offset: u64,
) {
    let fn_phys_addr = translate_addr(fn_virt_addr, phys_mem_offset).unwrap();
    let page_phys_start = (fn_phys_addr >> 12) << 12;
    let fn_page_offset = fn_phys_addr - page_phys_start;
    let userspace_fn_virt_base: u64 = 0x400000;
    let userspace_fn_virt = userspace_fn_virt_base + fn_page_offset;

    map_page(
        userspace_fn_virt_base,
        PhysFrame::new(page_phys_start),
        &mut boot_info_frame_allocator,
        phys_mem_offset,
        PageTableEntryFlags::PRESENT
            | PageTableEntryFlags::WRITABLE
            | PageTableEntryFlags::USER_ACCESSIBLE,
    );

    let mut stack_space: Vec<u8> = Vec::with_capacity(0x1000);
    let stack_virt = stack_space.as_mut_ptr() as u64;
    let stack_phys = translate_addr(stack_virt, phys_mem_offset).unwrap();

    let stack_phys_aligned = (stack_phys >> 12) << 12;

    map_page(
        0x800000,
        PhysFrame::new(stack_phys_aligned),
        &mut boot_info_frame_allocator,
        phys_mem_offset,
        PageTableEntryFlags::PRESENT
            | PageTableEntryFlags::WRITABLE
            | PageTableEntryFlags::USER_ACCESSIBLE,
    );

    unsafe {
        jmp_to_usermode(userspace_fn_virt, 0x800000 + 0x1000);
    }
}

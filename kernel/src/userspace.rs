use core::arch::{asm, naked_asm};

use alloc::vec::Vec;

use crate::{
    halt,
    page::{
        BootInfoFrameAllocator, Page, PageSize4KB, PageTableEntryFlags, PhysFrame, VirtAddr,
        translate_virt_addr_to_phys,
    },
    println,
};

const MSR_STAR: usize = 0xc0000081;
const MSR_LSTAR: usize = 0xc0000082;
const MSR_FMASK: usize = 0xc0000084;

pub fn init_syscalls() {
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
    naked_asm!(
        "push rcx",
        "push r11",
        "push rbp",
        "push rbx",
        "push r12",
        "push r13",
        "push r14",
        "push r15",

        "mov rcx, r10",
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

#[unsafe(no_mangle)]
extern "C" fn syscall_inner(
    arg1: u64,
    arg2: u64,
    arg3: u64,
    _arg4: u64,
    _arg5: u64,
    _arg6: u64,
    syscall: u64,
) {
    // Print the values AND our dummy accumulator so the compiler doesn't optimize it away
    println!("{:x} {arg1} {arg2} {arg3}", syscall);
}

pub fn jmp_to_usermode(code: u64, stack_end: u64) {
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

pub fn user_fn() {
    unsafe {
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
}

pub fn exec_fn_in_userspace(
    fn_virt_addr: u64,
    boot_info_frame_allocator: &mut BootInfoFrameAllocator,
) {
    let fn_phys_addr = translate_virt_addr_to_phys(VirtAddr(fn_virt_addr)).unwrap();
    let page_phys_start = (fn_phys_addr.0 >> 12) << 12;
    let fn_page_offset = fn_phys_addr.0 - page_phys_start;
    let userspace_fn_virt_base: u64 = 0x400000;
    let userspace_fn_virt = userspace_fn_virt_base + fn_page_offset;

    let page = Page::<PageSize4KB>::new(VirtAddr(userspace_fn_virt_base));
    page.map_page(
        PhysFrame::new(page_phys_start),
        boot_info_frame_allocator,
        PageTableEntryFlags::PRESENT
            | PageTableEntryFlags::WRITABLE
            | PageTableEntryFlags::USER_ACCESSIBLE,
    );

    let mut stack_space: Vec<u8> = Vec::with_capacity(0x1000);
    let stack_virt = stack_space.as_mut_ptr() as u64;
    let stack_phys = translate_virt_addr_to_phys(VirtAddr(stack_virt)).unwrap();

    let stack_phys_aligned = (stack_phys.0 >> 12) << 12;

    let stack_page = Page::<PageSize4KB>::new(VirtAddr(0x800000));
    stack_page.map_page(
        PhysFrame::new(stack_phys_aligned),
        boot_info_frame_allocator,
        PageTableEntryFlags::PRESENT
            | PageTableEntryFlags::WRITABLE
            | PageTableEntryFlags::USER_ACCESSIBLE,
    );

    jmp_to_usermode(userspace_fn_virt, 0x800000 + 0x1000);
}

pub fn userspace_prog_1() {
    unsafe {
        asm!(
            "mov rbx, 0xf0000000",
            "2:",
            "push 0x595ca11a ",
            "mov rbp, 0x0 ",
            "mov rax, 0x1",
            "mov rcx, 0x3",
            "mov rdx, 0x4",
            "mov rdi, 0x6",
            "mov r8, 0x7",
            "mov r9, 0x8",
            "mov r10, 0x9",
            "mov r11, 0x10",
            "mov r12, 0x11",
            "mov r13, 0x12",
            "mov r14, 0x13",
            "mov r15, 0x14",
            "xor rax, rax",
            "3:",
            "inc rax",
            "cmp rax, 0x4000000",
            "jnz 3b ",
            "pop rax ",
            "inc rbx ",
            "mov rdi, rsp ",
            "mov rsi, rbx ",
            "syscall ",
            "jmp 2b ",
        );
    }
}

pub fn userspace_prog_2() {
    unsafe {
        asm!(
            "\
        mov rbx, 0
        2:
        push 0x595ca11b 
        mov rbp, 0x100 
        mov rax, 0x101
        mov rcx, 0x103
        mov rdx, 0x104
        mov rdi, 0x106
        mov r8, 0x107
        mov r9, 0x108
        mov r10, 0x109
        mov r11, 0x110
        mov r12, 0x111
        mov r13, 0x112
        mov r14, 0x113
        mov r15, 0x114
        xor rax, rax
        3:
        inc rax
        cmp rax, 0x4000000
        jnz 3b 
        inc rbx 
        mov rdi, rsp 
        mov rsi, rbx 
        syscall 
        jmp 2b 
    "
        );
    }
    halt();
}

#[derive(Debug, Clone)]
pub struct Context {
    pub rbp: u64,
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

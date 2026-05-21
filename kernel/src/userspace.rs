use core::arch::asm;

use alloc::vec::Vec;

use crate::page::{
    BootInfoFrameAllocator, PageTableEntryFlags, PhysFrame, map_page, translate_addr,
};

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

#[inline(never)]
pub extern "C" fn user_fn() -> ! {
    unsafe {
        asm!("int 3");
    }
    loop {}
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

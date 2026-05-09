use core::arch::asm;
use lazy_static::lazy_static;
use spin::Mutex;
#[repr(C, packed)]
#[derive(Default)]
struct TaskStateSegment {
    _reserved_1: u32,
    privilege_stack_table: [u64; 3],
    _reserved_2: u64,
    interrupt_stack_table: [u64; 7],
    _reserved_3: u64,
    _reserved_4: u16,
    io_map_base_address: u16,
}

const DOUBLE_FAULT_IST_INDEX: u16 = 0;
lazy_static! {
    static ref TSS: TaskStateSegment = {
        let mut tss = TaskStateSegment::default();
        tss.interrupt_stack_table[DOUBLE_FAULT_IST_INDEX as usize] = {
            const STACK_SIZE: usize = 4096 * 5;

            unsafe {
                static mut STACK: [u8; STACK_SIZE] = [0; STACK_SIZE];
                let stack_start = &raw const STACK as u64;
                stack_start + STACK_SIZE as u64
            }
        };
        tss
    };
    pub static ref GDT: Mutex<GlobalDescriptorTable> = Mutex::new(GlobalDescriptorTable::new());
}

#[repr(transparent)]
pub struct GlobalDescriptorTable([GdtEntry; 4]);

#[repr(C, packed)]
pub struct Gdtr {
    pub limit: u16,
    pub base: u64,
}

impl GlobalDescriptorTable {
    fn new() -> GlobalDescriptorTable {
        let buffer = [GdtEntry::default(); 4];
        let mut gdt = GlobalDescriptorTable(buffer);
        let kernel_code = GdtEntry {
            limit: 0xFFFF,
            base_lower: [0, 0, 0],
            access: 0x9A,
            limit_flags: 0xAF,
            base_upper: 0,
        };
        gdt.0[1] = kernel_code;

        let tss_base = (&raw const *TSS) as u64;
        let tss_limit = (core::mem::size_of::<TaskStateSegment>() - 1) as u32;

        gdt.0[2] = GdtEntry {
            limit: (tss_limit & 0xFFFF) as u16,
            base_lower: [
                (tss_base & 0xFF) as u8,
                ((tss_base >> 8) & 0xFF) as u8,
                ((tss_base >> 16) & 0xFF) as u8,
            ],
            access: 0x89,
            limit_flags: ((tss_limit >> 16) & 0x0F) as u8,
            base_upper: ((tss_base >> 24) & 0xFF) as u8,
        };

        gdt.0[3] = GdtEntry {
            limit: ((tss_base >> 32) & 0xFFFF) as u16,
            base_lower: [
                ((tss_base >> 48) & 0xFF) as u8,
                ((tss_base >> 56) & 0xFF) as u8,
                0,
            ],
            access: 0,
            limit_flags: 0,
            base_upper: 0,
        };
        gdt
    }
    pub fn init(&self) {
        let gdtr = Gdtr {
            limit: size_of::<Self>() as u16 - 1,
            base: &raw const *self as u64,
        };

        unsafe {
            asm!(
                "lgdt [{}]",
                in(reg) &gdtr,
            );
            asm!(
                "push 0x08",
                "lea {tmp}, [2f]",
                "push {tmp}",
                "retfq",
                "2:",
                tmp = out(reg) _,
            );
            core::arch::asm!(
                "ltr {0:x}",
                in(reg) 0x10
            );
        }
    }
}

#[repr(C, packed)]
#[derive(Default, Copy, Clone)]
struct GdtEntry {
    limit: u16,
    base_lower: [u8; 3],
    access: u8,
    limit_flags: u8,
    base_upper: u8,
}

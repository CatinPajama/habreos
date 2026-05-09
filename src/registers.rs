use core::arch::asm;
pub mod rflag {
    use core::arch::asm;
    pub struct Rflag(pub u64);
    impl Rflag {
        pub fn read() -> Self {
            let flags: u64;
            unsafe {
                asm!("pushfq; pop {}", out(reg) flags, options(nomem, preserves_flags));
            }
            Rflag(flags)
        }
    }

    #[repr(u64)]
    pub enum RflagDescription {
        CarryFlag = 1 << 0,
        ParityFlag = 1 << 2,
        AuxiliaryCarryFlag = 1 << 4,
        ZeroFlag = 1 << 6,
        SignFlag = 1 << 7,
        TrapFlag = 1 << 8,
        InterruptEnableFlag = 1 << 9,
        DirectionFlag = 1 << 10,
        OverflowFlag = 1 << 11,
        IOPL = (1 << 12) | (1 << 13),
        NestedTask = 1 << 14,
        ResumeFlag = 1 << 16,
        Virtual8086Mode = 1 << 17,
        AlignmentCheck = 1 << 18,
        VirtualInterruptFlag = 1 << 19,
        VirtualInterruptPending = 1 << 20,
        IDFlag = 1 << 21,
    }
}

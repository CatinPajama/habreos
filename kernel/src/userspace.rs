use core::{
    arch::{asm, naked_asm},
    ops::DerefMut,
    sync::atomic::{AtomicUsize, Ordering},
};

use alloc::{
    boxed::Box,
    collections::{LinkedList, btree_map::BTreeMap, vec_deque::VecDeque},
};
use spin::Mutex;

use crate::{
    fs::{BlockGroupDescriptor, DirectoryEntryIterator, Inode},
    gdt::update_rsp0,
    halt,
    interrupt::{self, without_interrupts},
    page::{
        BITMAP_MEMORY_MANAGER, MappedPage, PHYS_MEM_OFFSET, Page, PageSize4KB, PageTable,
        PageTableEntryFlags, PhysAddr, PhysFrame, VirtAddr, fresh_page_table_copy,
        translate_virt_addr_to_phys,
    },
    pci::{DISK_MANAGER, read_sectors},
    println,
    registers::cr3::{self, Cr3Flags},
};

const MSR_STAR: usize = 0xc0000081;
const MSR_LSTAR: usize = 0xc0000082;
const MSR_FMASK: usize = 0xc0000084;

const SECTOR_SIZE: usize = 512;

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
        "mov [{scratch}], rax",
        "mov rax, [{kstack}]",
        "xchg rsp, rax",
        "push rax",
        "push rcx",
        "push r11",
        "push rbp",
        "push rbx",
        "push rdi",
        "push rsi",
        "push rdx",
        "push r8",
        "push r9",
        "push r10",
        "push r12",
        "push r13",
        "push r14",
        "push r15",

        "mov rax, [{scratch}]",

        "mov rcx, r10",
        "push rax",
        "call {handler}",

        "pop rax",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop r10",
        "pop r9",
        "pop r8",
        "pop rdx",
        "pop rsi",
        "pop rdi",
        "pop rbx",
        "pop rbp",
        "pop r11",
        "pop rcx",

        "pop rsp",
        "sysretq",

        scratch = sym SCRATCH_RAX,
        kstack = sym CURRENT_TASK_KSTACK,
        handler = sym syscall_inner
    );
}

#[repr(C)]
pub enum SyscallNumber {
    Println = 1,
    Exit = 2,
    Read = 3,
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
    interrupt::enable();
    if syscall == SyscallNumber::Println as u64 {
        let slice = unsafe { core::slice::from_raw_parts(arg1 as *const u8, arg2 as usize) };
        println!("{}", unsafe { str::from_utf8_unchecked(slice) });
    } else if syscall == SyscallNumber::Exit as u64 {
        interrupt::without_interrupts(|| TASK_QUEUE.lock().exit_current());
        halt();
    } else if syscall == SyscallNumber::Read as u64 {
        let pid = TASK_QUEUE.lock().current();
        let buffer = read_sectors(pid, 2, 2, true).unwrap();
        println!("disk read completed ({} bytes)", buffer.len());

        let lba = {
            let (block_size, first_data_block, inodes_per_group, inode_size) =
                without_interrupts(|| {
                    let guard = DISK_MANAGER.lock();
                    let sb = guard.as_ref().unwrap().superblock.as_ref().unwrap();
                    (
                        1024u32 << sb.base_super_block.shift_cnt_for_block_size,
                        sb.base_super_block.superblock_block, // s_first_data_block
                        sb.base_super_block.inode_cnt_per_block_group,
                        sb.inode_size as u32,
                    )
                });
            let spb = block_size as usize / SECTOR_SIZE;
            let block_group_lba = (first_data_block as usize + 1) * spb;

            let buffer2 = read_sectors(pid, block_group_lba, spb as u16, true).unwrap();

            let root_inode = 2;
            let group = (root_inode - 1) / inodes_per_group;
            let index = (root_inode - 1) % inodes_per_group;

            const GROUP_DESCRIPTOR_SIZE: usize = core::mem::size_of::<BlockGroupDescriptor>();
            let start = GROUP_DESCRIPTOR_SIZE * group as usize;
            let slice = &(&*buffer2)[start..start + GROUP_DESCRIPTOR_SIZE];

            let block_group_descriptor = unsafe {
                slice
                    .as_ptr()
                    .cast::<BlockGroupDescriptor>()
                    .read_unaligned()
            };

            let inode_offset = index * inode_size as u32;
            let inode_block = block_group_descriptor.inode_table_addr + inode_offset / block_size;
            let off_in_block = inode_offset % block_size;

            let buffer3 = read_sectors(
                pid,
                inode_block as usize * spb + off_in_block as usize / SECTOR_SIZE,
                1,
                true,
            )
            .unwrap();
            let off = off_in_block as usize % SECTOR_SIZE;

            let slice = &(&*buffer3)[off..off + size_of::<Inode>()];
            let inode = unsafe { slice.as_ptr().cast::<Inode>().read_unaligned() };

            inode.ptr.direct[0] as usize * spb
        };

        let buffer2 = read_sectors(pid, lba, 2, true).unwrap();
        let mut iter = DirectoryEntryIterator {
            buf: &*buffer2,
            offset: 0,
        };
        for entry in iter {
            println!("file: {}", entry.name);
        }
    }
}

#[inline(always)]
unsafe fn syscall1(num: u64, arg1: u64, arg2: u64) {
    unsafe {
        asm!(
            "syscall",
            inout("rax") num => _,
            in("rdi") arg1,
            in("rsi") arg2,
            out("rcx") _,
            out("r11") _,
        );
    }
}

pub fn userspace_prog_3() -> ! {
    unsafe {
        asm!(
            "
            2:
                mov rax, 1
                lea rdi, [rip + 5f]
                mov rsi, 6
                syscall
                jmp 2b
            5:
                .ascii \"gaurab\"
            ",
            options(noreturn)
        );
    }
}

pub fn jmp_to_usermode(code: u64, stack_end: u64) {
    const USER_CS: u64 = 0x33;
    const USER_SS: u64 = 0x2B;
    println!("CODE IS {}", code);
    println!("interrupt is {}", interrupt::are_interrupts_enabled());
    unsafe {
        core::arch::asm!(
            "push {ss}",
            "push {rsp}",
            "push 0x200",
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

// pub fn exec_fn_in_userspace(fn_virt_addr: u64) {
//     let fn_phys_addr = translate_virt_addr_to_phys(VirtAddr(fn_virt_addr)).unwrap();
//     let page_phys_start = (fn_phys_addr.0 >> 12) << 12;
//     let fn_page_offset = fn_phys_addr.0 - page_phys_start;
//     let userspace_fn_virt_base: u64 = 0x400000;
//     let userspace_fn_virt = userspace_fn_virt_base + fn_page_offset;
//
//     let page = Page::<PageSize4KB>::new(VirtAddr(userspace_fn_virt_base));
//     {
//         let mut guard = BITMAP_MEMORY_MANAGER.lock();
//         page.map_page(
//             PhysFrame::new(PhysAddr(page_phys_start)),
//             guard.deref_mut(),
//             PageTableEntryFlags::PRESENT
//                 | PageTableEntryFlags::WRITABLE
//                 | PageTableEntryFlags::USER_ACCESSIBLE,
//         );
//     }
//     let mapped_page = MappedPage::allocate(
//         VirtAddr(stack_virt_base),
//         PageTableEntryFlags::PRESENT
//             | PageTableEntryFlags::WRITABLE
//             | PageTableEntryFlags::USER_ACCESSIBLE,
//     );
//     let stack_space = guard.allocate().unwrap();
//     let stack_page = Page::<PageSize4KB>::new(VirtAddr(0x800000));
//     stack_page.map_page(
//         stack_space,
//         guard.deref_mut(),
//         PageTableEntryFlags::PRESENT
//             | PageTableEntryFlags::WRITABLE
//             | PageTableEntryFlags::USER_ACCESSIBLE,
//     );
//
//     TASK_QUEUE.add_task(Task::new(
//         VirtAddr(userspace_fn_virt),
//         VirtAddr(0x800000 + 0x1000),
//         mapp,
//     ));
//     drop(guard);
//     jmp_to_usermode(userspace_fn_virt, 0x800000 + 0x1000);
// }
//
pub fn userspace_prog_1() -> ! {
    unsafe {
        asm!(
            "
            2:
                xor rbx, rbx
                mov rsi, 1

            3:
                mov rax, rbx

                syscall

                mov rdx, rbx
                add rdx, rsi
                jc 2b

                mov rbx, rsi
                mov rsi, rdx
                jmp 3b
            ",
            options(noreturn)
        );
    }
}

pub fn userspace_prog_2() -> ! {
    unsafe {
        asm!(
            "
            mov rbx, 2

            2:
                mov rcx, 2

            3:
                mov rax, rcx
                imul rax, rcx
                cmp rax, rbx
                ja 4f

                mov rax, rbx
                xor rdx, rdx
                div rcx
                test rdx, rdx
                jz 5f

                inc rcx
                jmp 3b

            4:
                mov rax, rbx
                syscall

            5:
                inc rbx
                jmp 2b
            ",
            options(noreturn)
        );
    }
}

pub struct Task {
    pub pid: Pid,
    pub state: TaskState,
    kstack: Box<[u8]>,
    kstack_top: u64,
    krsp: u64,
    pub page_table: PhysFrame,
    _mapped_page: MappedPage,
}
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Ord, Eq)]
pub struct Pid(pub usize);

impl Pid {
    pub fn inner(&self) -> usize {
        self.0
    }
}

pub struct Scheduler {
    tasks: BTreeMap<Pid, Task>,
    zombies: LinkedList<Pid>,
    ready: VecDeque<Pid>,
    idle: LinkedList<Pid>, // could've used better DS but who cares
    current: Pid,
}
pub static TASK_QUEUE: Mutex<Scheduler> = Mutex::new(Scheduler::new());
static mut CURRENT_TASK_KSTACK: u64 = 0;
static mut SCRATCH_RAX: u64 = 0;
static NEXT_PID: AtomicUsize = AtomicUsize::new(1);

fn alloc_pid() -> Pid {
    Pid(NEXT_PID.fetch_add(1, Ordering::Relaxed))
}

impl Task {
    pub fn new(
        rip: VirtAddr,
        stack_end: VirtAddr,
        page_table: PhysFrame,
        mapped_page: MappedPage,
    ) -> Self {
        let kstack = Box::new([0; 4 * 4096]);
        let _krsp = kstack.as_ptr() as u64 + 4 * 4096;
        let top = (kstack.as_ptr() as u64 + 4 * 4096_u64) & !0xF;
        let krsp = top - core::mem::size_of::<Context>() as u64;
        unsafe {
            (krsp as *mut Context).write(Context {
                rip: rip.0,
                cs: 0x33,
                rflags: 0x200,
                rsp: stack_end.0, // the user stack top you already pass in
                ss: 0x2B,
                ..Default::default()
            });
        }
        Self {
            pid: alloc_pid(),
            _mapped_page: mapped_page,
            kstack,
            krsp,
            kstack_top: top,
            page_table,
            state: TaskState::Pending {
                rip: rip.0,
                rsp: stack_end.0,
            },
        }
    }
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler {
    pub const fn new() -> Self {
        Self {
            current: Pid(0),
            tasks: BTreeMap::new(),
            ready: VecDeque::new(),
            zombies: LinkedList::new(),
            idle: LinkedList::new(),
        }
    }
    pub fn add_task(&mut self, task: Task) {
        let pid = task.pid;
        self.tasks.insert(pid, task);
        self.ready.push_back(pid);
    }

    pub fn current(&self) -> Pid {
        self.current
    }
    pub fn save_context(&mut self, rsp: u64) {
        self.tasks.entry(self.current).and_modify(|f| f.krsp = rsp);
    }

    pub fn wake(&mut self, pid: Pid) {
        let was_idle = self.is_idle(pid);
        self.idle.retain(|p| *p != pid);
        if was_idle && !self.ready.iter().any(|p| *p == pid) {
            self.ready.push_back(pid);
        }
    }

    pub fn is_idle(&self, pid: Pid) -> bool {
        self.idle.iter().any(|p| *p == pid)
    }

    pub fn run_next(&mut self) -> Option<u64> {
        let pid = self.ready.pop_front()?;
        self.ready.push_back(pid);

        let curr_task = self.tasks.get(&pid)?;

        self.current = pid;
        cr3::write(curr_task.page_table.start_address.0, Cr3Flags::empty());
        // cuz single core
        unsafe {
            CURRENT_TASK_KSTACK = curr_task.kstack_top;
        }
        update_rsp0(curr_task.kstack_top);

        Some(curr_task.krsp)
    }

    pub fn exit_current(&mut self) {
        let pid = self.current;
        self.ready.retain(|p| *p != pid);
        self.zombies.push_back(pid);
    }

    pub fn mark_idle(&mut self) {
        let pid = self.current;
        self.ready.retain(|p| *p != pid);
        self.idle.push_back(pid);
    }

    pub fn mark_idle_if_possible(&mut self) -> bool {
        if self.ready.iter().any(|p| *p != self.current) {
            self.mark_idle();
            true
        } else {
            false
        }
    }

    pub fn clear_zombies(&mut self) {
        self.zombies.retain(|pid| {
            if *pid != self.current {
                println!("removing pid {}", pid.0);
                self.tasks.remove(pid);
                false
            } else {
                true
            }
        });
    }
}

pub enum TaskState {
    Running(Context),
    Pending { rip: u64, rsp: u64 },
}

#[derive(Debug, Clone, Default)]
#[repr(C)]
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

pub fn spawn_userspace_task(fn_virt_addr: u64, code_virt_base: u64, stack_virt_base: u64) {
    let page_table = fresh_page_table_copy();
    let l4_virt_addr = page_table.start_address.0 + unsafe { PHYS_MEM_OFFSET.get_unchecked() };
    let t4 = unsafe { &mut *(l4_virt_addr as *mut PageTable) };
    // let t4 = active_level_4_table();
    let fn_phys_addr = translate_virt_addr_to_phys(VirtAddr(fn_virt_addr), t4).unwrap();
    let page_phys_start = (fn_phys_addr.0 >> 12) << 12;
    let fn_page_offset = fn_phys_addr.0 - page_phys_start;
    let userspace_fn_virt = code_virt_base + fn_page_offset;

    {
        let mut guard = BITMAP_MEMORY_MANAGER.lock();

        for i in 0..4 {
            let page = Page::<PageSize4KB>::new(VirtAddr(code_virt_base + i * 0x1000));
            page.map_page(
                t4,
                PhysFrame::new(PhysAddr(page_phys_start + i * 0x1000)),
                guard.deref_mut(),
                PageTableEntryFlags::PRESENT
                    | PageTableEntryFlags::WRITABLE
                    | PageTableEntryFlags::USER_ACCESSIBLE,
            )
            .unwrap();
        }
    }

    let mapped_page = MappedPage::allocate(
        t4,
        VirtAddr(stack_virt_base),
        PageTableEntryFlags::PRESENT
            | PageTableEntryFlags::WRITABLE
            | PageTableEntryFlags::USER_ACCESSIBLE,
    );

    // mapped_page.leak();
    // let stack_space = guard.allocate().unwrap();
    // let stack_page = Page::<PageSize4KB>::new(VirtAddr(stack_virt_base));
    // stack_page.map_page(
    //     stack_space,
    //     guard.deref_mut(),
    //     PageTableEntryFlags::PRESENT
    //         | PageTableEntryFlags::WRITABLE
    //         | PageTableEntryFlags::USER_ACCESSIBLE,
    // );

    let stack_top = stack_virt_base + 0x1000;

    TASK_QUEUE.lock().add_task(Task::new(
        VirtAddr(userspace_fn_virt),
        VirtAddr(stack_top),
        page_table,
        mapped_page,
    ));
}

/// Counts down 9..0, prints LIFTOFF!, then exits via the exit syscall.
pub fn userspace_countdown() -> ! {
    unsafe {
        asm!(
            "
            2:
                mov rbx, 9
            3:
                sub rsp, 16
                mov rax, 0x2073756e696d2d54      # 'T-minus '
                mov [rsp], rax
                lea rdx, [rbx + 48]              # digit -> ASCII
                mov [rsp + 8], dl
                mov rax, 1
                mov rdi, rsp
                mov rsi, 9
                syscall
                add rsp, 16

                mov rcx, 30000000
            4:  dec rcx
                jnz 4b

                dec rbx
                jns 3b

                mov rax, 1
                lea rdi, [rip + 5f]
                mov rsi, 8
                syscall

                mov rax, 2
                xor rdi, rdi
                syscall

            6:  jmp 6b
            5:  .ascii \"LIFTOFF!\"
            ",
            options(noreturn)
        );
    }
}

/// Fibonacci numbers printed in real decimal (restarts on u64 overflow).
pub fn userspace_fib() -> ! {
    unsafe {
        asm!(
            "
            2:
                xor rbx, rbx            # a = 0
                mov r12, 1              # b = 1
            3:
                sub rsp, 64
                lea rdi, [rsp + 64]     # write digits backwards from the end
                mov rax, rbx
                mov rcx, 10
            4:  xor rdx, rdx
                div rcx
                add dl, 48
                dec rdi
                mov [rdi], dl
                test rax, rax
                jnz 4b

                lea rsi, [rsp + 64]
                sub rsi, rdi            # len = end - start
                mov rax, 1
                syscall
                add rsp, 64

                mov rcx, 20000000
            5:  dec rcx
                jnz 5b

                mov rax, rbx
                add rax, r12
                jc 2b                   # overflow -> start over
                mov rbx, r12
                mov r12, rax
                jmp 3b
            ",
            options(noreturn)
        );
    }
}

/// A ball bouncing back and forth, one frame per line.
pub fn userspace_bounce() -> ! {
    unsafe {
        asm!(
            "
                xor r12, r12            # position
                mov r13, 1              # direction
            3:
                sub rsp, 32
                xor rcx, rcx
            4:  mov byte ptr [rsp + rcx], 0x2e   # '.'
                inc rcx
                cmp rcx, 32
                jl 4b
                mov byte ptr [rsp + r12], 0x4f   # 'O'

                mov rax, 1
                mov rdi, rsp
                mov rsi, 32
                syscall
                add rsp, 32

                add r12, r13
                cmp r12, 31
                je 5f
                test r12, r12
                jnz 6f
            5:  neg r13
            6:  mov rcx, 20000000
            7:  dec rcx
                jnz 7b
                jmp 3b
            ",
            options(noreturn)
        );
    }
}

pub fn userspace_read() -> ! {
    unsafe {
        asm!(
            "
                mov rax, 3          # syscall 3 = read
                syscall

                mov rax, 2          # syscall 2 = exit
                xor rdi, rdi        # exit code 0
                syscall

            2:  jmp 2b
            ",
            options(noreturn)
        );
    }
}
pub fn userspace_reading_test() -> ! {
    unsafe {
        asm!(
            "
            2:
                # 1. Println syscall (rax = 1)
                mov rax, 1
                lea rdi, [rip + 5f]
                mov rsi, 15        # Length of 'im reading file'
                syscall

                # 2. Read syscall (rax = 3) -> marks task idle & yields
                mov rax, 3
                syscall

                # If ever rescheduled, loop back
                jmp 2b

            5:  .ascii \"im reading file\"
            ",
            options(noreturn)
        );
    }
}

pub fn start_userspace() {
    spawn_userspace_task(userspace_bounce as *const () as u64, 0x400000, 0x800000);
    spawn_userspace_task(userspace_countdown as *const () as u64, 0x400000, 0x800000);
    spawn_userspace_task(userspace_fib as *const () as u64, 0x400000, 0x800000);
    spawn_userspace_task(
        userspace_reading_test as *const () as u64,
        0x400000,
        0x800000,
    );
}

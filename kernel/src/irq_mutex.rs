use core::{
    marker::PhantomData,
    ops::{Deref, DerefMut},
};

use spin::{Mutex, MutexGuard};

use crate::interrupt::{are_interrupts_enabled, disable, enable};

/// A spinlock that keeps interrupts off while it is held.
///
/// Use it for anything an interrupt handler may lock. With a plain `Mutex`, a
/// handler that interrupts the lock holder spins forever, because the holder
/// can't run again until the handler returns.
///
/// Drop nested guards in reverse order: dropping the outer one first turns
/// interrupts back on while the inner lock is still held.
pub struct IrqMutex<T> {
    inner: Mutex<T>,
}

impl<T> IrqMutex<T> {
    pub const fn new(value: T) -> Self {
        Self {
            inner: Mutex::new(value),
        }
    }

    pub fn lock(&self) -> IrqMutexGuard<'_, T> {
        // interrupts must be off before the lock is taken
        let irq = IrqGuard::new();
        IrqMutexGuard {
            guard: self.inner.lock(),
            _irq: irq,
        }
    }
}

// Fields drop in declaration order: the lock has to be released before
// interrupts come back on.
pub struct IrqMutexGuard<'a, T> {
    guard: MutexGuard<'a, T>,
    _irq: IrqGuard,
}

impl<T> Deref for IrqMutexGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<T> DerefMut for IrqMutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

/// Turns interrupts off, and back on when dropped if they were on before.
struct IrqGuard {
    was_enabled: bool,
    // the interrupt flag belongs to this CPU, so the guard must not be Send
    _not_send: PhantomData<*const ()>,
}

impl IrqGuard {
    fn new() -> Self {
        let was_enabled = are_interrupts_enabled();
        disable();
        Self {
            was_enabled,
            _not_send: PhantomData,
        }
    }
}

impl Drop for IrqGuard {
    fn drop(&mut self) {
        if self.was_enabled {
            enable();
        }
    }
}

#[test_case]
fn irq_mutex_restores_interrupts() {
    let outer = IrqMutex::new(1);
    let inner = IrqMutex::new(2);

    enable();
    {
        let _outer = outer.lock();
        assert!(!are_interrupts_enabled());
        drop(inner.lock());
        assert!(!are_interrupts_enabled());
    }
    let restored = are_interrupts_enabled();
    disable();
    assert!(restored);

    drop(outer.lock());
    assert!(!are_interrupts_enabled());
}

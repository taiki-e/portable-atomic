// SPDX-License-Identifier: Apache-2.0 OR MIT

/*
PSRAM-aware atomics for ESP32 / ESP32-S3.

These chips implement the Xtensa `S32C1I` instruction, which works for internal
SRAM, but does NOT behave atomically on addresses backed by the external data
bus (PSRAM). Because Rust requires every allocation to support all atomic
operations the target claims to have, the compiler cannot expose atomic CAS on
these chips. This module implements CAS in assembly for internal memory and
uses a critical section or disables interrupts on a single core for PSRAM.
Native loads and stores use core atomics so that the compiler can apply its
ESP32 PSRAM erratum workaround and optimizations.

Address ranges:
- ESP32:    0x3F80_0000..0x3FC0_0000
- ESP32-S3: 0x3C00_0000..0x3E00_0000

The other RMW operations on internal memory use CAS loops.

Note that l32ai (acquire load), s32ri (release store), and l32ex/s32ex/getex
(LL/SC) are not yet supported in LLVM, so `memw` is used as a fence, matching
LLVM's codegen for the atomic orderings.

Refs:
- Xtensa Instruction Set Architecture (ISA) Summary for all Xtensa LX Processors
  https://www.cadence.com/content/dam/cadence-www/global/en_US/documents/tools/silicon-solutions/compute-ip/isa-summary.pdf
- https://github.com/espressif/llvm-project/blob/xtensa_release_19.1.2/llvm/test/CodeGen/Xtensa/atomic-load-store.ll
- https://github.com/espressif/llvm-project/blob/xtensa_release_19.1.2/llvm/test/CodeGen/Xtensa/atomic-rmw.ll
- atomic-maybe-uninit
  https://github.com/taiki-e/atomic-maybe-uninit/blob/46661c29448849dd86a631ba4d20f1276d849bdc/src/arch/xtensa.rs

This module is selected in place of `src/imp/core_atomic.rs` by a `#[path]`
attribute in `src/imp/mod.rs`, so it exposes exactly the same public API.

See tests/asm-test/asm/portable-atomic for generated assembly.
*/

use core::{cell::UnsafeCell, marker::PhantomData, sync::atomic::Ordering};

// Older ESP-IDF targets expose emulated 64-bit atomics through core. Keep
// using the standard wrappers, which also report that these are not lock-free.
#[cfg_attr(portable_atomic_no_cfg_target_has_atomic, cfg(not(portable_atomic_no_atomic_64)))]
#[cfg_attr(not(portable_atomic_no_cfg_target_has_atomic), cfg(target_has_atomic = "64"))]
items!({
    #[allow(dead_code)] // We only use the 64-bit types.
    #[path = "core_atomic.rs"]
    mod atomic64;
    pub(crate) use self::atomic64::{AtomicI64, AtomicU64};
});

// The external (PSRAM / data bus) address ranges that do not support
// atomic RMW instructions on these CPUs.

// https://documentation.espressif.com/esp32_technical_reference_manual_en.pdf, Table 3.3-4. External Memory Address Mapping
#[cfg(portable_atomic_target_cpu = "esp32")]
const PSRAM: core::ops::Range<usize> = 0x3F80_0000..0x3FC0_0000;

// https://documentation.espressif.com/esp32-s3_technical_reference_manual_en.pdf, Table 4.3-2. External Memory Address Mapping
#[cfg(portable_atomic_target_cpu = "esp32s3")]
const PSRAM: core::ops::Range<usize> = 0x3C00_0000..0x3E00_0000;

#[inline(always)]
fn in_psram<T>(ptr: *const T) -> bool {
    let addr = ptr as usize;
    addr >= PSRAM.start && addr < PSRAM.end
}

#[cfg(not(any(feature = "critical-section", portable_atomic_unsafe_assume_single_core)))]
#[cold]
#[inline(never)]
#[track_caller]
fn psram_rmw_without_cs() -> ! {
    panic!(
        "portable-atomic: atomic read-modify-write on PSRAM requires `critical-section` feature \
         or `unsafe-assume-single-core` feature (or `portable_atomic_unsafe_assume_single_core` cfg)"
    );
}

// -----------------------------------------------------------------------------
// Native (internal memory) operations

#[cfg(target_feature = "density")]
macro_rules! n {
    ($op:tt) => {
        concat!($op, ".n")
    };
}
#[cfg(not(target_feature = "density"))]
macro_rules! n {
    ($op:tt) => {
        $op
    };
}

// `memw` is the only fence LLVM uses for atomic orderings on this target, as
// l32ai/s32ri are not yet supported. Keeping the fences out of the CAS loops
// and around them, as LLVM does, keeps the loop bodies small.
#[inline(always)]
fn memw() {
    // SAFETY: memw is always safe. The asm block is not `nomem`, so it also
    // prevents the compiler from moving memory accesses across it.
    unsafe {
        __asm!("memw", options(nostack, preserves_flags));
    }
}
#[inline(always)]
fn fence_release(order: Ordering) {
    match order {
        Ordering::Release | Ordering::AcqRel | Ordering::SeqCst => memw(),
        _ => {}
    }
}
#[inline(always)]
fn fence_acquire(order: Ordering) {
    match order {
        Ordering::Acquire | Ordering::AcqRel | Ordering::SeqCst => memw(),
        _ => {}
    }
}

// Register-width values that can be accessed by a single instruction and
// compared by s32c1i.
trait Word: Copy + PartialEq {
    /// # Safety
    ///
    /// `src` must be valid for read, aligned, and in internal memory.
    unsafe fn load_relaxed(src: *mut Self) -> Self;
    /// Stores `new` if the current value is `old`, and returns the previous value.
    ///
    /// This is a relaxed operation; the caller emits the fences for the ordering
    /// it needs.
    ///
    /// # Safety
    ///
    /// `dst` must be valid, aligned, and in internal memory.
    unsafe fn cas_relaxed(dst: *mut Self, old: Self, new: Self) -> Self;
}

/// Stores `new` if the current value is `old`, and returns the previous value.
///
/// # Safety
///
/// `dst` must be valid, aligned, and in internal memory.
#[inline(always)]
unsafe fn cas<W: Word>(dst: *mut W, old: W, new: W, order: Ordering) -> W {
    fence_release(order);
    // SAFETY: the caller must uphold the safety contract.
    let out = unsafe { W::cas_relaxed(dst, old, new) };
    fence_acquire(order);
    out
}

macro_rules! impl_word {
    ($value_type:ty) => {
        impl_word!(@impl impl Word for $value_type);
    };
    ([$($generics:tt)*] $value_type:ty) => {
        impl_word!(@impl impl<$($generics)*> Word for $value_type);
    };
    (@impl $($header:tt)*) => {
        $($header)* {
            #[inline]
            unsafe fn load_relaxed(src: *mut Self) -> Self {
                let out;
                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    __asm!(
                        concat!(n!("l32i"), " {out}, {src}, 0"), // atomic { out = zero_extend(*src) }
                        src = in(reg) ptr_reg!(src),             // fence
                        out = lateout(reg) out,
                        options(nostack, preserves_flags),
                    );
                }
                out
            }
            #[inline]
            unsafe fn cas_relaxed(dst: *mut Self, old: Self, new: Self) -> Self {
                let out;
                // SAFETY: the caller must uphold the safety contract.
                unsafe {
                    __asm!(
                        "wsr {old}, scompare1", // scompare1 = old
                        // atomic { _x = *dst; if _x == scompare1 { *dst = out }; out = _x }
                        "s32c1i {out}, {dst}, 0",
                        dst = in(reg) ptr_reg!(dst),
                        old = in(reg) old,
                        out = inout(reg) new => out,
                        out("scompare1") _,
                        options(nostack, preserves_flags),
                    );
                }
                out
            }
        }
    };
}
impl_word!(u32);
impl_word!([T] *mut T);

/// Applies `f` to the value at `dst` using a CAS loop, and returns the previous value.
///
/// # Safety
///
/// `dst` must be valid, aligned, and in internal memory.
#[inline]
unsafe fn update_word<W: Word, F: FnMut(W) -> W>(dst: *mut W, order: Ordering, mut f: F) -> W {
    fence_release(order);
    // SAFETY: the caller must uphold the safety contract.
    let prev = unsafe {
        let mut prev = W::load_relaxed(dst);
        loop {
            let out = W::cas_relaxed(dst, prev, f(prev));
            if out == prev {
                break prev;
            }
            prev = out;
        }
    };
    fence_acquire(order);
    prev
}

// The operations the public types are built from, for both register-width and
// sub-word integers.
trait AtomicOps: Copy + PartialEq {
    /// # Safety
    ///
    /// `dst` must be valid, aligned, and in internal memory.
    unsafe fn atomic_update<F: FnMut(Self) -> Self>(dst: *mut Self, order: Ordering, f: F) -> Self;
    // These operations get their own methods rather than going through
    // `atomic_update`, because for sub-word integers they can be performed on
    // the containing word with a pre-shifted operand. That keeps the shifts
    // that extract and re-insert the sub-word out of the CAS loop.
    //
    // # Safety
    //
    // `dst` must be valid, aligned, and in internal memory.
    unsafe fn atomic_swap(dst: *mut Self, val: Self, order: Ordering) -> Self;
    /// # Safety
    ///
    /// `dst` must be valid, aligned, and in internal memory.
    unsafe fn atomic_add(dst: *mut Self, val: Self, order: Ordering) -> Self;
    /// # Safety
    ///
    /// `dst` must be valid, aligned, and in internal memory.
    unsafe fn atomic_sub(dst: *mut Self, val: Self, order: Ordering) -> Self;
    /// # Safety
    ///
    /// `dst` must be valid, aligned, and in internal memory.
    unsafe fn atomic_and(dst: *mut Self, val: Self, order: Ordering) -> Self;
    /// # Safety
    ///
    /// `dst` must be valid, aligned, and in internal memory.
    unsafe fn atomic_or(dst: *mut Self, val: Self, order: Ordering) -> Self;
    /// # Safety
    ///
    /// `dst` must be valid, aligned, and in internal memory.
    unsafe fn atomic_xor(dst: *mut Self, val: Self, order: Ordering) -> Self;
    /// # Safety
    ///
    /// `dst` must be valid, aligned, and in internal memory.
    unsafe fn atomic_nand(dst: *mut Self, val: Self, order: Ordering) -> Self;
    /// # Safety
    ///
    /// `dst` must be valid, aligned, and in internal memory.
    unsafe fn atomic_compare_exchange(
        dst: *mut Self,
        old: Self,
        new: Self,
        order: Ordering,
    ) -> Result<Self, Self>;
    /// # Safety
    ///
    /// `dst` must be valid, aligned, and in internal memory.
    unsafe fn atomic_compare_exchange_weak(
        dst: *mut Self,
        old: Self,
        new: Self,
        order: Ordering,
    ) -> Result<Self, Self>;
}

macro_rules! atomic_ops_word {
    ($int_type:ident) => {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_possible_wrap,
            clippy::cast_sign_loss
        )]
        impl AtomicOps for $int_type {
            #[inline]
            unsafe fn atomic_update<F: FnMut(Self) -> Self>(
                dst: *mut Self,
                order: Ordering,
                mut f: F,
            ) -> Self {
                // SAFETY: the caller must uphold the safety contract.
                unsafe { update_word(dst.cast::<u32>(), order, |x| f(x as Self) as u32) as Self }
            }
            #[inline]
            unsafe fn atomic_swap(dst: *mut Self, val: Self, order: Ordering) -> Self {
                // SAFETY: the caller must uphold the safety contract.
                unsafe { Self::atomic_update(dst, order, |_| val) }
            }
            #[inline]
            unsafe fn atomic_add(dst: *mut Self, val: Self, order: Ordering) -> Self {
                // SAFETY: the caller must uphold the safety contract.
                unsafe { Self::atomic_update(dst, order, |x| x.wrapping_add(val)) }
            }
            #[inline]
            unsafe fn atomic_sub(dst: *mut Self, val: Self, order: Ordering) -> Self {
                // SAFETY: the caller must uphold the safety contract.
                unsafe { Self::atomic_update(dst, order, |x| x.wrapping_sub(val)) }
            }
            #[inline]
            unsafe fn atomic_and(dst: *mut Self, val: Self, order: Ordering) -> Self {
                // SAFETY: the caller must uphold the safety contract.
                unsafe { Self::atomic_update(dst, order, |x| x & val) }
            }
            #[inline]
            unsafe fn atomic_or(dst: *mut Self, val: Self, order: Ordering) -> Self {
                // SAFETY: the caller must uphold the safety contract.
                unsafe { Self::atomic_update(dst, order, |x| x | val) }
            }
            #[inline]
            unsafe fn atomic_xor(dst: *mut Self, val: Self, order: Ordering) -> Self {
                // SAFETY: the caller must uphold the safety contract.
                unsafe { Self::atomic_update(dst, order, |x| x ^ val) }
            }
            #[inline]
            unsafe fn atomic_nand(dst: *mut Self, val: Self, order: Ordering) -> Self {
                // SAFETY: the caller must uphold the safety contract.
                unsafe { Self::atomic_update(dst, order, |x| !(x & val)) }
            }
            #[inline]
            unsafe fn atomic_compare_exchange(
                dst: *mut Self,
                old: Self,
                new: Self,
                order: Ordering,
            ) -> Result<Self, Self> {
                // SAFETY: the caller must uphold the safety contract.
                let out = unsafe { cas(dst.cast::<u32>(), old as u32, new as u32, order) };
                let out = out as Self;
                if out == old { Ok(out) } else { Err(out) }
            }
            #[inline]
            unsafe fn atomic_compare_exchange_weak(
                dst: *mut Self,
                old: Self,
                new: Self,
                order: Ordering,
            ) -> Result<Self, Self> {
                // A word-sized CAS is a single instruction, so it cannot fail
                // spuriously and the strong version is already optimal.
                // SAFETY: the caller must uphold the safety contract.
                unsafe { Self::atomic_compare_exchange(dst, old, new, order) }
            }
        }
    };
}
atomic_ops_word!(i32);
atomic_ops_word!(u32);
atomic_ops_word!(isize);
atomic_ops_word!(usize);

// Sub-word atomics are implemented as word-sized CAS loops on the containing
// aligned word. See create_sub_word_mask_values for the shift/mask values.
macro_rules! atomic_ops_sub_word {
    ($int_type:ident, $unsigned_type:ident) => {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_possible_wrap,
            clippy::cast_sign_loss
        )]
        impl AtomicOps for $int_type {
            #[inline]
            unsafe fn atomic_update<F: FnMut(Self) -> Self>(
                dst: *mut Self,
                order: Ordering,
                mut f: F,
            ) -> Self {
                let (aligned, shift, mask) = crate::utils::create_sub_word_mask_values(dst);
                fence_release(order);
                // SAFETY: the caller must uphold the safety contract, and the
                // aligned pointer is in the same word as `dst`.
                let prev = unsafe {
                    let mut prev_word = u32::load_relaxed(aligned);
                    loop {
                        let prev = (prev_word >> shift) as Self;
                        let next = (f(prev) as $unsigned_type as u32) << shift;
                        let next_word = prev_word & !mask | next & mask;
                        let out = u32::cas_relaxed(aligned, prev_word, next_word);
                        if out == prev_word {
                            break prev;
                        }
                        prev_word = out;
                    }
                };
                fence_acquire(order);
                prev
            }
            #[inline]
            unsafe fn atomic_swap(dst: *mut Self, val: Self, order: Ordering) -> Self {
                let (aligned, shift, mask) = crate::utils::create_sub_word_mask_values(dst);
                let val = (val as $unsigned_type as u32) << shift;
                // SAFETY: the caller must uphold the safety contract, and the
                // aligned pointer is in the same word as `dst`.
                let prev_word = unsafe { update_word(aligned, order, |word| word & !mask | val) };
                (prev_word >> shift) as Self
            }
            #[inline]
            unsafe fn atomic_add(dst: *mut Self, val: Self, order: Ordering) -> Self {
                let (aligned, shift, mask) = crate::utils::create_sub_word_mask_values(dst);
                let val = (val as $unsigned_type as u32) << shift;
                // A carry out of the sub-word lands in the bits that are taken
                // from the previous word, so it is discarded as it should be.
                // SAFETY: the caller must uphold the safety contract, and the
                // aligned pointer is in the same word as `dst`.
                let prev_word = unsafe {
                    update_word(aligned, order, |word| word & !mask | word.wrapping_add(val) & mask)
                };
                (prev_word >> shift) as Self
            }
            #[inline]
            unsafe fn atomic_sub(dst: *mut Self, val: Self, order: Ordering) -> Self {
                let (aligned, shift, mask) = crate::utils::create_sub_word_mask_values(dst);
                let val = (val as $unsigned_type as u32) << shift;
                // As in `atomic_add`, the borrow out of the sub-word is discarded.
                // SAFETY: the caller must uphold the safety contract, and the
                // aligned pointer is in the same word as `dst`.
                let prev_word = unsafe {
                    update_word(aligned, order, |word| word & !mask | word.wrapping_sub(val) & mask)
                };
                (prev_word >> shift) as Self
            }
            #[inline]
            unsafe fn atomic_and(dst: *mut Self, val: Self, order: Ordering) -> Self {
                let (aligned, shift, mask) = crate::utils::create_sub_word_mask_values(dst);
                // Setting the bits outside the sub-word keeps them unchanged.
                let val = (val as $unsigned_type as u32) << shift | !mask;
                // SAFETY: the caller must uphold the safety contract, and the
                // aligned pointer is in the same word as `dst`.
                let prev_word = unsafe { update_word(aligned, order, |word| word & val) };
                (prev_word >> shift) as Self
            }
            #[inline]
            unsafe fn atomic_or(dst: *mut Self, val: Self, order: Ordering) -> Self {
                let (aligned, shift, _) = crate::utils::create_sub_word_mask_values(dst);
                // The operand has no bits set outside the sub-word, so the
                // other bits are left unchanged.
                let val = (val as $unsigned_type as u32) << shift;
                // SAFETY: the caller must uphold the safety contract, and the
                // aligned pointer is in the same word as `dst`.
                let prev_word = unsafe { update_word(aligned, order, |word| word | val) };
                (prev_word >> shift) as Self
            }
            #[inline]
            unsafe fn atomic_xor(dst: *mut Self, val: Self, order: Ordering) -> Self {
                let (aligned, shift, _) = crate::utils::create_sub_word_mask_values(dst);
                // As in `atomic_or`, the bits outside the sub-word are unchanged.
                let val = (val as $unsigned_type as u32) << shift;
                // SAFETY: the caller must uphold the safety contract, and the
                // aligned pointer is in the same word as `dst`.
                let prev_word = unsafe { update_word(aligned, order, |word| word ^ val) };
                (prev_word >> shift) as Self
            }
            #[inline]
            unsafe fn atomic_nand(dst: *mut Self, val: Self, order: Ordering) -> Self {
                let (aligned, shift, mask) = crate::utils::create_sub_word_mask_values(dst);
                // As in `atomic_and`, except that the complement is taken of
                // the sub-word only.
                let val = (val as $unsigned_type as u32) << shift | !mask;
                // SAFETY: the caller must uphold the safety contract, and the
                // aligned pointer is in the same word as `dst`.
                let prev_word = unsafe {
                    update_word(aligned, order, |word| word & !mask | !(word & val) & mask)
                };
                (prev_word >> shift) as Self
            }
            #[inline]
            unsafe fn atomic_compare_exchange(
                dst: *mut Self,
                old: Self,
                new: Self,
                order: Ordering,
            ) -> Result<Self, Self> {
                let (aligned, shift, mask) = crate::utils::create_sub_word_mask_values(dst);
                // Comparing in the word domain keeps the shift out of the loop.
                let old = (old as $unsigned_type as u32) << shift;
                let new = (new as $unsigned_type as u32) << shift;
                fence_release(order);
                // SAFETY: the caller must uphold the safety contract, and the
                // aligned pointer is in the same word as `dst`.
                let res = unsafe {
                    let mut prev_word = u32::load_relaxed(aligned);
                    loop {
                        if prev_word & mask != old {
                            break Err(prev_word);
                        }
                        // old == prev_word & mask
                        let out = u32::cas_relaxed(aligned, prev_word, prev_word ^ old | new);
                        if out == prev_word {
                            break Ok(prev_word);
                        }
                        prev_word = out;
                    }
                };
                fence_acquire(order);
                match res {
                    Ok(prev_word) => Ok((prev_word >> shift) as Self),
                    Err(prev_word) => Err((prev_word >> shift) as Self),
                }
            }
            #[inline]
            unsafe fn atomic_compare_exchange_weak(
                dst: *mut Self,
                old: Self,
                new: Self,
                order: Ordering,
            ) -> Result<Self, Self> {
                let (aligned, shift, mask) = crate::utils::create_sub_word_mask_values(dst);
                let old = (old as $unsigned_type as u32) << shift;
                let new = (new as $unsigned_type as u32) << shift;
                fence_release(order);
                // SAFETY: the caller must uphold the safety contract, and the
                // aligned pointer is in the same word as `dst`.
                let (expected, out) = unsafe {
                    let prev_word = u32::load_relaxed(aligned);
                    // Expect the bits outside the sub-word to be unchanged. If
                    // they are not, the CAS fails without the sub-word having
                    // changed, which a weak compare_exchange is allowed to do.
                    let expected = prev_word & !mask | old;
                    let desired = prev_word & !mask | new;
                    (expected, u32::cas_relaxed(aligned, expected, desired))
                };
                fence_acquire(order);
                let prev = (out >> shift) as Self;
                if out == expected { Ok(prev) } else { Err(prev) }
            }
        }
    };
}
atomic_ops_sub_word!(i8, u8);
atomic_ops_sub_word!(u8, u8);
atomic_ops_sub_word!(i16, u16);
atomic_ops_sub_word!(u16, u16);

// -----------------------------------------------------------------------------
// PSRAM dispatch

// Run an operation either natively (addr in internal memory) or under a
// critical section (addr in PSRAM). The PSRAM path panics if neither
// critical sections nor the single-core interrupt fallback are enabled.
//
// `$ptr` is the backing raw pointer, used by both the native and the CS arm.
macro_rules! rmw {
    ($self:ident, |$ptr:ident| $native:expr, $cs:expr) => {{
        let $ptr: *mut _ = $self.as_ptr();
        if in_psram($ptr) {
            #[cfg(any(feature = "critical-section", portable_atomic_unsafe_assume_single_core))]
            {
                let _guard = super::interrupt::disable();
                // SAFETY: inside a critical section, we have exclusive
                // access to `$ptr` and the pointer is valid because
                // we got it from `&self`.
                unsafe { $cs }
            }
            #[cfg(not(any(
                feature = "critical-section",
                portable_atomic_unsafe_assume_single_core
            )))]
            {
                psram_rmw_without_cs()
            }
        } else {
            // SAFETY: the pointer is valid and aligned because we got it from
            // `&self`, and it is in internal memory, where the atomic
            // instructions behave atomically.
            unsafe { $native }
        }
    }};
}

// When PSRAM RMWs use non-atomic accesses, loads and stores must enter the same
// critical section to exclude concurrent access and preserve synchronization
// even for relaxed operations paired with fences.
//
// Without either critical section, PSRAM has only loads and stores.
macro_rules! load {
    ($self:ident, $order:ident) => {{
        #[cfg(any(feature = "critical-section", portable_atomic_unsafe_assume_single_core))]
        {
            let p = $self.as_ptr();
            if in_psram(p) {
                let _guard = super::interrupt::disable();
                // SAFETY: `p` is valid and aligned (from `&self`), and the
                // critical section excludes the RMW and store paths.
                return unsafe { core::ptr::read(p) };
            }
        }
        $self.inner.load($order)
    }};
}

macro_rules! store {
    ($self:ident, $val:ident, $order:ident) => {{
        #[cfg(any(feature = "critical-section", portable_atomic_unsafe_assume_single_core))]
        {
            let p = $self.as_ptr();
            if in_psram(p) {
                let _guard = super::interrupt::disable();
                // SAFETY: `p` is valid and aligned (from `&self`), and the
                // critical section excludes the RMW and load paths.
                unsafe { core::ptr::write(p, $val) }
                return;
            }
        }
        $self.inner.store($val, $order);
    }};
}

// ---------------------------------------------------------------------------
// AtomicPtr

#[repr(transparent)]
pub(crate) struct AtomicPtr<T> {
    inner: core::sync::atomic::AtomicPtr<T>,
    // Prevent RefUnwindSafe from propagating from the core atomic type.
    _not_ref_unwind_safe: PhantomData<crate::utils::NotRefUnwindSafe>,
}
impl<T> AtomicPtr<T> {
    #[inline]
    pub(crate) const fn new(v: *mut T) -> Self {
        Self { inner: core::sync::atomic::AtomicPtr::new(v), _not_ref_unwind_safe: PhantomData }
    }
    #[inline]
    pub(crate) fn is_lock_free() -> bool {
        Self::IS_ALWAYS_LOCK_FREE
    }
    // With the `critical-section` feature, an atomic that happens to live in
    // PSRAM takes a critical section on every access, and critical-section
    // implementations might use locks internally. The address is not known at
    // compile time, so we can only give a conservative answer.
    // Without the feature, PSRAM RMWs either disable interrupts on a single
    // core or panic.
    pub(crate) const IS_ALWAYS_LOCK_FREE: bool = cfg!(not(feature = "critical-section"));

    #[inline]
    #[cfg_attr(any(debug_assertions, miri), track_caller)]
    pub(crate) fn load(&self, order: Ordering) -> *mut T {
        crate::utils::assert_load_ordering(order);
        load!(self, order)
    }
    #[inline]
    #[cfg_attr(any(debug_assertions, miri), track_caller)]
    pub(crate) fn store(&self, ptr: *mut T, order: Ordering) {
        crate::utils::assert_store_ordering(order);
        store!(self, ptr, order);
    }

    #[inline]
    #[cfg_attr(miri, track_caller)]
    pub(crate) fn swap(&self, ptr: *mut T, order: Ordering) -> *mut T {
        rmw!(self, |p| update_word(p, order, |_| ptr), {
            let prev = core::ptr::read(p);
            core::ptr::write(p, ptr);
            prev
        })
    }

    #[inline]
    #[cfg_attr(any(debug_assertions, miri), track_caller)]
    pub(crate) fn compare_exchange(
        &self,
        current: *mut T,
        new: *mut T,
        success: Ordering,
        failure: Ordering,
    ) -> Result<*mut T, *mut T> {
        crate::utils::assert_compare_exchange_ordering(success, failure);
        let order = crate::utils::upgrade_success_ordering(success, failure);
        rmw!(
            self,
            |p| {
                let prev = cas(p, current, new, order);
                if prev == current { Ok(prev) } else { Err(prev) }
            },
            {
                let prev = core::ptr::read(p);
                if prev == current {
                    core::ptr::write(p, new);
                    Ok(prev)
                } else {
                    Err(prev)
                }
            }
        )
    }
    #[inline]
    #[cfg_attr(any(debug_assertions, miri), track_caller)]
    pub(crate) fn compare_exchange_weak(
        &self,
        current: *mut T,
        new: *mut T,
        success: Ordering,
        failure: Ordering,
    ) -> Result<*mut T, *mut T> {
        self.compare_exchange(current, new, success, failure)
    }

    #[inline]
    #[cfg_attr(miri, track_caller)]
    pub(crate) fn fetch_byte_add(&self, val: usize, order: Ordering) -> *mut T {
        #[cfg(portable_atomic_no_strict_provenance)]
        use crate::utils::ptr::PtrExt as _;
        rmw!(self, |p| update_word(p, order, |x| x.with_addr(x.addr().wrapping_add(val))), {
            let prev = core::ptr::read(p);
            let next = prev.with_addr(prev.addr().wrapping_add(val));
            core::ptr::write(p, next);
            prev
        })
    }
    #[inline]
    #[cfg_attr(miri, track_caller)]
    pub(crate) fn fetch_byte_sub(&self, val: usize, order: Ordering) -> *mut T {
        #[cfg(portable_atomic_no_strict_provenance)]
        use crate::utils::ptr::PtrExt as _;
        rmw!(self, |p| update_word(p, order, |x| x.with_addr(x.addr().wrapping_sub(val))), {
            let prev = core::ptr::read(p);
            let next = prev.with_addr(prev.addr().wrapping_sub(val));
            core::ptr::write(p, next);
            prev
        })
    }
    #[inline]
    #[cfg_attr(miri, track_caller)]
    pub(crate) fn fetch_or(&self, val: usize, order: Ordering) -> *mut T {
        #[cfg(portable_atomic_no_strict_provenance)]
        use crate::utils::ptr::PtrExt as _;
        rmw!(self, |p| update_word(p, order, |x| x.with_addr(x.addr() | val)), {
            let prev = core::ptr::read(p);
            let next = prev.with_addr(prev.addr() | val);
            core::ptr::write(p, next);
            prev
        })
    }
    #[inline]
    #[cfg_attr(miri, track_caller)]
    pub(crate) fn fetch_and(&self, val: usize, order: Ordering) -> *mut T {
        #[cfg(portable_atomic_no_strict_provenance)]
        use crate::utils::ptr::PtrExt as _;
        rmw!(self, |p| update_word(p, order, |x| x.with_addr(x.addr() & val)), {
            let prev = core::ptr::read(p);
            let next = prev.with_addr(prev.addr() & val);
            core::ptr::write(p, next);
            prev
        })
    }
    #[inline]
    #[cfg_attr(miri, track_caller)]
    pub(crate) fn fetch_xor(&self, val: usize, order: Ordering) -> *mut T {
        #[cfg(portable_atomic_no_strict_provenance)]
        use crate::utils::ptr::PtrExt as _;
        rmw!(self, |p| update_word(p, order, |x| x.with_addr(x.addr() ^ val)), {
            let prev = core::ptr::read(p);
            let next = prev.with_addr(prev.addr() ^ val);
            core::ptr::write(p, next);
            prev
        })
    }

    #[inline]
    pub(crate) const fn as_ptr(&self) -> *mut *mut T {
        // SAFETY: Self is #[repr(transparent)] and internally
        // UnsafeCell<*mut T>. See also core_atomic.rs.
        unsafe { (*(self as *const Self as *const UnsafeCell<*mut T>)).get() }
    }
}
impl_default_bit_opts!(AtomicPtr, usize);

// ---------------------------------------------------------------------------
// AtomicInt

macro_rules! atomic_int {
    ($atomic_type:ident, $int_type:ident) => {
        #[repr(transparent)]
        pub(crate) struct $atomic_type {
            inner: core::sync::atomic::$atomic_type,
            // Prevent RefUnwindSafe from propagating from the core atomic type.
            _not_ref_unwind_safe: PhantomData<crate::utils::NotRefUnwindSafe>,
        }
        impl $atomic_type {
            #[inline]
            pub(crate) const fn new(v: $int_type) -> Self {
                Self {
                    inner: core::sync::atomic::$atomic_type::new(v),
                    _not_ref_unwind_safe: PhantomData,
                }
            }
            #[inline]
            pub(crate) fn is_lock_free() -> bool {
                Self::IS_ALWAYS_LOCK_FREE
            }
            // See the comment on AtomicPtr::IS_ALWAYS_LOCK_FREE.
            pub(crate) const IS_ALWAYS_LOCK_FREE: bool = cfg!(not(feature = "critical-section"));

            #[inline]
            #[cfg_attr(any(debug_assertions, miri), track_caller)]
            pub(crate) fn load(&self, order: Ordering) -> $int_type {
                crate::utils::assert_load_ordering(order);
                load!(self, order)
            }
            #[inline]
            #[cfg_attr(any(debug_assertions, miri), track_caller)]
            pub(crate) fn store(&self, val: $int_type, order: Ordering) {
                crate::utils::assert_store_ordering(order);
                store!(self, val, order);
            }

            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn swap(&self, val: $int_type, order: Ordering) -> $int_type {
                rmw!(self, |p| AtomicOps::atomic_swap(p, val, order), {
                    let prev = core::ptr::read(p);
                    core::ptr::write(p, val);
                    prev
                })
            }

            #[inline]
            #[cfg_attr(any(debug_assertions, miri), track_caller)]
            pub(crate) fn compare_exchange(
                &self,
                current: $int_type,
                new: $int_type,
                success: Ordering,
                failure: Ordering,
            ) -> Result<$int_type, $int_type> {
                crate::utils::assert_compare_exchange_ordering(success, failure);
                let order = crate::utils::upgrade_success_ordering(success, failure);
                rmw!(self, |p| AtomicOps::atomic_compare_exchange(p, current, new, order), {
                    let prev = core::ptr::read(p);
                    if prev == current {
                        core::ptr::write(p, new);
                        Ok(prev)
                    } else {
                        Err(prev)
                    }
                })
            }
            #[inline]
            #[cfg_attr(any(debug_assertions, miri), track_caller)]
            pub(crate) fn compare_exchange_weak(
                &self,
                current: $int_type,
                new: $int_type,
                success: Ordering,
                failure: Ordering,
            ) -> Result<$int_type, $int_type> {
                crate::utils::assert_compare_exchange_ordering(success, failure);
                let order = crate::utils::upgrade_success_ordering(success, failure);
                rmw!(self, |p| AtomicOps::atomic_compare_exchange_weak(p, current, new, order), {
                    let prev = core::ptr::read(p);
                    if prev == current {
                        core::ptr::write(p, new);
                        Ok(prev)
                    } else {
                        Err(prev)
                    }
                })
            }

            // Arithmetic RMWs ------------------------------------------------
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn fetch_add(&self, val: $int_type, order: Ordering) -> $int_type {
                rmw!(self, |p| AtomicOps::atomic_add(p, val, order), {
                    let prev = core::ptr::read(p);
                    core::ptr::write(p, prev.wrapping_add(val));
                    prev
                })
            }
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn fetch_sub(&self, val: $int_type, order: Ordering) -> $int_type {
                rmw!(self, |p| AtomicOps::atomic_sub(p, val, order), {
                    let prev = core::ptr::read(p);
                    core::ptr::write(p, prev.wrapping_sub(val));
                    prev
                })
            }

            // Bitwise RMWs ---------------------------------------------------
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn fetch_and(&self, val: $int_type, order: Ordering) -> $int_type {
                rmw!(self, |p| AtomicOps::atomic_and(p, val, order), {
                    let prev = core::ptr::read(p);
                    core::ptr::write(p, prev & val);
                    prev
                })
            }
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn fetch_nand(&self, val: $int_type, order: Ordering) -> $int_type {
                rmw!(self, |p| AtomicOps::atomic_nand(p, val, order), {
                    let prev = core::ptr::read(p);
                    core::ptr::write(p, !(prev & val));
                    prev
                })
            }
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn fetch_or(&self, val: $int_type, order: Ordering) -> $int_type {
                rmw!(self, |p| AtomicOps::atomic_or(p, val, order), {
                    let prev = core::ptr::read(p);
                    core::ptr::write(p, prev | val);
                    prev
                })
            }
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn fetch_xor(&self, val: $int_type, order: Ordering) -> $int_type {
                rmw!(self, |p| AtomicOps::atomic_xor(p, val, order), {
                    let prev = core::ptr::read(p);
                    core::ptr::write(p, prev ^ val);
                    prev
                })
            }

            // fetch_max / fetch_min -----------------------------------------
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn fetch_max(&self, val: $int_type, order: Ordering) -> $int_type {
                rmw!(self, |p| AtomicOps::atomic_update(p, order, |x| core::cmp::max(x, val)), {
                    let prev = core::ptr::read(p);
                    core::ptr::write(p, core::cmp::max(prev, val));
                    prev
                })
            }
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn fetch_min(&self, val: $int_type, order: Ordering) -> $int_type {
                rmw!(self, |p| AtomicOps::atomic_update(p, order, |x| core::cmp::min(x, val)), {
                    let prev = core::ptr::read(p);
                    core::ptr::write(p, core::cmp::min(prev, val));
                    prev
                })
            }

            // Unary RMWs ----------------------------------------------------
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn fetch_not(&self, order: Ordering) -> $int_type {
                self.fetch_xor(!0, order)
            }
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn fetch_neg(&self, order: Ordering) -> $int_type {
                rmw!(self, |p| AtomicOps::atomic_update(p, order, $int_type::wrapping_neg), {
                    let prev = core::ptr::read(p);
                    core::ptr::write(p, prev.wrapping_neg());
                    prev
                })
            }
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn not(&self, order: Ordering) {
                self.fetch_not(order);
            }
            #[inline]
            #[cfg_attr(miri, track_caller)]
            pub(crate) fn neg(&self, order: Ordering) {
                self.fetch_neg(order);
            }

            #[inline]
            pub(crate) const fn as_ptr(&self) -> *mut $int_type {
                // SAFETY: Self is #[repr(transparent)] and internally
                // UnsafeCell<$int_type>. See also core_atomic.rs.
                unsafe { (*(self as *const Self as *const UnsafeCell<$int_type>)).get() }
            }
        }
        impl_default_no_fetch_ops!($atomic_type, $int_type);
        impl_default_bit_opts!($atomic_type, $int_type);
    };
}

atomic_int!(AtomicIsize, isize);
atomic_int!(AtomicUsize, usize);
atomic_int!(AtomicI8, i8);
atomic_int!(AtomicU8, u8);
atomic_int!(AtomicI16, i16);
atomic_int!(AtomicU16, u16);
atomic_int!(AtomicI32, i32);
atomic_int!(AtomicU32, u32);

// SPDX-License-Identifier: Apache-2.0 OR MIT

/*
128-bit atomic implementation without inline assembly.

Adapted from https://github.com/rust-lang/rust/blob/1.84.0/library/core/src/sync/atomic.rs.

Note: This module is currently only enabled on Miri and ThreadSanitizer which
do not support inline assembly.

This uses `core::arch::x86_64::cmpxchg16b` on x86_64 and
`core::intrinsics::atomic_*` on aarch64, arm64ec, powerpc64, and s390x.

See README.md of this directory for performance comparison with the
implementation with inline assembly.

Note:
- This currently needs Rust 1.70 on x86_64, otherwise nightly compilers.
- On powerpc64, this requires LLVM 15+ and quadword-atomics target feature:
  https://github.com/llvm/llvm-project/commit/549e118e93c666914a1045fde38a2cac33e1e445
- On s390x, old LLVM (pre-18) generates libcalls for operations other than load/store/cmpxchg:
  https://github.com/llvm/llvm-project/commit/c568927f3e2e7d9804ea74ecbf11c16c014ddcbc
- On aarch64 big-endian, LLVM (as of 17) generates broken code. (wrong result in stress test)
  (on cfg(miri)/cfg(sanitize) it may be fine though)
- On powerpc64, LLVM (as of 17) doesn't support 128-bit atomic min/max:
  https://github.com/llvm/llvm-project/issues/68390
- On powerpc64le, LLVM (as of 17) generates broken code. (wrong result from fetch_add)
- On riscv64, LLVM does not automatically use 128-bit atomic instructions even if zacas feature is
  enabled, because doing it changes the ABI. (If the ability to do that is provided by LLVM in the
  future, it should probably be controlled by another ABI feature similar to forced-atomics.)
*/

include!("macros.rs");

#[allow(dead_code)] // we only use compare_exchange.
#[cfg(target_arch = "x86_64")]
#[cfg(not(target_feature = "cmpxchg16b"))]
#[path = "../fallback/outline_atomics.rs"]
mod fallback;

#[cfg(target_arch = "x86_64")]
#[cfg(not(target_feature = "cmpxchg16b"))]
#[path = "../detect/x86_64.rs"]
mod detect;

#[cfg(not(target_arch = "x86_64"))]
use core::intrinsics;
#[cfg(all(
    not(target_arch = "x86_64"),
    any(
        portable_atomic_intrinsics_ordering,
        all(portable_atomic_intrinsics_load_ordering, not(portable_atomic_sanitize_thread)),
    ),
))]
use core::intrinsics::AtomicOrdering;
use core::sync::atomic::Ordering::{self, AcqRel, Acquire, Relaxed, Release, SeqCst};

#[cfg(not(any(target_arch = "x86_64", portable_atomic_sanitize_thread)))]
items!({
    #[cfg(portable_atomic_intrinsics_load_ordering)]
    macro_rules! atomic_load {
        ($ptr:ident, $order:ident) => {{
            #[cfg(portable_atomic_intrinsics_volatile)]
            {
                intrinsics::atomic_load::<_, { AtomicOrdering::$order }, /* VOLATILE */ false>($ptr)
            }
            #[cfg(not(portable_atomic_intrinsics_volatile))]
            {
                intrinsics::atomic_load::<_, { AtomicOrdering::$order }>($ptr)
            }
        }};
    }
    #[cfg(not(portable_atomic_intrinsics_load_ordering))]
    macro_rules! atomic_load {
        ($ptr:ident, Acquire) => {
            intrinsics::atomic_load_acquire($ptr)
        };
        ($ptr:ident, Relaxed) => {
            intrinsics::atomic_load_relaxed($ptr)
        };
        ($ptr:ident, SeqCst) => {
            intrinsics::atomic_load_seqcst($ptr)
        };
    }

    #[cfg(portable_atomic_intrinsics_ordering)]
    macro_rules! atomic_store {
        ($ptr:ident, $val:ident, $order:ident) => {{
            #[cfg(portable_atomic_intrinsics_volatile)]
            {
                intrinsics::atomic_store::<_, { AtomicOrdering::$order }, /* VOLATILE */ false>(
                    $ptr, $val,
                )
            }
            #[cfg(not(portable_atomic_intrinsics_volatile))]
            {
                intrinsics::atomic_store::<_, { AtomicOrdering::$order }>($ptr, $val)
            }
        }};
    }
    #[cfg(not(portable_atomic_intrinsics_ordering))]
    macro_rules! atomic_store {
        ($ptr:ident, $val:ident, Release) => {
            intrinsics::atomic_store_release($ptr, $val)
        };
        ($ptr:ident, $val:ident, Relaxed) => {
            intrinsics::atomic_store_relaxed($ptr, $val)
        };
        ($ptr:ident, $val:ident, SeqCst) => {
            intrinsics::atomic_store_seqcst($ptr, $val)
        };
    }
});

#[cfg(not(target_arch = "x86_64"))]
items!({
    #[cfg(portable_atomic_intrinsics_ordering)]
    macro_rules! atomic_cxchg {
        ($op:ident, $ptr:ident, $old:ident, $new:ident, $success:ident, $failure:ident) => {{
            macro_rules! cxchg {
                ($s:ident, $f:ident) => {
                    intrinsics::$op::<_, { AtomicOrdering::$s }, { AtomicOrdering::$f }>(
                        $ptr, $old, $new,
                    )
                };
                ($s:ident) => {
                    match $failure {
                        Relaxed => cxchg!($s, Relaxed),
                        Acquire => cxchg!($s, Acquire),
                        SeqCst => cxchg!($s, SeqCst),
                        _ => unreachable!(),
                    }
                };
            }
            match $success {
                Relaxed => cxchg!(Relaxed),
                Acquire => cxchg!(Acquire),
                Release => cxchg!(Release),
                AcqRel => cxchg!(AcqRel),
                SeqCst => cxchg!(SeqCst),
                _ => unreachable!(),
            }
        }};
    }
    #[cfg(not(portable_atomic_intrinsics_ordering))]
    macro_rules! atomic_cxchg {
        (atomic_cxchg, $p:ident, $a:ident, $b:ident, $success:ident, $failure:ident) => {
            match ($success, $failure) {
                (Relaxed, Relaxed) => intrinsics::atomic_cxchg_relaxed_relaxed($p, $a, $b),
                (Relaxed, Acquire) => intrinsics::atomic_cxchg_relaxed_acquire($p, $a, $b),
                (Relaxed, SeqCst) => intrinsics::atomic_cxchg_relaxed_seqcst($p, $a, $b),
                (Acquire, Relaxed) => intrinsics::atomic_cxchg_acquire_relaxed($p, $a, $b),
                (Acquire, Acquire) => intrinsics::atomic_cxchg_acquire_acquire($p, $a, $b),
                (Acquire, SeqCst) => intrinsics::atomic_cxchg_acquire_seqcst($p, $a, $b),
                (Release, Relaxed) => intrinsics::atomic_cxchg_release_relaxed($p, $a, $b),
                (Release, Acquire) => intrinsics::atomic_cxchg_release_acquire($p, $a, $b),
                (Release, SeqCst) => intrinsics::atomic_cxchg_release_seqcst($p, $a, $b),
                (AcqRel, Relaxed) => intrinsics::atomic_cxchg_acqrel_relaxed($p, $a, $b),
                (AcqRel, Acquire) => intrinsics::atomic_cxchg_acqrel_acquire($p, $a, $b),
                (AcqRel, SeqCst) => intrinsics::atomic_cxchg_acqrel_seqcst($p, $a, $b),
                (SeqCst, Relaxed) => intrinsics::atomic_cxchg_seqcst_relaxed($p, $a, $b),
                (SeqCst, Acquire) => intrinsics::atomic_cxchg_seqcst_acquire($p, $a, $b),
                (SeqCst, SeqCst) => intrinsics::atomic_cxchg_seqcst_seqcst($p, $a, $b),
                _ => unreachable!(),
            }
        };
        (atomic_cxchgweak, $p:ident, $a:ident, $b:ident, $success:ident, $failure:ident) => {
            match ($success, $failure) {
                (Relaxed, Relaxed) => intrinsics::atomic_cxchgweak_relaxed_relaxed($p, $a, $b),
                (Relaxed, Acquire) => intrinsics::atomic_cxchgweak_relaxed_acquire($p, $a, $b),
                (Relaxed, SeqCst) => intrinsics::atomic_cxchgweak_relaxed_seqcst($p, $a, $b),
                (Acquire, Relaxed) => intrinsics::atomic_cxchgweak_acquire_relaxed($p, $a, $b),
                (Acquire, Acquire) => intrinsics::atomic_cxchgweak_acquire_acquire($p, $a, $b),
                (Acquire, SeqCst) => intrinsics::atomic_cxchgweak_acquire_seqcst($p, $a, $b),
                (Release, Relaxed) => intrinsics::atomic_cxchgweak_release_relaxed($p, $a, $b),
                (Release, Acquire) => intrinsics::atomic_cxchgweak_release_acquire($p, $a, $b),
                (Release, SeqCst) => intrinsics::atomic_cxchgweak_release_seqcst($p, $a, $b),
                (AcqRel, Relaxed) => intrinsics::atomic_cxchgweak_acqrel_relaxed($p, $a, $b),
                (AcqRel, Acquire) => intrinsics::atomic_cxchgweak_acqrel_acquire($p, $a, $b),
                (AcqRel, SeqCst) => intrinsics::atomic_cxchgweak_acqrel_seqcst($p, $a, $b),
                (SeqCst, Relaxed) => intrinsics::atomic_cxchgweak_seqcst_relaxed($p, $a, $b),
                (SeqCst, Acquire) => intrinsics::atomic_cxchgweak_seqcst_acquire($p, $a, $b),
                (SeqCst, SeqCst) => intrinsics::atomic_cxchgweak_seqcst_seqcst($p, $a, $b),
                _ => unreachable!(),
            }
        };
    }
});

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))))]
items!({
    #[cfg(portable_atomic_intrinsics_ordering)]
    macro_rules! atomic_rmw {
        ($op:ident, $ptr:expr, $val:expr, $order:ident $(, $extra:ty)?) => {{
            macro_rules! rmw {
                ($ord:ident) => {
                    intrinsics::$op::<_, $($extra,)? { AtomicOrdering::$ord }>($ptr, $val)
                };
            }
            match $order {
                Relaxed => rmw!(Relaxed),
                Acquire => rmw!(Acquire),
                Release => rmw!(Release),
                AcqRel => rmw!(AcqRel),
                SeqCst => rmw!(SeqCst),
                _ => unreachable!(),
            }
        }};
    }

    #[cfg(not(portable_atomic_intrinsics_ordering))]
    macro_rules! atomic_rmw {
        (atomic_xchg, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_xchg_acquire($ptr, $val),
                Release => intrinsics::atomic_xchg_release($ptr, $val),
                AcqRel => intrinsics::atomic_xchg_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_xchg_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_xchg_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
        (atomic_xadd, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_xadd_acquire($ptr, $val),
                Release => intrinsics::atomic_xadd_release($ptr, $val),
                AcqRel => intrinsics::atomic_xadd_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_xadd_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_xadd_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
        (atomic_xsub, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_xsub_acquire($ptr, $val),
                Release => intrinsics::atomic_xsub_release($ptr, $val),
                AcqRel => intrinsics::atomic_xsub_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_xsub_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_xsub_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
        (atomic_and, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_and_acquire($ptr, $val),
                Release => intrinsics::atomic_and_release($ptr, $val),
                AcqRel => intrinsics::atomic_and_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_and_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_and_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
        (atomic_nand, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_nand_acquire($ptr, $val),
                Release => intrinsics::atomic_nand_release($ptr, $val),
                AcqRel => intrinsics::atomic_nand_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_nand_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_nand_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
        (atomic_or, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_or_acquire($ptr, $val),
                Release => intrinsics::atomic_or_release($ptr, $val),
                AcqRel => intrinsics::atomic_or_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_or_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_or_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
        (atomic_xor, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_xor_acquire($ptr, $val),
                Release => intrinsics::atomic_xor_release($ptr, $val),
                AcqRel => intrinsics::atomic_xor_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_xor_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_xor_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
        (atomic_max, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_max_acquire($ptr, $val),
                Release => intrinsics::atomic_max_release($ptr, $val),
                AcqRel => intrinsics::atomic_max_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_max_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_max_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
        (atomic_min, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_min_acquire($ptr, $val),
                Release => intrinsics::atomic_min_release($ptr, $val),
                AcqRel => intrinsics::atomic_min_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_min_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_min_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
        (atomic_umax, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_umax_acquire($ptr, $val),
                Release => intrinsics::atomic_umax_release($ptr, $val),
                AcqRel => intrinsics::atomic_umax_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_umax_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_umax_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
        (atomic_umin, $ptr:expr, $val:expr, $order:ident) => {
            match $order {
                Acquire => intrinsics::atomic_umin_acquire($ptr, $val),
                Release => intrinsics::atomic_umin_release($ptr, $val),
                AcqRel => intrinsics::atomic_umin_acqrel($ptr, $val),
                Relaxed => intrinsics::atomic_umin_relaxed($ptr, $val),
                SeqCst => intrinsics::atomic_umin_seqcst($ptr, $val),
                _ => unreachable!(),
            }
        };
    }

    macro_rules! atomic_rmw_ptr {
        ($op:ident, $ptr:ident, $val:ident, $order:ident) => {{
            #[cfg(portable_atomic_intrinsics_ptr)]
            {
                atomic_rmw!($op, $ptr, $val, $order, _)
            }
            #[cfg(not(portable_atomic_intrinsics_ptr))]
            {
                atomic_rmw!($op, $ptr, $val, $order)
            }
        }};
    }
});

// ThreadSanitizer protects 128-bit load/store with a private lock, but RMWs can use
// native instructions without taking that lock.
// https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0/compiler-rt/lib/tsan/rtl/tsan_interface_atomic.cpp#L256-L302
#[cfg(any(target_arch = "x86_64", portable_atomic_sanitize_thread))]
#[inline]
fn strongest_failure_ordering(order: Ordering) -> Ordering {
    match order {
        Release | Relaxed => Relaxed,
        SeqCst => SeqCst,
        Acquire | AcqRel => Acquire,
        _ => unreachable!(),
    }
}

#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_load(src: *mut u128, order: Ordering) -> u128 {
    #[cfg(any(target_arch = "x86_64", portable_atomic_sanitize_thread))]
    // SAFETY: the caller must uphold the safety contract.
    unsafe {
        let fail_order = strongest_failure_ordering(order);
        match atomic_compare_exchange(src, 0, 0, order, fail_order) {
            Ok(v) | Err(v) => v,
        }
    }
    #[cfg(not(any(target_arch = "x86_64", portable_atomic_sanitize_thread)))]
    // SAFETY: the caller must uphold the safety contract.
    unsafe {
        match order {
            Acquire => atomic_load!(src, Acquire),
            Relaxed => atomic_load!(src, Relaxed),
            SeqCst => atomic_load!(src, SeqCst),
            _ => unreachable!(),
        }
    }
}

#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_store(dst: *mut u128, val: u128, order: Ordering) {
    #[cfg(any(target_arch = "x86_64", portable_atomic_sanitize_thread))]
    // SAFETY: the caller must uphold the safety contract.
    unsafe {
        atomic_swap(dst, val, order);
    }
    #[cfg(not(any(target_arch = "x86_64", portable_atomic_sanitize_thread)))]
    // SAFETY: the caller must uphold the safety contract.
    unsafe {
        match order {
            Release => atomic_store!(dst, val, Release),
            Relaxed => atomic_store!(dst, val, Relaxed),
            SeqCst => atomic_store!(dst, val, SeqCst),
            _ => unreachable!(),
        }
    }
}

#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_compare_exchange(
    dst: *mut u128,
    old: u128,
    new: u128,
    success: Ordering,
    failure: Ordering,
) -> Result<u128, u128> {
    #[cfg(target_arch = "x86_64")]
    let (val, ok) = {
        #[target_feature(enable = "cmpxchg16b")]
        #[cfg_attr(target_feature = "cmpxchg16b", inline)]
        #[cfg_attr(not(target_feature = "cmpxchg16b"), inline(never))]
        unsafe fn cmpxchg16b(
            dst: *mut u128,
            old: u128,
            new: u128,
            success: Ordering,
            failure: Ordering,
        ) -> (u128, bool) {
            #[cfg(portable_atomic_no_strict_provenance)]
            use crate::utils::ptr::PtrExt as _;
            debug_assert!(dst.addr() % 16 == 0);
            #[cfg(not(target_feature = "cmpxchg16b"))]
            {
                debug_assert!(detect::detect().cmpxchg16b());
            }
            // SAFETY: the caller must guarantee that `dst` is valid for both writes and
            // reads, 16-byte aligned (required by CMPXCHG16B), that there are no
            // concurrent non-atomic operations, and that the CPU supports CMPXCHG16B.
            let prev = unsafe { core::arch::x86_64::cmpxchg16b(dst, old, new, success, failure) };
            (prev, prev == old)
        }
        #[cfg(target_feature = "cmpxchg16b")]
        // SAFETY: the caller must guarantee that `dst` is valid for both writes and
        // reads, 16-byte aligned, that there are no concurrent non-atomic operations,
        // and cfg guarantees that CMPXCHG16B is available at compile-time.
        unsafe {
            cmpxchg16b(dst, old, new, success, failure)
        }
        #[cfg(not(target_feature = "cmpxchg16b"))]
        // SAFETY: the caller must guarantee that `dst` is valid for both writes and
        // reads, 16-byte aligned, and that there are no different kinds of concurrent accesses.
        unsafe {
            ifunc!(unsafe fn(
                dst: *mut u128, old: u128, new: u128, success: Ordering, failure: Ordering
            ) -> (u128, bool) {
                if detect::detect().cmpxchg16b() {
                    cmpxchg16b
                } else {
                    fallback::atomic_compare_exchange
                }
            })
        }
    };
    #[cfg(not(target_arch = "x86_64"))]
    // SAFETY: the caller must uphold the safety contract.
    let (val, ok) = unsafe { atomic_cxchg!(atomic_cxchg, dst, old, new, success, failure) };
    if ok { Ok(val) } else { Err(val) }
}

#[cfg(target_arch = "x86_64")]
use self::atomic_compare_exchange as atomic_compare_exchange_weak;
#[cfg(not(target_arch = "x86_64"))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_compare_exchange_weak(
    dst: *mut u128,
    old: u128,
    new: u128,
    success: Ordering,
    failure: Ordering,
) -> Result<u128, u128> {
    // SAFETY: the caller must uphold the safety contract.
    let (val, ok) = unsafe { atomic_cxchg!(atomic_cxchgweak, dst, old, new, success, failure) };
    if ok { Ok(val) } else { Err(val) }
}

#[inline(always)]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_update<F>(dst: *mut u128, order: Ordering, mut f: F) -> u128
where
    F: FnMut(u128) -> u128,
{
    // SAFETY: the caller must uphold the safety contract.
    unsafe {
        // This is a private function and all instances of `f` only operate on the value
        // loaded, so there is no need to synchronize the first load/failed CAS.
        let mut prev = atomic_load(dst, Ordering::Relaxed);
        loop {
            let next = f(prev);
            match atomic_compare_exchange_weak(dst, prev, next, order, Ordering::Relaxed) {
                Ok(x) => return x,
                Err(x) => prev = x,
            }
        }
    }
}

// On x86_64, we use core::arch::x86_64::cmpxchg16b instead of core::intrinsics.
// - On s390x, old LLVM (pre-18) generates libcalls for operations other than load/store/cmpxchg (see also module-level comment).
#[cfg(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18)))]
atomic_rmw_by_atomic_update!();
// On powerpc64, LLVM doesn't support 128-bit atomic min/max (see also module-level comment).
// ThreadSanitizer does not instrument atomic min/max.
#[cfg(all(
    any(target_arch = "powerpc64", portable_atomic_sanitize_thread),
    not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))),
))]
atomic_rmw_by_atomic_update!(cmp);

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_swap(dst: *mut u128, val: u128, order: Ordering) -> u128 {
    // Workaround for https://github.com/llvm/llvm-project/issues/60418
    // See comments on upgrade_rmw_ordering_for_pre_17_llvm for more.
    #[cfg(all(not(portable_atomic_llvm_17_or_later), not(miri)))]
    let order = crate::utils::upgrade_rmw_ordering_for_pre_17_llvm(order);
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_rmw!(atomic_xchg, dst, val, order) }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_add(dst: *mut u128, val: u128, order: Ordering) -> u128 {
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_rmw_ptr!(atomic_xadd, dst, val, order) }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_sub(dst: *mut u128, val: u128, order: Ordering) -> u128 {
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_rmw_ptr!(atomic_xsub, dst, val, order) }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_and(dst: *mut u128, val: u128, order: Ordering) -> u128 {
    // Workaround for https://github.com/llvm/llvm-project/issues/60418
    // See comments on upgrade_rmw_ordering_for_pre_17_llvm for more.
    #[cfg(all(not(portable_atomic_llvm_17_or_later), not(miri)))]
    let order = crate::utils::upgrade_rmw_ordering_for_pre_17_llvm(order);
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_rmw_ptr!(atomic_and, dst, val, order) }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_nand(dst: *mut u128, val: u128, order: Ordering) -> u128 {
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_rmw_ptr!(atomic_nand, dst, val, order) }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_or(dst: *mut u128, val: u128, order: Ordering) -> u128 {
    // Workaround for https://github.com/llvm/llvm-project/issues/60418
    // See comments on upgrade_rmw_ordering_for_pre_17_llvm for more.
    #[cfg(all(not(portable_atomic_llvm_17_or_later), not(miri)))]
    let order = crate::utils::upgrade_rmw_ordering_for_pre_17_llvm(order);
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_rmw_ptr!(atomic_or, dst, val, order) }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_xor(dst: *mut u128, val: u128, order: Ordering) -> u128 {
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_rmw_ptr!(atomic_xor, dst, val, order) }
}

#[cfg(not(any(
    target_arch = "x86_64",
    target_arch = "powerpc64",
    all(target_arch = "s390x", portable_atomic_pre_llvm_18),
    portable_atomic_sanitize_thread,
)))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_max(dst: *mut u128, val: u128, order: Ordering) -> i128 {
    // Workaround for https://github.com/llvm/llvm-project/issues/60418
    // See comments on upgrade_rmw_ordering_for_pre_17_llvm for more.
    #[cfg(all(not(portable_atomic_llvm_17_or_later), not(miri)))]
    let order = crate::utils::upgrade_rmw_ordering_for_pre_17_llvm(order);
    #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
    // SAFETY: the caller must uphold the safety contract.
    unsafe {
        atomic_rmw!(atomic_max, dst.cast::<i128>(), val as i128, order)
    }
}

#[cfg(not(any(
    target_arch = "x86_64",
    target_arch = "powerpc64",
    all(target_arch = "s390x", portable_atomic_pre_llvm_18),
    portable_atomic_sanitize_thread,
)))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_min(dst: *mut u128, val: u128, order: Ordering) -> i128 {
    // Workaround for https://github.com/llvm/llvm-project/issues/60418
    // See comments on upgrade_rmw_ordering_for_pre_17_llvm for more.
    #[cfg(all(not(portable_atomic_llvm_17_or_later), not(miri)))]
    let order = crate::utils::upgrade_rmw_ordering_for_pre_17_llvm(order);
    #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
    // SAFETY: the caller must uphold the safety contract.
    unsafe {
        atomic_rmw!(atomic_min, dst.cast::<i128>(), val as i128, order)
    }
}

#[cfg(not(any(
    target_arch = "x86_64",
    target_arch = "powerpc64",
    all(target_arch = "s390x", portable_atomic_pre_llvm_18),
    portable_atomic_sanitize_thread,
)))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_umax(dst: *mut u128, val: u128, order: Ordering) -> u128 {
    // Workaround for https://github.com/llvm/llvm-project/issues/60418
    // See comments on upgrade_rmw_ordering_for_pre_17_llvm for more.
    #[cfg(all(not(portable_atomic_llvm_17_or_later), not(miri)))]
    let order = crate::utils::upgrade_rmw_ordering_for_pre_17_llvm(order);
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_rmw!(atomic_umax, dst, val, order) }
}

#[cfg(not(any(
    target_arch = "x86_64",
    target_arch = "powerpc64",
    all(target_arch = "s390x", portable_atomic_pre_llvm_18),
    portable_atomic_sanitize_thread,
)))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_umin(dst: *mut u128, val: u128, order: Ordering) -> u128 {
    // Workaround for https://github.com/llvm/llvm-project/issues/60418
    // See comments on upgrade_rmw_ordering_for_pre_17_llvm for more.
    #[cfg(all(not(portable_atomic_llvm_17_or_later), not(miri)))]
    let order = crate::utils::upgrade_rmw_ordering_for_pre_17_llvm(order);
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_rmw!(atomic_umin, dst, val, order) }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_not(dst: *mut u128, order: Ordering) -> u128 {
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_xor(dst, !0, order) }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "s390x", portable_atomic_pre_llvm_18))))]
#[inline]
#[cfg_attr(miri, track_caller)] // even without panics, this helps for Miri backtraces
unsafe fn atomic_neg(dst: *mut u128, order: Ordering) -> u128 {
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_update(dst, order, u128::wrapping_neg) }
}

#[cfg(not(target_arch = "x86_64"))]
#[inline]
const fn is_lock_free() -> bool {
    IS_ALWAYS_LOCK_FREE
}
#[cfg(not(target_arch = "x86_64"))]
const IS_ALWAYS_LOCK_FREE: bool = true;

#[cfg(target_arch = "x86_64")]
#[inline]
fn is_lock_free() -> bool {
    #[cfg(target_feature = "cmpxchg16b")]
    {
        // CMPXCHG16B is available at compile-time.
        true
    }
    #[cfg(not(target_feature = "cmpxchg16b"))]
    {
        detect::detect().cmpxchg16b()
    }
}
#[cfg(target_arch = "x86_64")]
const IS_ALWAYS_LOCK_FREE: bool = cfg!(target_feature = "cmpxchg16b");

atomic128!(AtomicI128, i128, atomic_max, atomic_min);
atomic128!(AtomicU128, u128, atomic_umax, atomic_umin);

#[cfg(test)]
mod tests {
    use super::*;

    test_atomic_int!(i128);
    test_atomic_int!(u128);

    // load/store/swap implementation is not affected by signedness, so it is
    // enough to test only unsigned types.
    stress_test!(u128);
}

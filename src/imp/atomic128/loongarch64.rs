// SPDX-License-Identifier: Apache-2.0 OR MIT

/*
128-bit atomic implementation on LoongArch64.

This architecture provides the following 128-bit atomic instructions:

- sc.q: SC (paired with ll.d/ld.d) (SCQ extension, LoongArch v1.1)
- vld/vst: load/store (when SCQ is supported, 16-byte aligned vld/vst is single-copy atomic) (LSX extension)

128-bit atomics are lock-free only if BOTH LSX and SCQ are available, and this module is only
used when lsx is enabled at compile-time:

- Load must use vld. A load implemented by an LL/SC loop (or CAS) writes memory with sc.q,
  so it faults on read-only memory (e.g., a 128-bit atomic in .rodata or a read-only mapping).
- Lock-free and lock-based 128-bit atomic operations must not be mixed on the same object
  (e.g., a lock-free vld load can observe a torn value written by a lock-based store, and
  a lock-free store can break the atomicity of a lock-based RMW). So if either LSX or SCQ is
  unavailable, all 128-bit operations (including load/store) use the fallback implementation.

This matches the condition under which LLVM and libatomic (whose ifunc checks both
HWCAP_LOONGARCH_LSX and CPUCFG2.SCQ) treat 16-byte atomics as lock-free, so 128-bit atomics
of this crate are lock-free under the same condition as C/C++ code using libatomic.

`sc.q rd, rk, rj` conditionally stores rd:rk (lo:hi) to the 16 bytes at rj if the LLbit set by
the preceding `ll.d` (to the low 8 bytes at rj) is still set, and writes the result (1 on success,
0 on failure) to rd.

In LL/SC-based RMW loops, the high 8 bytes are read by a plain `ld.d`, so the pair read by
ll.d/ld.d is only guaranteed to be a single-copy atomic snapshot once the subsequent sc.q
succeeds (which is always the case when the loop exits).

CAS reads the whole 16 bytes with a single vld after ll.d (ll.d is only used to set the LLbit),
so the value returned on comparison failure is a single-copy atomic snapshot and no sc.q is
needed to validate it. The vld must not be satisfied before the ll.d (otherwise it could see a
value older than the one the LLbit was set on, and the sc.q could still succeed). Both read the
same address, so this only needs a same-address load-load barrier (`dbar 0x700`), which is
unnecessary if LD_SEQ_SA is available. The same barrier orders ld.d after ll.d in RMW loops.

The instruction sequences and barriers used here are the same as LLVM's lowering of
128-bit atomic operations on LoongArch64 with `+lsx,+scq`.
LL/SC loops (ll.d ... sc.q) need no extra barriers for any ordering, the same as
LLVM's lowering of 32/64-bit LL/SC-based atomic RMWs on LoongArch. CAS emits a barrier only on
the comparison failure path, chosen by the failure ordering (the same as 32/64-bit CAS).

Note that we do not separate LL and SC into separate functions, but handle
them within a single asm block. This is because it is theoretically possible
for the compiler to insert operations that might clear the reservation between
LL and SC. See aarch64.rs for details.

If the scq target feature is not enabled at compile-time, we use run-time detection (CPUCFG)
and use the lock-based fallback implementation for all operations if SCQ is not available
(outline-atomics). Since lsx is required at compile-time (the compiler is allowed to use LSX
instructions anywhere in the program), only SCQ needs to be detected at run-time.
Run-time detection also treats SCQ as unavailable if sc.q is erratic (see detect/loongarch64.rs).
Note that 16-byte vld/vst are only guaranteed to be single-copy atomic on CPUs that support SCQ,
so they are only used when SCQ is available.

Note: On Miri and ThreadSanitizer which do not support inline assembly, we don't use
this module and use fallback implementation instead.

Refs:
- LoongArch Reference Manual Volume 1: Basic Architecture
  https://loongson.github.io/LoongArch-Documentation/LoongArch-Vol1-EN.html
- LoongArch Reference Manual v1.10 (SCQ, LD_SEQ_SA)
  https://github.com/loongson/LoongArch-Documentation/releases
- atomic-maybe-uninit
  https://github.com/taiki-e/atomic-maybe-uninit

See tests/asm-test/asm/portable-atomic for generated assembly.
*/

include!("macros.rs");

#[cfg(not(any(target_feature = "scq", portable_atomic_target_feature = "scq")))]
#[path = "../fallback/outline_atomics.rs"]
mod fallback;

#[cfg(not(portable_atomic_no_outline_atomics))]
#[cfg(any(test, not(any(target_feature = "scq", portable_atomic_target_feature = "scq"))))]
#[path = "../detect/loongarch64.rs"]
mod detect;

use core::sync::atomic::Ordering;

#[cfg(portable_atomic_no_strict_provenance)]
use crate::utils::ptr::PtrExt as _;
use crate::utils::{Pair, U128};

macro_rules! debug_assert_scq {
    () => {
        #[cfg(not(any(target_feature = "scq", portable_atomic_target_feature = "scq")))]
        {
            debug_assert!(detect::detect().scq());
        }
    };
}

// Barrier hints used by LLVM:
// - 0x10 (16): full barrier
// - 0x12 (18): release (load/store -> store)
// - 0x14 (20): acquire (load -> load/store)
// - 0x700 (1792): same-address load-load barrier (unnecessary if ld-seq-sa is available)

// Same-address load-load barrier. Used to order the load of the 16 bytes (vld or ld.d) after
// ll.d, and after relaxed load and CAS failure if the failure ordering is Relaxed.
#[cfg(not(target_feature = "ld-seq-sa"))]
macro_rules! ld_seq_sa_fence {
    () => {
        "dbar 0x700\n"
    };
}
#[cfg(target_feature = "ld-seq-sa")]
macro_rules! ld_seq_sa_fence {
    () => {
        ""
    };
}

// The sequence of ll.d -> dbar 0x700 -> ld.d is used to read the 16 bytes at the start of LL/SC
// RMW loops. The dbar 0x700 here orders the read of the high half after ll.d.
macro_rules! ll_q {
    ($lo:tt, $hi:tt, $src:tt) => {
        concat!(
            "ll.d ",
            $lo,
            ", ",
            $src,
            ", 0\n", // atomic { LLbit = 1; lo = *src }
            ld_seq_sa_fence!(),
            "ld.d ",
            $hi,
            ", ",
            $src,
            ", 8" // hi = *src.byte_add(8)
        )
    };
}

// vr_clobber_note: vld/vst/etc. use vr0-vr2, but we declare $f0-$f2 as clobbered instead of
// $vr0-$vr2, because vreg ($vr*) operands in asm! are only supported since Rust 1.98. $fN is the
// low 64 bits of $vrN (and $xrN) and they share the same register unit in LLVM, so clobbering
// $fN also clobbers the whole $vrN/$xrN.

// If scq is available at compile-time, we can always use atomic_load_scq.
#[cfg(any(target_feature = "scq", portable_atomic_target_feature = "scq"))]
use self::atomic_load_scq as atomic_load;
// Otherwise, we need to do run-time detection and can use atomic_load_scq only if scq is available.
#[cfg(not(any(target_feature = "scq", portable_atomic_target_feature = "scq")))]
#[inline]
unsafe fn atomic_load(src: *mut u128, order: Ordering) -> u128 {
    fn_alias! {
        // inline(never) is just a hint and also not strictly necessary
        // because we use ifunc helper macro, but used for clarity.
        #[inline(never)]
        unsafe fn(src: *mut u128) -> u128;
        atomic_load_scq_relaxed = atomic_load_scq(Ordering::Relaxed);
        atomic_load_scq_acquire = atomic_load_scq(Ordering::Acquire);
        atomic_load_scq_seqcst = atomic_load_scq(Ordering::SeqCst);
    }
    // SAFETY: the caller must uphold the safety contract.
    // we only calls atomic_load_scq if scq is available.
    unsafe {
        match order {
            Ordering::Relaxed => {
                ifunc!(unsafe fn(src: *mut u128) -> u128 {
                    if detect::detect().scq() {
                        atomic_load_scq_relaxed
                    } else {
                        fallback::atomic_load_non_seqcst
                    }
                })
            }
            Ordering::Acquire => {
                ifunc!(unsafe fn(src: *mut u128) -> u128 {
                    if detect::detect().scq() {
                        atomic_load_scq_acquire
                    } else {
                        fallback::atomic_load_non_seqcst
                    }
                })
            }
            Ordering::SeqCst => {
                ifunc!(unsafe fn(src: *mut u128) -> u128 {
                    if detect::detect().scq() {
                        atomic_load_scq_seqcst
                    } else {
                        fallback::atomic_load_seqcst
                    }
                })
            }
            _ => unreachable!(),
        }
    }
}
#[inline]
unsafe fn atomic_load_scq(src: *mut u128, order: Ordering) -> u128 {
    debug_assert!(src.addr() % 16 == 0);
    debug_assert_scq!();
    let (out_lo, out_hi);

    // SAFETY: the caller must uphold the safety contract.
    unsafe {
        // vld with 16-byte aligned address is single-copy atomic when SCQ is supported.
        macro_rules! atomic_load {
            ($($fence:tt)*) => {
                __asm!(
                    "vld $vr0, {src}, 0",             // atomic { vr0 = *src }
                    "vpickve2gr.d {out_lo}, $vr0, 0", // out_lo = vr0[0]
                    "vpickve2gr.d {out_hi}, $vr0, 1", // out_hi = vr0[1]
                    $($fence)*,                       // fence
                    src = in(reg) ptr_reg!(src),
                    out("$f0") _, // vr0 (see vr_clobber_note)
                    out_lo = lateout(reg) out_lo,
                    out_hi = lateout(reg) out_hi,
                    options(nostack, preserves_flags),
                )
            };
        }
        match order {
            // Barrier is needed to prevent reordering of relaxed loads from the same address.
            Ordering::Relaxed => atomic_load!(ld_seq_sa_fence!()),
            Ordering::Acquire => atomic_load!("dbar 0x14"),
            Ordering::SeqCst => atomic_load!("dbar 0x10"),
            _ => unreachable!(),
        }
    }
    // SAFETY: all fields of U128 are plain old data types.
    unsafe { U128 { pair: Pair { lo: out_lo, hi: out_hi } }.whole }
}

// If scq is available at compile-time, we can always use atomic_store_scq.
#[cfg(any(target_feature = "scq", portable_atomic_target_feature = "scq"))]
use self::atomic_store_scq as atomic_store;
// Otherwise, we need to do run-time detection and can use atomic_store_scq only if scq is available.
#[cfg(not(any(target_feature = "scq", portable_atomic_target_feature = "scq")))]
#[inline]
unsafe fn atomic_store(dst: *mut u128, val: u128, order: Ordering) {
    fn_alias! {
        // inline(never) is just a hint and also not strictly necessary
        // because we use ifunc helper macro, but used for clarity.
        #[inline(never)]
        unsafe fn(dst: *mut u128, val: u128);
        atomic_store_scq_relaxed = atomic_store_scq(Ordering::Relaxed);
        atomic_store_scq_release = atomic_store_scq(Ordering::Release);
        atomic_store_scq_seqcst = atomic_store_scq(Ordering::SeqCst);
    }
    // SAFETY: the caller must uphold the safety contract.
    // we only calls atomic_store_scq if scq is available.
    unsafe {
        match order {
            Ordering::Relaxed => {
                ifunc!(unsafe fn(dst: *mut u128, val: u128) {
                    if detect::detect().scq() {
                        atomic_store_scq_relaxed
                    } else {
                        fallback::atomic_store_non_seqcst
                    }
                });
            }
            Ordering::Release => {
                ifunc!(unsafe fn(dst: *mut u128, val: u128) {
                    if detect::detect().scq() {
                        atomic_store_scq_release
                    } else {
                        fallback::atomic_store_non_seqcst
                    }
                });
            }
            Ordering::SeqCst => {
                ifunc!(unsafe fn(dst: *mut u128, val: u128) {
                    if detect::detect().scq() {
                        atomic_store_scq_seqcst
                    } else {
                        fallback::atomic_store_seqcst
                    }
                });
            }
            _ => unreachable!(),
        }
    }
}
#[inline]
unsafe fn atomic_store_scq(dst: *mut u128, val: u128, order: Ordering) {
    debug_assert!(dst.addr() % 16 == 0);
    debug_assert_scq!();
    let val = U128 { whole: val };

    // SAFETY: the caller must uphold the safety contract.
    unsafe {
        // vst with 16-byte aligned address is single-copy atomic when SCQ is supported.
        macro_rules! atomic_store {
            ($acquire:tt, $release:tt) => {
                __asm!(
                    "vinsgr2vr.d $vr0, {val_lo}, 0", // vr0[0] = val_lo
                    "vinsgr2vr.d $vr0, {val_hi}, 1", // vr0[1] = val_hi
                    $release,                        // fence
                    "vst $vr0, {dst}, 0",            // atomic { *dst = vr0 }
                    $acquire,                        // fence
                    dst = in(reg) ptr_reg!(dst),
                    val_lo = in(reg) val.pair.lo,
                    val_hi = in(reg) val.pair.hi,
                    out("$f0") _, // vr0 (see vr_clobber_note)
                    options(nostack, preserves_flags),
                )
            };
        }
        match order {
            Ordering::Relaxed => atomic_store!("", ""),
            Ordering::Release => atomic_store!("", "dbar 0x12"),
            Ordering::SeqCst => atomic_store!("dbar 0x10", "dbar 0x10"),
            _ => unreachable!(),
        }
    }
}

#[inline]
unsafe fn atomic_compare_exchange(
    dst: *mut u128,
    old: u128,
    new: u128,
    success: Ordering,
    failure: Ordering,
) -> Result<u128, u128> {
    #[cfg(any(target_feature = "scq", portable_atomic_target_feature = "scq"))]
    // SAFETY: the caller must uphold the safety contract.
    // cfg guarantees that scq instructions are available at compile-time.
    let (prev, ok) = unsafe { atomic_compare_exchange_scq(dst, old, new, success, failure) };
    #[cfg(not(any(target_feature = "scq", portable_atomic_target_feature = "scq")))]
    let (prev, ok) = {
        fn_alias! {
            // inline(never) is just a hint and also not strictly necessary
            // because we use ifunc helper macro, but used for clarity.
            #[inline(never)]
            unsafe fn(dst: *mut u128, old: u128, new: u128) -> (u128, bool);
            // atomic_compare_exchange_scq only cares about whether failure ordering is Relaxed.
            // (Success ordering is ignored and Acquire/SeqCst failure orderings generate the same code.)
            scq_relaxed_fn = atomic_compare_exchange_scq(Ordering::Relaxed, Ordering::Relaxed);
            scq_acquire_fn = atomic_compare_exchange_scq(Ordering::Acquire, Ordering::Acquire);
            scq_seqcst_fn = atomic_compare_exchange_scq(Ordering::SeqCst, Ordering::SeqCst);
        }
        // SAFETY: the caller must uphold the safety contract.
        // we only calls atomic_compare_exchange_scq if scq is available.
        unsafe {
            match (success, failure) {
                (Ordering::SeqCst, _) | (_, Ordering::SeqCst) => {
                    ifunc!(unsafe fn(dst: *mut u128, old: u128, new: u128) -> (u128, bool) {
                        if detect::detect().scq() {
                            scq_seqcst_fn
                        } else {
                            fallback::atomic_compare_exchange_seqcst
                        }
                    })
                }
                (_, Ordering::Relaxed) => {
                    ifunc!(unsafe fn(dst: *mut u128, old: u128, new: u128) -> (u128, bool) {
                        if detect::detect().scq() {
                            scq_relaxed_fn
                        } else {
                            fallback::atomic_compare_exchange_non_seqcst
                        }
                    })
                }
                _ => {
                    ifunc!(unsafe fn(dst: *mut u128, old: u128, new: u128) -> (u128, bool) {
                        if detect::detect().scq() {
                            scq_acquire_fn
                        } else {
                            fallback::atomic_compare_exchange_non_seqcst
                        }
                    })
                }
            }
        }
    };
    if ok { Ok(prev) } else { Err(prev) }
}
#[inline]
unsafe fn atomic_compare_exchange_scq(
    dst: *mut u128,
    old: u128,
    new: u128,
    _success: Ordering,
    failure: Ordering,
) -> (u128, bool) {
    debug_assert!(dst.addr() % 16 == 0);
    debug_assert_scq!();
    let old = U128 { whole: old };
    let new = U128 { whole: new };
    let (prev_lo, prev_hi);
    let ok: u64;

    // SAFETY: the caller must uphold the safety contract.
    unsafe {
        // Note: vseteqz.v/bceqz use $fcc0, so preserves_flags is not used.
        macro_rules! cmpxchg {
            ($fail_fence:expr) => {
                __asm!(
                    "vinsgr2vr.d $vr0, {old_lo}, 0",           // vr0[0] = old_lo
                    "vinsgr2vr.d $vr0, {old_hi}, 1",           // vr0[1] = old_hi
                    "2:", // 'retry:
                        "ll.d {r}, {dst}, 0",                  // atomic { LLbit = 1; r = *dst } (only used to set LLbit)
                        ld_seq_sa_fence!(),                    // fence
                        "vld $vr1, {dst}, 0",                  // atomic { vr1 = *dst }
                        "vxor.v $vr2, $vr1, $vr0",             // vr2 = vr1 ^ vr0
                        "vseteqz.v $fcc0, $vr2",               // fcc0 = vr2 == 0 (fcc0 = vr1 == old)
                        "bceqz $fcc0, 3f",                     // if fcc0 == 0 { jump 'cmp-fail }
                        "move {r}, {new_lo}",                  // r = new_lo
                        "sc.q {r}, {new_hi}, {dst}",           // atomic { if LLbit == 1 { *dst = r:new_hi; r = 1 } else { r = 0 }; LLbit = 0 }
                        "beqz {r}, 2b",                        // if r == 0 { jump 'retry }
                        "b 4f",                                // jump 'success
                    "3:", // 'cmp-fail:
                        $fail_fence,                           // fence
                    "4:", // 'success:
                    "vpickve2gr.d {prev_lo}, $vr1, 0",         // prev_lo = vr1[0]
                    "vpickve2gr.d {prev_hi}, $vr1, 1",         // prev_hi = vr1[1]
                    "movcf2gr {ok}, $fcc0",                    // ok = fcc0
                    dst = in(reg) ptr_reg!(dst),
                    old_lo = in(reg) old.pair.lo,
                    old_hi = in(reg) old.pair.hi,
                    new_lo = in(reg) new.pair.lo,
                    new_hi = in(reg) new.pair.hi,
                    prev_lo = lateout(reg) prev_lo,
                    prev_hi = lateout(reg) prev_hi,
                    ok = lateout(reg) ok,
                    r = out(reg) _,
                    out("$f0") _, // vr0 (see vr_clobber_note)
                    out("$f1") _, // vr1 (see vr_clobber_note)
                    out("$f2") _, // vr2 (see vr_clobber_note)
                    options(nostack),
                )
            };
        }
        match failure {
            Ordering::Relaxed => cmpxchg!(ld_seq_sa_fence!()),
            _ => cmpxchg!("dbar 0x14"),
        }
        let prev = U128 { pair: Pair { lo: prev_lo, hi: prev_hi } }.whole;
        (prev, ok != 0)
    }
}

// LLVM also uses the same sequence as strong CAS for weak CAS.
use self::atomic_compare_exchange as atomic_compare_exchange_weak;

/// Atomic RMW by LL/SC loop (3 arguments)
/// `unsafe fn(dst: *mut u128, val: u128, order: Ordering) -> u128;`
///
/// `$op` can use the following registers:
/// - val_lo/val_hi pair: val argument (read-only for `$op`)
/// - prev_lo/prev_hi pair: previous value loaded by ll.d/ld.d (read-only for `$op`)
/// - new_lo/new_hi pair: new value that will be stored by sc.q
/// - registers passed by `[$reg]`: scratch registers (e.g., tmp0, tmp1, tmp2)
macro_rules! atomic_rmw_ll_sc_3 {
    ($name:ident, [$($reg:tt)*], $($op:tt)*) => {
        #[inline]
        unsafe fn $name(dst: *mut u128, val: u128, _order: Ordering) -> u128 {
            debug_assert!(dst.addr() % 16 == 0);
            debug_assert_scq!();
            let val = U128 { whole: val };
            let (prev_lo, prev_hi);

            // SAFETY: the caller must uphold the safety contract.
            // LL/SC loops need no extra barriers for any ordering.
            unsafe {
                __asm!(
                    "2:", // 'retry:
                        ll_q!("{prev_lo}", "{prev_hi}", "{dst}"), // atomic { LLbit = 1; prev_lo:prev_hi = *dst } (validated by sc.q)
                        $($op)*
                        "sc.q {new_lo}, {new_hi}, {dst}",         // atomic { if LLbit == 1 { *dst = new_lo:new_hi; new_lo = 1 } else { new_lo = 0 }; LLbit = 0 }
                        "beqz {new_lo}, 2b",                      // if new_lo == 0 { jump 'retry }
                    dst = in(reg) ptr_reg!(dst),
                    val_lo = in(reg) val.pair.lo,
                    val_hi = in(reg) val.pair.hi,
                    prev_lo = out(reg) prev_lo,
                    prev_hi = out(reg) prev_hi,
                    new_lo = out(reg) _,
                    new_hi = out(reg) _,
                    $($reg)*
                    options(nostack, preserves_flags),
                );
                U128 { pair: Pair { lo: prev_lo, hi: prev_hi } }.whole
            }
        }
    };
}
/// Atomic RMW by LL/SC loop (2 arguments)
/// `unsafe fn(dst: *mut u128, order: Ordering) -> u128;`
///
/// `$op` can use the following registers:
/// - prev_lo/prev_hi pair: previous value loaded by ll.d/ld.d (read-only for `$op`)
/// - new_lo/new_hi pair: new value that will be stored by sc.q
/// - registers passed by `[$reg]`: scratch registers (e.g., tmp0)
macro_rules! atomic_rmw_ll_sc_2 {
    ($name:ident, [$($reg:tt)*], $($op:tt)*) => {
        #[inline]
        unsafe fn $name(dst: *mut u128, _order: Ordering) -> u128 {
            debug_assert!(dst.addr() % 16 == 0);
            debug_assert_scq!();
            let (prev_lo, prev_hi);

            // SAFETY: the caller must uphold the safety contract.
            // LL/SC loops need no extra barriers for any ordering.
            unsafe {
                __asm!(
                    "2:", // 'retry:
                        ll_q!("{prev_lo}", "{prev_hi}", "{dst}"), // atomic { LLbit = 1; prev_lo:prev_hi = *dst } (validated by sc.q)
                        $($op)*
                        "sc.q {new_lo}, {new_hi}, {dst}",         // atomic { if LLbit == 1 { *dst = new_lo:new_hi; new_lo = 1 } else { new_lo = 0 }; LLbit = 0 }
                        "beqz {new_lo}, 2b",                      // if new_lo == 0 { jump 'retry }
                    dst = in(reg) ptr_reg!(dst),
                    prev_lo = out(reg) prev_lo,
                    prev_hi = out(reg) prev_hi,
                    new_lo = out(reg) _,
                    new_hi = out(reg) _,
                    $($reg)*
                    options(nostack, preserves_flags),
                );
                U128 { pair: Pair { lo: prev_lo, hi: prev_hi } }.whole
            }
        }
    };
}

#[inline]
unsafe fn atomic_swap_scq(dst: *mut u128, val: u128, _order: Ordering) -> u128 {
    debug_assert!(dst.addr() % 16 == 0);
    debug_assert_scq!();
    let val = U128 { whole: val };
    let (prev_lo, prev_hi);

    // SAFETY: the caller must uphold the safety contract.
    // LL/SC loops need no extra barriers for any ordering.
    unsafe {
        __asm!(
            "2:", // 'retry:
                ll_q!("{prev_lo}", "{prev_hi}", "{dst}"), // atomic { LLbit = 1; prev_lo:prev_hi = *dst } (validated by sc.q)
                "move {r}, {val_lo}",                     // r = val_lo
                "sc.q {r}, {val_hi}, {dst}",              // atomic { if LLbit == 1 { *dst = r:val_hi; r = 1 } else { r = 0 }; LLbit = 0 }
                "beqz {r}, 2b",                           // if r == 0 { jump 'retry }
            dst = in(reg) ptr_reg!(dst),
            val_lo = in(reg) val.pair.lo,
            val_hi = in(reg) val.pair.hi,
            prev_lo = out(reg) prev_lo,
            prev_hi = out(reg) prev_hi,
            r = out(reg) _,
            options(nostack, preserves_flags),
        );
        U128 { pair: Pair { lo: prev_lo, hi: prev_hi } }.whole
    }
}
atomic_rmw_ll_sc_3! {
    atomic_add_scq, [tmp0 = out(reg) _,],
    "add.d {new_lo}, {prev_lo}, {val_lo}", // new_lo = prev_lo + val_lo
    "sltu {tmp0}, {new_lo}, {prev_lo}",    // tmp0 = carry
    "add.d {new_hi}, {prev_hi}, {val_hi}", // new_hi = prev_hi + val_hi
    "add.d {new_hi}, {new_hi}, {tmp0}",    // new_hi += carry
}
atomic_rmw_ll_sc_3! {
    atomic_sub_scq, [tmp0 = out(reg) _,],
    "sltu {tmp0}, {prev_lo}, {val_lo}",    // tmp0 = borrow
    "sub.d {new_lo}, {prev_lo}, {val_lo}", // new_lo = prev_lo - val_lo
    "sub.d {new_hi}, {prev_hi}, {val_hi}", // new_hi = prev_hi - val_hi
    "sub.d {new_hi}, {new_hi}, {tmp0}",    // new_hi -= borrow
}
atomic_rmw_ll_sc_3! {
    atomic_and_scq, [],
    "and {new_lo}, {prev_lo}, {val_lo}", // new_lo = prev_lo & val_lo
    "and {new_hi}, {prev_hi}, {val_hi}", // new_hi = prev_hi & val_hi
}
// val is inverted outside the loop: !(prev & val) = !val | !prev
#[inline]
unsafe fn atomic_nand_scq(dst: *mut u128, val: u128, order: Ordering) -> u128 {
    atomic_rmw_ll_sc_3! {
        atomic_orn_scq, [],
        "orn {new_lo}, {val_lo}, {prev_lo}", // new_lo = val_lo | !prev_lo
        "orn {new_hi}, {val_hi}, {prev_hi}", // new_hi = val_hi | !prev_hi
    }
    // SAFETY: the caller must uphold the safety contract.
    unsafe { atomic_orn_scq(dst, !val, order) }
}
atomic_rmw_ll_sc_3! {
    atomic_or_scq, [],
    "or {new_lo}, {prev_lo}, {val_lo}", // new_lo = prev_lo | val_lo
    "or {new_hi}, {prev_hi}, {val_hi}", // new_hi = prev_hi | val_hi
}
atomic_rmw_ll_sc_3! {
    atomic_xor_scq, [],
    "xor {new_lo}, {prev_lo}, {val_lo}", // new_lo = prev_lo ^ val_lo
    "xor {new_hi}, {prev_hi}, {val_hi}", // new_hi = prev_hi ^ val_hi
}

// For max/min, first compute tmp0 = (prev < val) as 128-bit integers, then select new value.
atomic_rmw_ll_sc_3! {
    atomic_max_scq, [tmp0 = out(reg) _, tmp1 = out(reg) _, tmp2 = out(reg) _,],
    "slt {tmp0}, {prev_hi}, {val_hi}",     // tmp0 = prev_hi(i) < val_hi(i)
    "sltu {tmp1}, {prev_lo}, {val_lo}",    // tmp1 = prev_lo(u) < val_lo(u)
    "xor {tmp2}, {prev_hi}, {val_hi}",     // tmp2 = prev_hi ^ val_hi
    "maskeqz {tmp0}, {tmp0}, {tmp2}",      // tmp0 = if tmp2 == 0 { 0 } else { tmp0 }
    "masknez {tmp1}, {tmp1}, {tmp2}",      // tmp1 = if tmp2 != 0 { 0 } else { tmp1 }
    "or {tmp0}, {tmp0}, {tmp1}",           // tmp0 |= tmp1 (tmp0 = prev(i) < val(i))
    "maskeqz {tmp1}, {val_lo}, {tmp0}",    // tmp1 = if tmp0 == 0 { 0 } else { val_lo }
    "masknez {new_lo}, {prev_lo}, {tmp0}", // new_lo = if tmp0 != 0 { 0 } else { prev_lo }
    "or {new_lo}, {new_lo}, {tmp1}",       // new_lo |= tmp1
    "maskeqz {tmp1}, {val_hi}, {tmp0}",    // tmp1 = if tmp0 == 0 { 0 } else { val_hi }
    "masknez {new_hi}, {prev_hi}, {tmp0}", // new_hi = if tmp0 != 0 { 0 } else { prev_hi }
    "or {new_hi}, {new_hi}, {tmp1}",       // new_hi |= tmp1 (new = if prev < val { val } else { prev })
}
atomic_rmw_ll_sc_3! {
    atomic_umax_scq, [tmp0 = out(reg) _, tmp1 = out(reg) _, tmp2 = out(reg) _,],
    "sltu {tmp0}, {prev_hi}, {val_hi}",    // tmp0 = prev_hi(u) < val_hi(u)
    "sltu {tmp1}, {prev_lo}, {val_lo}",    // tmp1 = prev_lo(u) < val_lo(u)
    "xor {tmp2}, {prev_hi}, {val_hi}",     // tmp2 = prev_hi ^ val_hi
    "maskeqz {tmp0}, {tmp0}, {tmp2}",      // tmp0 = if tmp2 == 0 { 0 } else { tmp0 }
    "masknez {tmp1}, {tmp1}, {tmp2}",      // tmp1 = if tmp2 != 0 { 0 } else { tmp1 }
    "or {tmp0}, {tmp0}, {tmp1}",           // tmp0 |= tmp1 (tmp0 = prev(u) < val(u))
    "maskeqz {tmp1}, {val_lo}, {tmp0}",    // tmp1 = if tmp0 == 0 { 0 } else { val_lo }
    "masknez {new_lo}, {prev_lo}, {tmp0}", // new_lo = if tmp0 != 0 { 0 } else { prev_lo }
    "or {new_lo}, {new_lo}, {tmp1}",       // new_lo |= tmp1
    "maskeqz {tmp1}, {val_hi}, {tmp0}",    // tmp1 = if tmp0 == 0 { 0 } else { val_hi }
    "masknez {new_hi}, {prev_hi}, {tmp0}", // new_hi = if tmp0 != 0 { 0 } else { prev_hi }
    "or {new_hi}, {new_hi}, {tmp1}",       // new_hi |= tmp1 (new = if prev < val { val } else { prev })
}
atomic_rmw_ll_sc_3! {
    atomic_min_scq, [tmp0 = out(reg) _, tmp1 = out(reg) _, tmp2 = out(reg) _,],
    "slt {tmp0}, {prev_hi}, {val_hi}",    // tmp0 = prev_hi(i) < val_hi(i)
    "sltu {tmp1}, {prev_lo}, {val_lo}",   // tmp1 = prev_lo(u) < val_lo(u)
    "xor {tmp2}, {prev_hi}, {val_hi}",    // tmp2 = prev_hi ^ val_hi
    "maskeqz {tmp0}, {tmp0}, {tmp2}",     // tmp0 = if tmp2 == 0 { 0 } else { tmp0 }
    "masknez {tmp1}, {tmp1}, {tmp2}",     // tmp1 = if tmp2 != 0 { 0 } else { tmp1 }
    "or {tmp0}, {tmp0}, {tmp1}",          // tmp0 |= tmp1 (tmp0 = prev(i) < val(i))
    "maskeqz {tmp1}, {prev_lo}, {tmp0}",  // tmp1 = if tmp0 == 0 { 0 } else { prev_lo }
    "masknez {new_lo}, {val_lo}, {tmp0}", // new_lo = if tmp0 != 0 { 0 } else { val_lo }
    "or {new_lo}, {new_lo}, {tmp1}",      // new_lo |= tmp1
    "maskeqz {tmp1}, {prev_hi}, {tmp0}",  // tmp1 = if tmp0 == 0 { 0 } else { prev_hi }
    "masknez {new_hi}, {val_hi}, {tmp0}", // new_hi = if tmp0 != 0 { 0 } else { val_hi }
    "or {new_hi}, {new_hi}, {tmp1}",      // new_hi |= tmp1 (new = if prev < val { prev } else { val })
}
atomic_rmw_ll_sc_3! {
    atomic_umin_scq, [tmp0 = out(reg) _, tmp1 = out(reg) _, tmp2 = out(reg) _,],
    "sltu {tmp0}, {prev_hi}, {val_hi}",   // tmp0 = prev_hi(u) < val_hi(u)
    "sltu {tmp1}, {prev_lo}, {val_lo}",   // tmp1 = prev_lo(u) < val_lo(u)
    "xor {tmp2}, {prev_hi}, {val_hi}",    // tmp2 = prev_hi ^ val_hi
    "maskeqz {tmp0}, {tmp0}, {tmp2}",     // tmp0 = if tmp2 == 0 { 0 } else { tmp0 }
    "masknez {tmp1}, {tmp1}, {tmp2}",     // tmp1 = if tmp2 != 0 { 0 } else { tmp1 }
    "or {tmp0}, {tmp0}, {tmp1}",          // tmp0 |= tmp1 (tmp0 = prev(u) < val(u))
    "maskeqz {tmp1}, {prev_lo}, {tmp0}",  // tmp1 = if tmp0 == 0 { 0 } else { prev_lo }
    "masknez {new_lo}, {val_lo}, {tmp0}", // new_lo = if tmp0 != 0 { 0 } else { val_lo }
    "or {new_lo}, {new_lo}, {tmp1}",      // new_lo |= tmp1
    "maskeqz {tmp1}, {prev_hi}, {tmp0}",  // tmp1 = if tmp0 == 0 { 0 } else { prev_hi }
    "masknez {new_hi}, {val_hi}, {tmp0}", // new_hi = if tmp0 != 0 { 0 } else { val_hi }
    "or {new_hi}, {new_hi}, {tmp1}",      // new_hi |= tmp1 (new = if prev < val { prev } else { val })
}

atomic_rmw_ll_sc_2! {
    atomic_not_scq, [],
    "nor {new_lo}, {prev_lo}, $zero", // new_lo = !prev_lo
    "nor {new_hi}, {prev_hi}, $zero", // new_hi = !prev_hi
}
atomic_rmw_ll_sc_2! {
    atomic_neg_scq, [tmp0 = out(reg) _,],
    "sltu {tmp0}, $zero, {prev_lo}",    // tmp0 = borrow (prev_lo != 0)
    "sub.d {new_lo}, $zero, {prev_lo}", // new_lo = 0 - prev_lo
    "sub.d {new_hi}, $zero, {prev_hi}", // new_hi = 0 - prev_hi
    "sub.d {new_hi}, {new_hi}, {tmp0}", // new_hi -= borrow
}

macro_rules! select_atomic_rmw {
    (
        unsafe fn $name:ident($($arg:tt)*) $(-> $ret_ty:ty)?;
        scq = $scq_fn:ident;
        non_seqcst_fallback = $non_seqcst_fallback_fn:ident;
        seqcst_fallback = $seqcst_fallback_fn:ident;
    ) => {
        // If scq is available at compile-time, we can always use scq_fn.
        #[cfg(any(target_feature = "scq", portable_atomic_target_feature = "scq"))]
        use self::$scq_fn as $name;
        // Otherwise, we need to do run-time detection and can use scq_fn only if scq is available.
        #[cfg(not(any(target_feature = "scq", portable_atomic_target_feature = "scq")))]
        #[inline]
        unsafe fn $name($($arg)*, order: Ordering) $(-> $ret_ty)? {
            fn_alias! {
                // inline(never) is just a hint and also not strictly necessary
                // because we use ifunc helper macro, but used for clarity.
                #[inline(never)]
                unsafe fn($($arg)*) $(-> $ret_ty)?;
                // LL/SC loops need no extra barriers for any ordering, so scq_fn
                // generates the same code for all orderings.
                scq_fn = $scq_fn(Ordering::SeqCst);
            }
            // SAFETY: the caller must uphold the safety contract.
            // we only calls scq_fn if scq is available.
            unsafe {
                match order {
                    Ordering::SeqCst => {
                        ifunc!(unsafe fn($($arg)*) $(-> $ret_ty)? {
                            if detect::detect().scq() {
                                scq_fn
                            } else {
                                fallback::$seqcst_fallback_fn
                            }
                        })
                    }
                    _ => {
                        ifunc!(unsafe fn($($arg)*) $(-> $ret_ty)? {
                            if detect::detect().scq() {
                                scq_fn
                            } else {
                                fallback::$non_seqcst_fallback_fn
                            }
                        })
                    }
                }
            }
        }
    };
}

select_atomic_rmw! {
    unsafe fn atomic_swap(dst: *mut u128, val: u128) -> u128;
    scq = atomic_swap_scq;
    non_seqcst_fallback = atomic_swap_non_seqcst;
    seqcst_fallback = atomic_swap_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_add(dst: *mut u128, val: u128) -> u128;
    scq = atomic_add_scq;
    non_seqcst_fallback = atomic_add_non_seqcst;
    seqcst_fallback = atomic_add_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_sub(dst: *mut u128, val: u128) -> u128;
    scq = atomic_sub_scq;
    non_seqcst_fallback = atomic_sub_non_seqcst;
    seqcst_fallback = atomic_sub_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_and(dst: *mut u128, val: u128) -> u128;
    scq = atomic_and_scq;
    non_seqcst_fallback = atomic_and_non_seqcst;
    seqcst_fallback = atomic_and_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_nand(dst: *mut u128, val: u128) -> u128;
    scq = atomic_nand_scq;
    non_seqcst_fallback = atomic_nand_non_seqcst;
    seqcst_fallback = atomic_nand_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_or(dst: *mut u128, val: u128) -> u128;
    scq = atomic_or_scq;
    non_seqcst_fallback = atomic_or_non_seqcst;
    seqcst_fallback = atomic_or_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_xor(dst: *mut u128, val: u128) -> u128;
    scq = atomic_xor_scq;
    non_seqcst_fallback = atomic_xor_non_seqcst;
    seqcst_fallback = atomic_xor_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_max(dst: *mut u128, val: u128) -> u128;
    scq = atomic_max_scq;
    non_seqcst_fallback = atomic_max_non_seqcst;
    seqcst_fallback = atomic_max_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_umax(dst: *mut u128, val: u128) -> u128;
    scq = atomic_umax_scq;
    non_seqcst_fallback = atomic_umax_non_seqcst;
    seqcst_fallback = atomic_umax_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_min(dst: *mut u128, val: u128) -> u128;
    scq = atomic_min_scq;
    non_seqcst_fallback = atomic_min_non_seqcst;
    seqcst_fallback = atomic_min_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_umin(dst: *mut u128, val: u128) -> u128;
    scq = atomic_umin_scq;
    non_seqcst_fallback = atomic_umin_non_seqcst;
    seqcst_fallback = atomic_umin_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_not(dst: *mut u128) -> u128;
    scq = atomic_not_scq;
    non_seqcst_fallback = atomic_not_non_seqcst;
    seqcst_fallback = atomic_not_seqcst;
}
select_atomic_rmw! {
    unsafe fn atomic_neg(dst: *mut u128) -> u128;
    scq = atomic_neg_scq;
    non_seqcst_fallback = atomic_neg_non_seqcst;
    seqcst_fallback = atomic_neg_seqcst;
}

// Note: this module is only used if lsx is available at compile-time, so 128-bit atomics
// are lock-free if and only if scq is available.
#[inline]
fn is_lock_free() -> bool {
    #[cfg(any(target_feature = "scq", portable_atomic_target_feature = "scq"))]
    {
        // lsx and scq are available at compile-time.
        true
    }
    #[cfg(not(any(target_feature = "scq", portable_atomic_target_feature = "scq")))]
    {
        detect::detect().scq()
    }
}
const IS_ALWAYS_LOCK_FREE: bool =
    cfg!(any(target_feature = "scq", portable_atomic_target_feature = "scq"));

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

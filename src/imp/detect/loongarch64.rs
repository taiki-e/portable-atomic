// SPDX-License-Identifier: Apache-2.0 OR MIT

/*
Run-time CPU feature detection on LoongArch64 by using CPUCFG.

CPUCFG is available in all privilege levels and does not depend on OS support.

On some systems with older firmware, CPUCFG reports SCQ but sc.q is erratic. We check the behavior
of sc.q at run-time and treat SCQ as unavailable on such systems. See sc_q_is_sane for details.

Refs:
- LoongArch Reference Manual Volume 1: Basic Architecture, Section 2.2.10.5 "CPUCFG"
  https://loongson.github.io/LoongArch-Documentation/LoongArch-Vol1-EN.html#_cpucfg
- Linux kernel's definitions of CPUCFG2 bits
  https://github.com/torvalds/linux/blob/v7.1/arch/loongarch/include/asm/loongarch.h
- LLVM's run-time detection of LoongArch features
  https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0/llvm/lib/TargetParser/Host.cpp
*/

include!("common.rs");

// CPUCFG word 2
const CPUCFG2: u32 = 2;
// CPUCFG2 bit 30: SCQ (sc.q)
const CPUCFG2_SCQ: u32 = 30;

#[inline]
fn cpucfg(word: u32) -> u32 {
    let out: u32;
    // SAFETY: CPUCFG is available on all LoongArch CPUs, in all privilege levels.
    // Reading a word that is not defined returns 0.
    unsafe {
        __asm!(
            "cpucfg {out}, {word}",
            word = in(reg) word,
            out = lateout(reg) out,
            options(pure, nomem, nostack, preserves_flags),
        );
    }
    out
}

/// Returns `false` if sc.q is erratic.
///
/// On some Loongson 2K3000/3B6000M systems with older firmware, sc.q may write incorrect data to
/// the upper 64 bits when the lower 64 bits to be written are zero. Newer firmware (e.g., the 202602
/// release from Loongson) resolves this issue.
///
/// This is based on the check in the patch proposed for the Linux kernel. We need to do this
/// ourselves because neither CPUCFG nor HWCAP (on kernels without that patch) reflects this issue.
/// <https://lkml.iu.edu/hypermail/linux/kernel/2604.1/02868.html>
///
/// # Safety
///
/// CPU must support sc.q.
unsafe fn sc_q_is_sane() -> bool {
    #[repr(C, align(16))]
    struct Aligned([u64; 2]);

    // Initialize with a value that differs from the value to be written in both halves, so that
    // we can also detect the case where sc.q leaves the old value.
    let mut mem = Aligned([!0; 2]);
    // SAFETY: the caller must guarantee that CPU supports sc.q, and
    // `mem` is valid for writes and 16-byte aligned.
    unsafe {
        __asm!(
            "2:", // 'retry:
                "ll.d $zero, {ptr}, 0",       // atomic { LLbit = 1 }
                "move {tmp}, $zero",          // tmp = 0
                "sc.q {tmp}, {one}, {ptr}",   // atomic { if LLbit == 1 { *ptr = tmp:one; tmp = 1 } else { tmp = 0 }; LLbit = 0 }
                "beqz {tmp}, 2b",             // if tmp == 0 { jump 'retry }
            ptr = in(reg) mem.0.as_mut_ptr(),
            one = in(reg) 1_u64,
            tmp = out(reg) _,
            options(nostack, preserves_flags),
        );
    }
    mem.0 == [0, 1]
}

#[cold]
#[must_use]
fn _detect(mut info: CpuInfo) -> CpuInfo {
    let cpucfg2 = cpucfg(CPUCFG2);
    // SAFETY: we've checked that CPU supports sc.q.
    if test(cpucfg2, CPUCFG2_SCQ) && unsafe { sc_q_is_sane() } {
        info.set(CpuInfoFlag::scq);
    }
    info
}

#[allow(
    clippy::alloc_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::std_instead_of_core,
    clippy::undocumented_unsafe_blocks,
    clippy::wildcard_imports
)]
#[cfg(test)]
mod tests {
    use super::*;

    // Note: Do not use /proc/cpuinfo here because it is the host's file on QEMU user-mode
    // emulation (which is used in CI).
    #[test]
    #[cfg_attr(portable_atomic_test_detect_false, ignore = "detection disabled")]
    fn test_cpucfg() {
        // std only checks CPUCFG and doesn't care whether sc.q is erratic.
        let scq = std::arch::is_loongarch_feature_detected!("scq") && unsafe { sc_q_is_sane() };
        assert_eq!(scq, detect().scq());
    }
}

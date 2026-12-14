// SPDX-License-Identifier: Apache-2.0 OR MIT

/*
Run-time CPU feature detection on LoongArch64 by using CPUCFG.

CPUCFG is available in all privilege levels and does not depend on OS support.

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

#[cold]
#[must_use]
fn _detect(mut info: CpuInfo) -> CpuInfo {
    let cpucfg2 = cpucfg(CPUCFG2);
    if test(cpucfg2, CPUCFG2_SCQ) {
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
        assert_eq!(std::arch::is_loongarch_feature_detected!("scq"), detect().scq());
    }
}

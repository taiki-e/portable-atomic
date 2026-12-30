// SPDX-License-Identifier: Apache-2.0 OR MIT

// -----------------------------------------------------------------------------
// Lock-free implementations

cfg_core_atomic!({
    // ESP32 and ESP32-S3 have native atomic CAS on internal memory but not on
    // PSRAM. Redirect this module to a wrapper, which exposes the same public API
    // and dispatches each operation based on the address at runtime.
    #[cfg_attr(
        any(portable_atomic_target_cpu = "esp32", portable_atomic_target_cpu = "esp32s3"),
        path = "xtensa.rs"
    )]
    pub(crate) mod core_atomic; // pub(crate) for benchmark
});

// AVR
#[cfg(target_arch = "avr")]
#[cfg(not(feature = "critical-section"))]
mod avr;

// pre-v6 Arm Linux
#[cfg(all(
    target_arch = "arm",
    not(any(miri, portable_atomic_sanitize_thread)),
    any(target_os = "linux", target_os = "android"),
    not(any(target_feature = "v6", portable_atomic_target_feature = "v6")),
))]
pub(crate) mod arm_linux;

// MSP430
#[cfg(target_arch = "msp430")]
pub(crate) mod msp430;

// RISC-V without A-extension
#[cfg(any(test, not(feature = "critical-section")))]
#[cfg_attr(
    portable_atomic_no_cfg_target_has_atomic,
    cfg(any(
        all(test, not(any(miri, portable_atomic_sanitize_thread))),
        portable_atomic_no_atomic_cas,
    ))
)]
#[cfg_attr(
    not(portable_atomic_no_cfg_target_has_atomic),
    cfg(any(
        all(test, not(any(miri, portable_atomic_sanitize_thread))),
        not(target_has_atomic = "ptr"),
    ))
)]
#[cfg(any(target_arch = "riscv32", target_arch = "riscv64"))]
mod riscv;

// s390x-specific optimizations
// Miri and Sanitizer do not support inline assembly.
#[cfg(all(
    target_arch = "s390x",
    not(any(miri, portable_atomic_sanitize_thread)),
    not(portable_atomic_no_asm),
))]
mod s390x;

// x86-specific optimizations
// Miri and Sanitizer do not support inline assembly.
#[cfg(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    not(any(miri, portable_atomic_sanitize_thread)),
    any(not(portable_atomic_no_asm), portable_atomic_unstable_asm),
))]
pub(crate) mod x86;

// 64-bit atomic implementations on 32-bit architectures
#[cfg(any(target_arch = "arm", target_arch = "riscv32"))]
mod atomic64;

// 128-bit atomic implementations on 64-bit architectures
#[cfg(any(
    target_arch = "aarch64",
    target_arch = "arm64ec",
    target_arch = "loongarch64",
    target_arch = "powerpc64",
    target_arch = "riscv64",
    target_arch = "s390x",
    target_arch = "x86_64",
))]
mod atomic128;

// -----------------------------------------------------------------------------
// Lock-based fallback implementations

#[cfg(feature = "fallback")]
#[cfg_attr(
    portable_atomic_no_cfg_target_has_atomic,
    cfg(any(not(portable_atomic_no_atomic_cas), portable_atomic_xtensa_cas))
)]
#[cfg_attr(
    not(portable_atomic_no_cfg_target_has_atomic),
    cfg(any(target_has_atomic = "ptr", portable_atomic_xtensa_cas))
)]
#[cfg_attr(
    not(test),
    cfg(not(any(
        // ---------------
        // Use other ways.
        target_arch = "avr",
        target_arch = "msp430",
        portable_atomic_unsafe_assume_single_core,
        // --------------------
        // Has 128-bit atomics.
        all(
            target_arch = "aarch64",
            not(all(
                any(miri, portable_atomic_sanitize_thread),
                not(portable_atomic_atomic_intrinsics),
            )),
            any(not(portable_atomic_no_asm), portable_atomic_unstable_asm),
        ),
        all(
            target_arch = "arm64ec",
            not(all(
                any(miri, portable_atomic_sanitize_thread),
                not(portable_atomic_atomic_intrinsics),
            )),
            not(portable_atomic_no_asm),
        ),
        all(
            target_arch = "x86_64",
            not(all(
                any(miri, portable_atomic_sanitize_thread),
                portable_atomic_no_cmpxchg16b_intrinsic,
            )),
            any(not(portable_atomic_no_asm), portable_atomic_unstable_asm),
            any(target_feature = "cmpxchg16b", portable_atomic_target_feature = "cmpxchg16b"),
        ),
        all(
            target_arch = "riscv64",
            not(any(miri, portable_atomic_sanitize_thread)),
            any(not(portable_atomic_no_asm), portable_atomic_unstable_asm),
            any(target_feature = "zacas", portable_atomic_target_feature = "zacas"),
        ),
        all(
            target_arch = "loongarch64",
            not(any(miri, portable_atomic_sanitize_thread)),
            not(portable_atomic_no_asm),
            any(target_feature = "lsx", portable_atomic_target_feature = "lsx"),
            any(target_feature = "scq", portable_atomic_target_feature = "scq"),
        ),
        all(
            target_arch = "powerpc64",
            not(all(
                any(miri, portable_atomic_sanitize_thread),
                not(portable_atomic_atomic_intrinsics),
            )),
            not(portable_atomic_no_asm),
            any(
                target_feature = "quadword-atomics",
                portable_atomic_target_feature = "quadword-atomics",
            ),
        ),
        all(
            target_arch = "s390x",
            not(all(
                any(miri, portable_atomic_sanitize_thread),
                not(portable_atomic_atomic_intrinsics),
            )),
            not(portable_atomic_no_asm),
        ),
    ))
))]
mod fallback;

// -----------------------------------------------------------------------------
// Fallback implementation based on disabling interrupts or critical-section

// On AVR, we always use critical section based fallback implementation.
// AVR can be safely assumed to be single-core, so this is sound.
// MSP430 as well.
// See the module-level comments of interrupt module for more.
#[cfg_attr(
    portable_atomic_no_cfg_target_has_atomic,
    cfg(any(
        target_arch = "avr",
        target_arch = "msp430",
        all(
            feature = "critical-section",
            any(test, portable_atomic_no_atomic_cas, portable_atomic_xtensa_cas),
        ),
        portable_atomic_unsafe_assume_single_core,
        portable_atomic_unsafe_assume_privileged,
    ))
)]
#[cfg_attr(
    not(portable_atomic_no_cfg_target_has_atomic),
    cfg(any(
        target_arch = "avr",
        target_arch = "msp430",
        all(
            feature = "critical-section",
            any(test, not(target_has_atomic = "ptr"), portable_atomic_xtensa_cas),
        ),
        portable_atomic_unsafe_assume_single_core,
        portable_atomic_unsafe_assume_privileged,
    ))
)]
#[cfg(any(
    target_arch = "arm",
    target_arch = "avr",
    target_arch = "msp430",
    target_arch = "riscv32",
    target_arch = "riscv64",
    target_arch = "xtensa",
    feature = "critical-section",
))]
mod interrupt;

// -----------------------------------------------------------------------------
// Atomic float implementations

#[cfg(feature = "float")]
pub(crate) mod float;

// -----------------------------------------------------------------------------

// {8,16,32}-bit & ptr-sized atomics
cfg_sel!({
    // has CAS | (has core atomic & !(avr | msp430 | critical section)) => core atomic
    #[cfg_attr(
        portable_atomic_no_cfg_target_has_atomic,
        cfg(not(any(
            target_arch = "avr",
            target_arch = "msp430",
            portable_atomic_no_atomic_load_store,
            all(
                any(
                    target_arch = "riscv32",
                    target_arch = "riscv64",
                    feature = "critical-section",
                    portable_atomic_unsafe_assume_single_core,
                ),
                portable_atomic_no_atomic_cas,
                not(portable_atomic_xtensa_cas),
            ),
        )))
    )]
    #[cfg_attr(
        not(portable_atomic_no_cfg_target_has_atomic),
        cfg(not(any(
            target_arch = "avr",
            target_arch = "msp430",
            portable_atomic_no_atomic_load_store,
            all(
                any(
                    target_arch = "riscv32",
                    target_arch = "riscv64",
                    feature = "critical-section",
                    portable_atomic_unsafe_assume_single_core,
                ),
                not(target_has_atomic = "ptr"),
                not(portable_atomic_xtensa_cas),
            ),
        )))
    )]
    {
        pub(crate) use self::core_atomic::{
            AtomicI8, AtomicI16, AtomicI32, AtomicIsize, AtomicPtr, AtomicU8, AtomicU16, AtomicU32,
            AtomicUsize,
        };
    }
    // no native atomic CAS & (assume single core | critical section) => critical section based fallback
    #[cfg(any(
        target_arch = "avr",
        target_arch = "msp430",
        feature = "critical-section",
        portable_atomic_unsafe_assume_single_core,
    ))]
    {
        pub(crate) use self::interrupt::{
            AtomicI8, AtomicI16, AtomicIsize, AtomicPtr, AtomicU8, AtomicU16, AtomicUsize,
        };
        #[cfg(any(not(target_pointer_width = "16"), feature = "fallback"))]
        pub(crate) use self::interrupt::{AtomicI32, AtomicU32};
    }
    // RISC-V without A-extension & !(assume single core | critical section)
    #[cfg(any(target_arch = "riscv32", target_arch = "riscv64"))]
    {
        pub(crate) use self::riscv::{
            AtomicI8, AtomicI16, AtomicI32, AtomicIsize, AtomicPtr, AtomicU8, AtomicU16, AtomicU32,
            AtomicUsize,
        };
    }
    // Older BPF targets only support 64-bit and pointer-sized loads/stores.
    #[cfg(all(target_arch = "bpf", not(portable_atomic_no_atomic_64)))]
    {
        pub(crate) use self::core_atomic::{AtomicIsize, AtomicPtr, AtomicUsize};
    }
    #[cfg(else)]
    {
        // no atomic
    }
});

// 64-bit atomics
cfg_sel!({
    // has CAS | (has core atomic & !(avr | msp430 | critical section)) => core atomic
    #[cfg_attr(
        portable_atomic_no_cfg_target_has_atomic,
        cfg(all(
            not(any(
                target_arch = "avr",
                target_arch = "msp430",
                portable_atomic_no_atomic_load_store,
                all(
                    any(
                        target_arch = "riscv32",
                        target_arch = "riscv64",
                        feature = "critical-section",
                        portable_atomic_unsafe_assume_single_core,
                    ),
                    portable_atomic_no_atomic_cas,
                )
            )),
            any(
                not(portable_atomic_no_atomic_64),
                not(any(target_pointer_width = "16", target_pointer_width = "32")),
            ),
        ))
    )]
    #[cfg_attr(
        not(portable_atomic_no_cfg_target_has_atomic),
        cfg(all(
            not(any(
                target_arch = "avr",
                target_arch = "msp430",
                portable_atomic_no_atomic_load_store,
                all(
                    any(
                        target_arch = "riscv32",
                        target_arch = "riscv64",
                        feature = "critical-section",
                        portable_atomic_unsafe_assume_single_core,
                    ),
                    not(target_has_atomic = "ptr"),
                )
            )),
            any(
                target_has_atomic = "64",
                not(any(target_pointer_width = "16", target_pointer_width = "32")),
            ),
        ))
    )]
    {
        pub(crate) use self::core_atomic::{AtomicI64, AtomicU64};
    }
    // pre-v6 Arm Linux
    #[cfg(all(
        feature = "fallback",
        target_arch = "arm",
        not(any(miri, portable_atomic_sanitize_thread)),
        any(not(portable_atomic_no_asm), portable_atomic_unstable_asm),
        any(target_os = "linux", target_os = "android"),
        not(any(target_feature = "v6", portable_atomic_target_feature = "v6")),
        not(portable_atomic_no_outline_atomics),
    ))]
    {
        pub(crate) use self::atomic64::arm_linux::{AtomicI64, AtomicU64};
    }
    // riscv32 & (zacas | outline-atomics)
    #[cfg(all(
        target_arch = "riscv32",
        not(any(miri, portable_atomic_sanitize_thread)),
        any(not(portable_atomic_no_asm), portable_atomic_unstable_asm),
        any(
            target_feature = "zacas",
            portable_atomic_target_feature = "zacas",
            all(
                feature = "fallback",
                not(portable_atomic_no_outline_atomics),
                any(target_os = "linux", target_os = "android"),
            ),
        ),
    ))]
    {
        pub(crate) use self::atomic64::riscv32::{AtomicI64, AtomicU64};
    }
    // no native atomic CAS & (assume single core | critical section) => critical section based fallback
    #[cfg_attr(
        portable_atomic_no_cfg_target_has_atomic,
        cfg(any(
            target_arch = "avr",
            target_arch = "msp430",
            all(
                feature = "critical-section",
                portable_atomic_no_atomic_cas,
                not(portable_atomic_xtensa_cas),
            ),
            portable_atomic_unsafe_assume_single_core,
        ))
    )]
    #[cfg_attr(
        not(portable_atomic_no_cfg_target_has_atomic),
        cfg(any(
            target_arch = "avr",
            target_arch = "msp430",
            all(
                feature = "critical-section",
                not(target_has_atomic = "ptr"),
                not(portable_atomic_xtensa_cas),
            ),
            portable_atomic_unsafe_assume_single_core,
        ))
    )]
    {
        #[cfg(any(
            not(any(target_pointer_width = "16", target_pointer_width = "32")),
            feature = "fallback",
        ))]
        pub(crate) use self::interrupt::{AtomicI64, AtomicU64};
    }
    // no core 64-bit atomic & has CAS => use lock-base fallback
    #[cfg_attr(
        portable_atomic_no_cfg_target_has_atomic,
        cfg(all(
            feature = "fallback",
            any(not(portable_atomic_no_atomic_cas), portable_atomic_xtensa_cas),
        ))
    )]
    #[cfg_attr(
        not(portable_atomic_no_cfg_target_has_atomic),
        cfg(all(
            feature = "fallback",
            any(target_has_atomic = "ptr", portable_atomic_xtensa_cas),
        ))
    )]
    {
        pub(crate) use self::fallback::{AtomicI64, AtomicU64};
    }
    // RISC-V without A-extension & !(assume single core | critical section)
    #[cfg(target_arch = "riscv64")]
    {
        pub(crate) use self::riscv::{AtomicI64, AtomicU64};
    }
    // Older BPF targets only support 64-bit and pointer-sized loads/stores.
    #[cfg(all(target_arch = "bpf", not(portable_atomic_no_atomic_64)))]
    {
        pub(crate) use self::core_atomic::{AtomicI64, AtomicU64};
    }
    #[cfg(else)]
    {
        // no atomic
    }
});

// 128-bit atomics
cfg_sel!({
    // AArch64
    #[cfg(any(
        all(
            target_arch = "aarch64",
            not(all(
                any(miri, portable_atomic_sanitize_thread),
                not(portable_atomic_atomic_intrinsics),
            )),
            any(not(portable_atomic_no_asm), portable_atomic_unstable_asm),
        ),
        all(
            target_arch = "arm64ec",
            not(all(
                any(miri, portable_atomic_sanitize_thread),
                not(portable_atomic_atomic_intrinsics),
            )),
            not(portable_atomic_no_asm),
        ),
    ))]
    {
        pub(crate) use self::atomic128::aarch64::{AtomicI128, AtomicU128};
    }
    // x86_64 & (cmpxchg16b | outline-atomics)
    #[cfg(all(
        target_arch = "x86_64",
        not(all(
            any(miri, portable_atomic_sanitize_thread),
            portable_atomic_no_cmpxchg16b_intrinsic,
        )),
        any(not(portable_atomic_no_asm), portable_atomic_unstable_asm),
        any(
            target_feature = "cmpxchg16b",
            portable_atomic_target_feature = "cmpxchg16b",
            all(
                feature = "fallback",
                not(portable_atomic_no_outline_atomics),
                not(any(target_env = "sgx", miri)),
            ),
        ),
    ))]
    {
        pub(crate) use self::atomic128::x86_64::{AtomicI128, AtomicU128};
    }
    // riscv64 & (zacas | outline-atomics)
    #[cfg(all(
        target_arch = "riscv64",
        not(any(miri, portable_atomic_sanitize_thread)),
        any(not(portable_atomic_no_asm), portable_atomic_unstable_asm),
        any(
            target_feature = "zacas",
            portable_atomic_target_feature = "zacas",
            all(
                feature = "fallback",
                not(portable_atomic_no_outline_atomics),
                any(target_os = "linux", target_os = "android"),
            ),
        ),
    ))]
    {
        pub(crate) use self::atomic128::riscv64::{AtomicI128, AtomicU128};
    }
    // loongarch64 & (scq | outline-atomics)
    #[cfg(all(
        target_arch = "loongarch64",
        not(any(miri, portable_atomic_sanitize_thread)),
        not(portable_atomic_no_asm),
        any(target_feature = "lsx", portable_atomic_target_feature = "lsx"),
        any(
            target_feature = "scq",
            portable_atomic_target_feature = "scq",
            all(
                feature = "fallback",
                not(portable_atomic_no_outline_atomics),
                not(portable_atomic_pre_llvm_20), // sc.q requires LLVM 20+ assembler
            ),
        ),
    ))]
    {
        pub(crate) use self::atomic128::loongarch64::{AtomicI128, AtomicU128};
    }
    // powerpc64 & (pwr8 | outline-atomics)
    #[cfg(all(
        target_arch = "powerpc64",
        not(all(
            any(miri, portable_atomic_sanitize_thread),
            not(portable_atomic_atomic_intrinsics),
        )),
        not(portable_atomic_no_asm),
        any(
            target_feature = "quadword-atomics",
            portable_atomic_target_feature = "quadword-atomics",
            all(
                feature = "fallback",
                not(portable_atomic_no_outline_atomics),
                any(
                    all(
                        target_os = "linux",
                        any(
                            target_env = "gnu",
                            target_env = "musl",
                            target_env = "ohos",
                            target_env = "uclibc",
                            portable_atomic_outline_atomics,
                        ),
                    ),
                    target_os = "android",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    all(
                        target_os = "aix",
                        not(portable_atomic_pre_llvm_20),
                        portable_atomic_outline_atomics,
                    ), // TODO(aix): currently disabled by default
                ),
                not(any(miri, portable_atomic_sanitize_thread)),
            ),
        ),
    ))]
    {
        pub(crate) use self::atomic128::powerpc64::{AtomicI128, AtomicU128};
    }
    // s390x
    #[cfg(all(
        target_arch = "s390x",
        not(all(
            any(miri, portable_atomic_sanitize_thread),
            not(portable_atomic_atomic_intrinsics),
        )),
        not(portable_atomic_no_asm),
    ))]
    {
        pub(crate) use self::atomic128::s390x::{AtomicI128, AtomicU128};
    }
    // no native atomic CAS & (assume single core | critical section) => critical section based fallback
    #[cfg_attr(
        portable_atomic_no_cfg_target_has_atomic,
        cfg(any(
            target_arch = "avr",
            target_arch = "msp430",
            all(
                feature = "critical-section",
                portable_atomic_no_atomic_cas,
                not(portable_atomic_xtensa_cas),
            ),
            portable_atomic_unsafe_assume_single_core,
        ))
    )]
    #[cfg_attr(
        not(portable_atomic_no_cfg_target_has_atomic),
        cfg(any(
            target_arch = "avr",
            target_arch = "msp430",
            all(
                feature = "critical-section",
                not(target_has_atomic = "ptr"),
                not(portable_atomic_xtensa_cas),
            ),
            portable_atomic_unsafe_assume_single_core,
        ))
    )]
    {
        #[cfg(feature = "fallback")]
        pub(crate) use self::interrupt::{AtomicI128, AtomicU128};
    }
    // no core 128-bit atomic & has CAS => use lock-base fallback
    #[cfg_attr(
        portable_atomic_no_cfg_target_has_atomic,
        cfg(all(
            feature = "fallback",
            any(not(portable_atomic_no_atomic_cas), portable_atomic_xtensa_cas),
        ))
    )]
    #[cfg_attr(
        not(portable_atomic_no_cfg_target_has_atomic),
        cfg(all(
            feature = "fallback",
            any(target_has_atomic = "ptr", portable_atomic_xtensa_cas),
        ))
    )]
    {
        pub(crate) use self::fallback::{AtomicI128, AtomicU128};
    }
    #[cfg(else)]
    {
        // no atomic
    }
});

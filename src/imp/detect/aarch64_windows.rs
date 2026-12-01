// SPDX-License-Identifier: Apache-2.0 OR MIT

/*
Run-time CPU feature detection on AArch64 Windows by using IsProcessorFeaturePresent.

Run-time detection of FEAT_LSE on Windows by is_aarch64_feature_detected is supported on Rust 1.70+.
https://github.com/rust-lang/stdarch/pull/1373
Run-time detection of FEAT_LSE2 on Windows by is_aarch64_feature_detected is supported on Rust 1.97+.
https://github.com/rust-lang/rust/pull/155856

Refs: https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-isprocessorfeaturepresent
*/

include!("common.rs");

// windows-sys requires Rust 1.85
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
mod ffi {
    sys_type!({
        pub(crate) type DWORD = u32;
        pub(crate) type BOOL = i32;
    });

    sys_const!({
        pub(crate) const FALSE: BOOL = 0;

        // Defined in winnt.h of Windows SDK.
        pub(crate) const PF_ARM_V81_ATOMIC_INSTRUCTIONS_AVAILABLE: DWORD = 34;
        #[cfg(test)]
        pub(crate) const PF_ARM_V83_LRCPC_INSTRUCTIONS_AVAILABLE: DWORD = 45;
        pub(crate) const PF_ARM_LSE2_AVAILABLE: DWORD = 62;
    });

    sys_fn!({
        extern "system" {
            // https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-isprocessorfeaturepresent
            pub(crate) fn IsProcessorFeaturePresent(ProcessorFeature: DWORD) -> BOOL;
        }
    });
}

#[cold]
#[must_use]
fn _detect(mut info: CpuInfo) -> CpuInfo {
    macro_rules! check {
        ($flag:ident, $bit:ident) => {
            // SAFETY: calling IsProcessorFeaturePresent is safe, and FALSE is also
            // returned if the HAL does not support detection of the specified feature.
            if unsafe { ffi::IsProcessorFeaturePresent(ffi::$bit) != ffi::FALSE } {
                info.set(CpuInfoFlag::$flag);
            }
        };
    }
    check!(lse, PF_ARM_V81_ATOMIC_INSTRUCTIONS_AVAILABLE);
    check!(lse2, PF_ARM_LSE2_AVAILABLE);
    #[cfg(test)]
    check!(rcpc, PF_ARM_V83_LRCPC_INSTRUCTIONS_AVAILABLE);
    info
}

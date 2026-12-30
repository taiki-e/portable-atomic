// SPDX-License-Identifier: Apache-2.0 OR MIT

// The rustc-cfg emitted by the build script are *not* public API.

#![allow(clippy::match_same_arms)] // https://github.com/rust-lang/rust-clippy/issues/12044

#[path = "src/gen/build.rs"]
mod generated;
#[path = "src/build/rustflags.rs"]
mod rustflags;
#[path = "src/build/version.rs"]
mod version;

use std::{env, str};

use self::{
    rustflags::{Rustflags, strip_prefix, strip_suffix},
    version::{Version, rustc_version},
};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(feature = "unsafe-assume-single-core")]
    println!("cargo:rustc-cfg=portable_atomic_unsafe_assume_single_core");
    #[cfg(feature = "unsafe-assume-privileged")]
    println!("cargo:rustc-cfg=portable_atomic_unsafe_assume_privileged");
    #[cfg(feature = "s-mode")]
    println!("cargo:rustc-cfg=portable_atomic_s_mode");
    #[cfg(feature = "force-amo")]
    println!("cargo:rustc-cfg=portable_atomic_force_amo");
    #[cfg(feature = "disable-fiq")]
    println!("cargo:rustc-cfg=portable_atomic_disable_fiq");

    let target = &*env::var("TARGET").expect("TARGET not set");
    let target_arch = &*env::var("CARGO_CFG_TARGET_ARCH").expect("CARGO_CFG_TARGET_ARCH not set");
    let target_os = &*env::var("CARGO_CFG_TARGET_OS").expect("CARGO_CFG_TARGET_OS not set");
    let rustflags = env::var_os("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    let rustflags = rustflags.to_string_lossy();
    let cargo_unstable_allow_features = env::var("CARGO_UNSTABLE_ALLOW_FEATURES").ok();
    let rustflags = Rustflags::new(&rustflags, cargo_unstable_allow_features.as_ref());

    let (version, version_pass) = match rustc_version() {
        Some(version) => (version, true),
        None => {
            if env::var_os("PORTABLE_ATOMIC_DENY_WARNINGS").is_some() {
                panic!("unable to determine rustc version")
            }
            println!(
                "cargo:warning={}: unable to determine rustc version; assuming latest stable rustc (1.{})",
                env!("CARGO_PKG_NAME"),
                Version::LATEST.minor
            );
            (Version::LATEST, false)
        }
    };

    if version.minor >= 80 {
        println!(
            r#"cargo:rustc-check-cfg=cfg(target_feature,values("lsfe","fast-serialization","load-store-on-cond","distinct-ops","interlocked-access1","interlocked-access2","scq"))"#
        );

        // Custom cfgs set by build script. Not public API.
        // grep -F 'cargo:rustc-cfg=' build.rs | grep -Ev '^ *//' | sed -E 's/^.*cargo:rustc-cfg=//; s/(=\\)?".*$//' | LC_ALL=C sort -u | tr '\n' ',' | sed -E 's/,$/\n/'
        println!(
            "cargo:rustc-check-cfg=cfg(portable_atomic_atomic_intrinsics,portable_atomic_disable_fiq,portable_atomic_force_amo,portable_atomic_intrinsics_load_ordering,portable_atomic_intrinsics_ordering,portable_atomic_intrinsics_ptr,portable_atomic_intrinsics_volatile,portable_atomic_ll_sc_rmw,portable_atomic_llvm_16_or_later,portable_atomic_llvm_17_or_later,portable_atomic_no_asm,portable_atomic_no_asm_maybe_uninit,portable_atomic_no_asm_syscall,portable_atomic_no_atomic_64,portable_atomic_no_atomic_cas,portable_atomic_no_atomic_load_store,portable_atomic_no_atomic_min_max,portable_atomic_no_cfg_target_has_atomic,portable_atomic_no_cmpxchg16b_intrinsic,portable_atomic_no_cmpxchg16b_target_feature,portable_atomic_no_const_mut_refs,portable_atomic_no_const_raw_ptr_deref,portable_atomic_no_const_transmute,portable_atomic_no_core_unwind_safe,portable_atomic_no_diagnostic_namespace,portable_atomic_no_ffi_safe_i128,portable_atomic_no_outline_atomics,portable_atomic_no_reg_addr,portable_atomic_no_strict_provenance,portable_atomic_no_strict_provenance_atomic_ptr,portable_atomic_no_stronger_failure_ordering,portable_atomic_no_target_abi,portable_atomic_no_track_caller,portable_atomic_no_unsafe_op_in_unsafe_fn,portable_atomic_old_miri,portable_atomic_pre_llvm_16,portable_atomic_pre_llvm_18,portable_atomic_pre_llvm_20,portable_atomic_purecap,portable_atomic_s_mode,portable_atomic_sanitize_thread,portable_atomic_target_cpu,portable_atomic_target_feature,portable_atomic_unsafe_assume_privileged,portable_atomic_unsafe_assume_single_core,portable_atomic_unstable_asm,portable_atomic_unstable_asm_experimental_arch,portable_atomic_unstable_cfg_target_has_atomic,portable_atomic_unstable_isa_attribute,portable_atomic_xtensa_cas)"
        );
        // TODO: handle multi-line emit_target_feature_fallback
        // grep -F 'emit_target_feature_fallback("' build.rs | grep -Ev '^ *//' | sed -E 's/^.*emit_target_feature_fallback\(//; s/",.*$/"/' | LC_ALL=C sort -u | tr '\n' ',' | sed -E 's/,$/\n/'
        println!(
            r#"cargo:rustc-check-cfg=cfg(portable_atomic_target_feature,values("cmpxchg16b","distinct-ops","fast-serialization","interlocked-access1","interlocked-access2","lam-bh","lamcas","load-store-on-cond","lse","lse128","lse2","lsfe","lsx","mclass","miscellaneous-extensions-3","quadword-atomics","rcpc3","rmw","scq","v6","v7","zaamo","zabha","zacas"))"#
        );
        println!(
            r#"cargo:rustc-check-cfg=cfg(portable_atomic_target_cpu,values("esp32","esp32s3"))"#
        );
    }

    // https://github.com/rust-lang/rust/pull/123745 (includes https://github.com/rust-lang/cargo/pull/13560) merged in Rust 1.79 (nightly-2024-04-11).
    if !version.probe(79, 2024, 4, 10) {
        // HACK: If --target is specified, rustflags is not applied to the build
        // script itself, so the build script will not be recompiled when rustflags
        // is changed. That in itself is not a problem, but the old Cargo does
        // not rerun the build script as well, which can be problematic.
        // https://github.com/rust-lang/cargo/issues/13003
        // This problem has been fixed in 1.79 so only older versions need a workaround.
        println!("cargo:rerun-if-env-changed=CARGO_ENCODED_RUSTFLAGS");
        println!("cargo:rerun-if-env-changed=RUSTFLAGS");
        println!("cargo:rerun-if-env-changed=CARGO_BUILD_RUSTFLAGS");
        let mut target_upper = target.replace(|c: char| c == '-' || c == '.', "_");
        target_upper.make_ascii_uppercase();
        println!("cargo:rerun-if-env-changed=CARGO_TARGET_{}_RUSTFLAGS", target_upper);
    }

    // Note that cfgs are `no_`*, not `has_*`. This allows treating as the latest
    // stable rustc is used when the build script doesn't run. This is useful
    // for non-cargo build systems that don't run the build script.

    // atomic_min_max stabilized in Rust 1.45 (nightly-2020-05-30): https://github.com/rust-lang/rust/pull/72324
    if !version.probe(45, 2020, 5, 29) {
        println!("cargo:rustc-cfg=portable_atomic_no_atomic_min_max");
    }
    // track_caller stabilized in Rust 1.46 (nightly-2020-07-02): https://github.com/rust-lang/rust/pull/72445
    if !version.probe(46, 2020, 7, 1) {
        println!("cargo:rustc-cfg=portable_atomic_no_track_caller");
    }
    // unsafe_op_in_unsafe_fn stabilized in Rust 1.52 (nightly-2021-03-11): https://github.com/rust-lang/rust/pull/79208
    if !version.probe(52, 2021, 3, 10) {
        println!("cargo:rustc-cfg=portable_atomic_no_unsafe_op_in_unsafe_fn");
    }
    // const_transmute stabilized in Rust 1.56 (nightly-2021-07-29): https://github.com/rust-lang/rust/pull/85769
    if !version.probe(56, 2021, 7, 28) {
        println!("cargo:rustc-cfg=portable_atomic_no_const_transmute");
    }
    // https://github.com/rust-lang/rust/pull/84662 merged in Rust 1.56 (nightly-2021-08-02).
    if !version.probe(56, 2021, 8, 1) {
        println!("cargo:rustc-cfg=portable_atomic_no_core_unwind_safe");
    }
    // const_raw_ptr_deref stabilized in Rust 1.58 (nightly-2021-11-15): https://github.com/rust-lang/rust/pull/89551
    if !version.probe(58, 2021, 11, 14) {
        println!("cargo:rustc-cfg=portable_atomic_no_const_raw_ptr_deref");
    }
    // https://github.com/rust-lang/rust/pull/98383 merged in Rust 1.64 (nightly-2022-07-19).
    if !version.probe(64, 2022, 7, 18) {
        println!("cargo:rustc-cfg=portable_atomic_no_stronger_failure_ordering");
    }
    // https://github.com/rust-lang/rust/pull/114790 merged in nightly-2023-08-24
    if !version.probe(74, 2023, 8, 23) {
        println!("cargo:rustc-cfg=portable_atomic_no_asm_maybe_uninit");
    }
    // #[cfg(target_abi)] stabilized in Rust 1.78 (nightly-2024-02-26): https://github.com/rust-lang/rust/pull/119590
    if !version.probe(78, 2024, 2, 25) {
        println!("cargo:rustc-cfg=portable_atomic_no_target_abi");
        if target_arch == "aarch64"
            && (env::var("CARGO_CFG_TARGET_ABI")
                .unwrap_or_default()
                .split(',')
                .any(|abi| abi == "purecap")
                || target.ends_with("-purecap"))
        {
            println!("cargo:rustc-cfg=portable_atomic_purecap");
        }
    }
    // #[diagnostic] stabilized in Rust 1.78 (nightly-2024-03-09): https://github.com/rust-lang/rust/pull/119888
    if !version.probe(78, 2024, 3, 8) {
        println!("cargo:rustc-cfg=portable_atomic_no_diagnostic_namespace");
    }
    // const_mut_refs/const_refs_to_cell stabilized in Rust 1.83 (nightly-2024-09-16): https://github.com/rust-lang/rust/pull/129195
    if !version.probe(83, 2024, 9, 15) {
        println!("cargo:rustc-cfg=portable_atomic_no_const_mut_refs");
    }
    // strict_provenance/exposed_provenance APIs stabilized in Rust 1.84 (nightly-2024-10-22): https://github.com/rust-lang/rust/pull/130350
    if !version.probe(84, 2024, 10, 21) {
        println!("cargo:rustc-cfg=portable_atomic_no_strict_provenance");
    }
    // For test.
    // https://github.com/rust-lang/rust/pull/137306
    if version.minor < 89 {
        println!("cargo:rustc-cfg=portable_atomic_no_ffi_safe_i128");
    }
    // strict_provenance_atomic_ptr stabilized in Rust 1.91 (nightly-2024-10-22): https://github.com/rust-lang/rust/pull/145467
    if !version.probe(91, 2025, 8, 30) {
        println!("cargo:rustc-cfg=portable_atomic_no_strict_provenance_atomic_ptr");
    }

    if version.nightly {
        // For Miri and ThreadSanitizer. (aarch64, arm64ec, s390x, powerpc64)
        // https://github.com/rust-lang/rust/pull/97423 merged in Rust 1.64 (nightly-2022-06-30).
        if version.probe(64, 2022, 6, 29)
            && (target_arch != "powerpc64" || version.llvm >= 15)
            && rustflags.is_allowed_feature("core_intrinsics")
        {
            println!("cargo:rustc-cfg=portable_atomic_atomic_intrinsics");
            // Loads take a const ordering since
            // https://github.com/rust-lang/rust/pull/141507 merged in Rust 1.89 (nightly-2025-05-31).
            if version.probe(89, 2025, 5, 30) {
                println!("cargo:rustc-cfg=portable_atomic_intrinsics_load_ordering");
            }
            // Other operations take a const ordering since
            // https://github.com/rust-lang/rust/pull/141700 merged in Rust 1.89 (nightly-2025-06-09).
            if version.probe(89, 2025, 6, 8) {
                println!("cargo:rustc-cfg=portable_atomic_intrinsics_ordering");
            }
            // Pointer arithmetic and bitwise operations take a second type parameter since
            // https://github.com/rust-lang/rust/pull/144192 merged in Rust 1.91 (nightly-2025-08-10).
            if version.probe(91, 2025, 8, 9) {
                println!("cargo:rustc-cfg=portable_atomic_intrinsics_ptr");
            }
            // Loads and stores take an additional VOLATILE const parameter since
            // https://github.com/rust-lang/rust/pull/160058 merged in Rust 1.100 (nightly-2026-08-18).
            if version.probe(100, 2026, 8, 17) {
                println!("cargo:rustc-cfg=portable_atomic_intrinsics_volatile");
            }
        }
        // https://github.com/rust-lang/rust/pull/128778 merged in Rust 1.83 (nightly-2024-09-29).
        if !version.probe(83, 2024, 9, 28) {
            println!("cargo:rustc-cfg=portable_atomic_old_miri");
        }
    }

    // asm! on AArch64, Arm, RISC-V, x86, and x86_64 stabilized in Rust 1.59 (nightly-2021-12-16): https://github.com/rust-lang/rust/pull/91728
    let no_asm = !version.probe(59, 2021, 12, 15);
    if no_asm {
        if version.nightly
            && version.probe(46, 2020, 6, 20)
            && ((target_arch != "x86" && target_arch != "x86_64") || version.llvm >= 10)
            && rustflags.is_allowed_feature("asm")
        {
            // This feature was added in Rust 1.45 (nightly-2020-05-20), but
            // concat! in asm! requires Rust 1.46 (nightly-2020-06-21).
            // x86 intel syntax requires LLVM 10 (since Rust 1.53, the minimum
            // external LLVM version is 10+: https://github.com/rust-lang/rust/pull/83387).
            // The part of this feature we use has not been changed since nightly-2020-06-21
            // until it was stabilized, so it can safely be enabled in nightly for that period.
            println!("cargo:rustc-cfg=portable_atomic_unstable_asm");
            if (target_arch == "aarch64"/* test-only: || target_arch == "arm" */)
                && (!rustflags.is_allowed_feature("global_asm") || !version.probe(54, 2021, 5, 19))
            {
                // weakref macro needs global_asm! and extended_key_value_attributes
                // (stabilized in 1.54 (nightly-2021-05-20): https://github.com/rust-lang/rust/pull/83366).
                println!("cargo:rustc-cfg=portable_atomic_no_outline_atomics");
            }
            if (target_arch == "riscv32" || target_arch == "riscv64")
                && !version.probe(56, 2021, 8, 15)
            {
                // Clobbering vector status needed for asm syscall require Rust 1.56 (nightly-2021-08-16): https://github.com/rust-lang/rust/pull/87581
                println!("cargo:rustc-cfg=portable_atomic_no_asm_syscall");
            }
        }
        println!("cargo:rustc-cfg=portable_atomic_no_asm");
    } else {
        match target_arch {
            "arm64ec" | "s390x" => {
                // asm! on Arm64EC and s390x stabilized in Rust 1.84 (nightly-2024-11-11): https://github.com/rust-lang/rust/pull/131781, https://github.com/rust-lang/rust/pull/131258
                if !version.probe(84, 2024, 11, 10) {
                    if version.nightly
                        && (target_arch != "s390x" || version.probe(71, 2023, 5, 8))
                        && rustflags.is_allowed_feature("asm_experimental_arch")
                    {
                        // https://github.com/rust-lang/rust/pull/111331 merged in Rust 1.71 (nightly-2023-05-09).
                        // The part of this feature we use has not been changed since nightly-2023-05-09
                        // until it was stabilized, so it can safely be enabled in nightly for that period.
                        println!("cargo:rustc-cfg=portable_atomic_unstable_asm_experimental_arch");
                    } else {
                        println!("cargo:rustc-cfg=portable_atomic_no_asm");
                    }
                }
            }
            "powerpc64" => {
                // asm! on PowerPC stabilized in Rust 1.95 (nightly-2026-01-28): https://github.com/rust-lang/rust/pull/147996
                if !version.probe(95, 2026, 1, 27) {
                    if version.nightly
                        && version.probe(60, 2022, 2, 12)
                        && rustflags.is_allowed_feature("asm_experimental_arch")
                    {
                        // https://github.com/rust-lang/rust/pull/93868 merged in Rust 1.60 (nightly-2022-02-13).
                        // The part of this feature we use has not been changed since nightly-2022-02-13
                        // until it was stabilized, so it can safely be enabled in nightly for that period.
                        println!("cargo:rustc-cfg=portable_atomic_unstable_asm_experimental_arch");
                    } else {
                        println!("cargo:rustc-cfg=portable_atomic_no_asm");
                    }
                    if !version.probe(92, 2025, 9, 22) {
                        // Clobbering ctr register needed for asm syscall require Rust 1.92 (nightly-2025-09-23): https://github.com/rust-lang/rust/pull/146831
                        // Note: code referring this cfg is currently used only for testing.
                        println!("cargo:rustc-cfg=portable_atomic_no_asm_syscall");
                    }
                }
            }
            _ => {}
        }
    }

    // cfg(target_has_atomic) stabilized in Rust 1.60 (nightly-2022-02-11): https://github.com/rust-lang/rust/pull/93824
    if !version.probe(60, 2022, 2, 10) {
        if version.nightly
            && version.probe(40, 2019, 10, 13)
            && rustflags.is_allowed_feature("cfg_target_has_atomic")
        {
            // The part of this feature we use has not been changed since nightly-2019-10-14
            // until it was stabilized, so it can safely be enabled in nightly for that period.
            println!("cargo:rustc-cfg=portable_atomic_unstable_cfg_target_has_atomic");
        } else {
            println!("cargo:rustc-cfg=portable_atomic_no_cfg_target_has_atomic");
            let target = &*convert_custom_linux_target(target);
            if generated::NO_ATOMIC_CAS.contains(&target) {
                println!("cargo:rustc-cfg=portable_atomic_no_atomic_cas");
            }
            if generated::NO_ATOMIC_64.contains(&target) {
                println!("cargo:rustc-cfg=portable_atomic_no_atomic_64");
            } else {
                // Otherwise, assuming `"max-atomic-width" == 64` or `"max-atomic-width" == 128`.
            }
        }
    }
    if target_arch == "bpf" {
        // BPF used to support only 64-bit and pointer-sized atomic loads/stores.
        // Newer rustc supports 8 to 64 bits on v4 and none on earlier CPUs.
        let widths = env::var("CARGO_CFG_TARGET_HAS_ATOMIC_LOAD_STORE").unwrap_or_default();
        if !widths.split(',').any(|width| width == "8") {
            println!("cargo:rustc-cfg=portable_atomic_no_atomic_load_store");
        }
        if !widths.split(',').any(|width| width == "64") {
            println!("cargo:rustc-cfg=portable_atomic_no_atomic_64");
        }
    } else if generated::NO_ATOMIC.contains(&target) {
        // We don't need to use convert_custom_linux_target here because all linux targets have atomics.
        println!("cargo:rustc-cfg=portable_atomic_no_atomic_load_store");
    }

    if version.llvm < 20 {
        println!("cargo:rustc-cfg=portable_atomic_pre_llvm_20");
        if version.llvm < 18 {
            println!("cargo:rustc-cfg=portable_atomic_pre_llvm_18");
            if version.llvm < 16 {
                println!("cargo:rustc-cfg=portable_atomic_pre_llvm_16");
            }
        }
    }
    if version_pass && version.llvm >= 16 {
        println!("cargo:rustc-cfg=portable_atomic_llvm_16_or_later");
        if version.llvm >= 17 {
            println!("cargo:rustc-cfg=portable_atomic_llvm_17_or_later");
        }
    }

    // `cfg(sanitize = "..")` is not stabilized.
    // x86_64-unknown-linux-gnutsan is available on stable since Rust 1.96: https://github.com/rust-lang/rust/pull/152757
    let sanitize = env::var("CARGO_CFG_SANITIZE").unwrap_or_default();
    if sanitize.contains("thread") || target == "x86_64-unknown-linux-gnutsan" {
        // Most kinds of sanitizers are not compatible with asm
        // (https://github.com/google/sanitizers/issues/192),
        // but it seems that ThreadSanitizer is the only one that can cause
        // false positives in our code.
        println!("cargo:rustc-cfg=portable_atomic_sanitize_thread");
        // ThreadSanitizer does not instrument atomic min/max.
        // https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0/llvm/lib/Transforms/Instrumentation/ThreadSanitizer.cpp#L288-L307
        println!("cargo:rustc-cfg=portable_atomic_no_atomic_min_max");
    }

    match target_arch {
        "x86_64" => {
            // cmpxchg16b_target_feature stabilized in Rust 1.69 (nightly-2023-03-01): https://github.com/rust-lang/rust/pull/106774
            if !version.probe(69, 2023, 2, 28) {
                println!("cargo:rustc-cfg=portable_atomic_no_cmpxchg16b_target_feature");
            }
            // For Miri and ThreadSanitizer.
            // https://github.com/rust-lang/rust/pull/109359 (includes https://github.com/rust-lang/stdarch/pull/1358) merged in Rust 1.70 (nightly-2023-03-24).
            if version.nightly && !version.probe(70, 2023, 3, 23) {
                println!("cargo:rustc-cfg=portable_atomic_no_cmpxchg16b_intrinsic");
            }

            // cmpxchg16b_target_feature stabilized in Rust 1.69.
            if needs_target_feature_fallback(&version, Some(69)) {
                // x86_64 Apple targets always support CMPXCHG16B:
                // https://github.com/rust-lang/rust/blob/1.68.0/compiler/rustc_target/src/spec/x86_64_apple_darwin.rs#L8
                // https://github.com/rust-lang/rust/blob/1.68.0/compiler/rustc_target/src/spec/apple_base.rs#L69-L70
                // (Windows (except Windows 7, since Rust 1.78) and Fuchsia (since Rust 1.87) targets
                // also enable CMPXCHG16B, but this branch is only used on pre-1.69 that
                // cmpxchg16b_target_feature is unstable.)
                // Script to get builtin targets that support CMPXCHG16B by default:
                // $ (for target in $(rustc -Z unstable-options --print all-target-specs-json | jq -r '. | to_entries[] | if .value.arch == "x86_64" then .key else empty end'); do rustc --print cfg --target "${target}" | grep -Fq '"cmpxchg16b"' && printf '%s\n' "${target}"; done)
                let is_apple = env::var("CARGO_CFG_TARGET_VENDOR").unwrap_or_default() == "apple";
                let mut cmpxchg16b = is_apple;
                // LLVM recognizes this also as cx16 target feature: https://godbolt.org/z/KM3jz616j
                // However, it is unlikely that rustc will support that name, so we ignore it.
                // TODO: Handles cases where a specific target cpu
                // implicitly enables target feature.
                for &(enabled, name) in &rustflags.target_feature {
                    // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/target_features.rs#L427
                    match name {
                        b"cmpxchg16b" => cmpxchg16b = enabled,
                        _ => {}
                    }
                }
                emit_target_feature_fallback("cmpxchg16b", cmpxchg16b);
            }
        }
        "aarch64" | "arm64ec" => {
            // FEAT_LSE2 doesn't imply FEAT_LSE. FEAT_LSE128 implies FEAT_LSE but not FEAT_LSE2.
            // AArch64 macOS always supports FEAT_LSE and FEAT_LSE2 because M1 is Armv8.4 with all features of Armv8.5 except FEAT_BTI:
            // https://github.com/llvm/llvm-project/blob/llvmorg-22.1.0-rc1/llvm/lib/Target/AArch64/AArch64Processors.td#L1558
            // https://github.com/llvm/llvm-project/blob/llvmorg-22.1.0-rc1/llvm/lib/Target/AArch64/AArch64Processors.td#L1180
            // Script to get builtin targets that support FEAT_LSE/FEAT_LSE2 by default:
            // $ (for target in $(rustc -Z unstable-options --print all-target-specs-json | jq -r '. | to_entries[] | if .value.arch == "aarch64" or .value.arch == "arm64ec" then .key else empty end'); do rustc --print cfg --target "${target}" | grep -Fq '"lse"' && printf '%s\n' "${target}"; done)
            // $ (for target in $(rustc -Z unstable-options --print all-target-specs-json | jq -r '. | to_entries[] | if .value.arch == "aarch64" or .value.arch == "arm64ec" then .key else empty end'); do rustc --print cfg --target "${target}" | grep -Fq '"lse2"' && printf '%s\n' "${target}"; done)
            let is_macos = target_os == "macos";
            let mut lse = is_macos;
            let mut lse2 = is_macos;
            let mut lse128 = false;
            let mut rcpc3 = false;
            let mut lsfe = false;
            // target_feature "lse2"/"lse128"/"rcpc3" is unstable and available on rustc side since nightly-2024-08-30: https://github.com/rust-lang/rust/pull/128192
            let no_unstable =
                !version.probe(82, 2024, 8, 29) || needs_target_feature_fallback(&version, None);
            // TODO: Handles cases where a specific target cpu / ver target feature
            // implicitly enables target feature.
            for &(enabled, name) in &rustflags.target_feature {
                // As of 1.99.0-nightly (nightly-2026-08-15):
                //   $ rustc --print cfg --target aarch64-unknown-linux-gnu | grep lse
                // "+" enables dependencies:
                //   $ rustc --print cfg --target aarch64-unknown-linux-gnu -C target-feature=+lse128 | grep lse
                //   target_feature="lse"
                //   target_feature="lse128"
                // "-" disables reverse dependencies, but leave dependencies:
                //   $ rustc --print cfg --target aarch64-unknown-linux-gnu -C target-feature=+lse128,-lse128 | grep lse
                //   target_feature="lse"
                //   $ rustc --print cfg --target aarch64-unknown-linux-gnu -C target-feature=+lse128,-lse | grep lse
                // -C target-cpu doesn't override -C target-feature even if it appears later:
                //   $ rustc --print cfg --target aarch64-unknown-linux-gnu -C target-cpu=cortex-a76 | grep lse
                //   target_feature="lse"
                //   $ rustc --print cfg --target aarch64-unknown-linux-gnu -C target-feature=-lse -C target-cpu=cortex-a76 | grep lse
                macro_rules! dep {
                    ($($name:ident),* $(,)?) => {
                        if enabled {
                            $($name = true;)*
                        }
                    };
                }
                macro_rules! rev_dep {
                    ($($name:ident),* $(,)?) => {
                        if !enabled {
                            $($name = false;)*
                        }
                    };
                }
                // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/target_features.rs#L218
                match name {
                    b"lsfe" => lsfe = enabled,
                    _ if !no_unstable => {}
                    b"lse2" => lse2 = enabled,
                    b"lse128" => {
                        lse128 = enabled;
                        dep!(lse);
                    }
                    b"lse" => {
                        lse = enabled;
                        rev_dep!(lse128);
                    }
                    b"rcpc3" => rcpc3 = enabled,
                    b"rcpc" | b"rcpc2" => rev_dep!(rcpc3),
                    _ => {}
                }
            }
            // target_feature "lse2"/"lse128"/"rcpc3" is unstable and available on rustc side since nightly-2024-08-30: https://github.com/rust-lang/rust/pull/128192
            if no_unstable {
                emit_target_feature_fallback("lse2", lse2);
                emit_target_feature_fallback("lse128", lse128);
                emit_target_feature_fallback("rcpc3", rcpc3);
                // aarch64_target_feature stabilized in Rust 1.61.
                if needs_target_feature_fallback(&version, Some(61)) {
                    emit_target_feature_fallback("lse", lse);
                }
            }
            // As of Rust 1.100, target_feature "lsfe" is not available on rustc side:
            // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/target_features.rs#L218
            emit_target_feature_fallback("lsfe", lsfe);

            // As of Apple M1/M1 Pro, on Apple hardware, CAS-loop-based RMW is much slower than
            // LL/SC-loop-based RMW: https://github.com/taiki-e/portable-atomic/pull/89
            let is_apple = env::var("CARGO_CFG_TARGET_VENDOR").unwrap_or_default() == "apple";
            if is_apple || rustflags.target_cpu.map_or(false, |cpu| cpu.starts_with("apple-")) {
                println!("cargo:rustc-cfg=portable_atomic_ll_sc_rmw");
            }

            if target_os == "linux"
                && env::var("CARGO_CFG_TARGET_ABI")
                    .unwrap_or_default()
                    .split(',')
                    .any(|abi| abi == "pauthtest")
            {
                let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
                // The compiler normally rejects crt-static for pauthtest ABI, but check just in case.
                // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_session/src/session.rs#L1633
                // crt-static is not shown in CARGO_CFG_TARGET_FEATURE when enabled by default, but fine in this case.
                if !cfg!(feature = "std")
                    && target_env == "musl"
                    && env::var("CARGO_CFG_TARGET_FEATURE")
                        .unwrap_or_default()
                        .split(',')
                        .any(|f| f == "crt-static")
                    || target_env == "uclibc"
                {
                    // Do not use weakref on pauthtest ABI due to:
                    // - LLD bug: https://github.com/llvm/llvm-project/issues/173296
                    // - There is no good way to recognize `-Z pointer-authentication=-calls`
                    // Note: There is no builtin targets can reach this.
                    println!("cargo:rustc-cfg=portable_atomic_no_outline_atomics");
                }
            }
        }
        "arm" => {
            // For non-Linux/Android pre-v6 Arm (tier 3) with unsafe_assume_single_core enabled.
            // feature(isa_attribute) stabilized in Rust 1.67 (nightly-2022-11-06): https://github.com/rust-lang/rust/pull/102458
            if version.nightly && !version.probe(67, 2022, 11, 5) {
                println!("cargo:rustc-cfg=portable_atomic_unstable_isa_attribute");
            }

            if needs_target_feature_fallback(&version, None) {
                // #[cfg(target_feature = "v7")] and others don't work on stable.
                // armv7-unknown-linux-gnueabihf
                //    ^^
                let mut mclass = false;
                let mut v6 = false;
                let mut v7 = false;
                if let Some(mut subarch) =
                    strip_prefix(target, "arm").or_else(|| strip_prefix(target, "thumb"))
                {
                    subarch = strip_prefix(subarch, "eb").unwrap_or(subarch); // ignore endianness
                    subarch = subarch.split('-').next().unwrap(); // ignore vendor/os/env
                    let mut parts = subarch.split('.'); // .base/.main suffix
                    let (mut subarch, suffix) = match (parts.next().unwrap(), parts.next()) {
                        ("v8", Some("1m")) => ("v8.1m", parts.next().unwrap_or_default()),
                        (arch, suffix) => (arch, suffix.unwrap_or_default()),
                    };
                    let mut known = true;
                    // See https://github.com/taiki-e/atomic-maybe-uninit/blob/HEAD/build.rs for details
                    match subarch {
                        "v7" | "v7a" | "v7neon" | "v7s" | "v7k" | "v8" | "v8a" | "v9" | "v9a" => {} // aclass
                        "v7r" | "v8r" | "v9r" => {} // rclass
                        "v6m" | "v7em" | "v7m" | "v8m" | "v8.1m" => mclass = true,
                        // arm-linux-androideabi is v5te
                        // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/spec/targets/arm_linux_androideabi.rs#L21
                        _ if target == "arm-linux-androideabi" => subarch = "v5te",
                        // armeb-unknown-linux-gnueabi is v8 & aclass
                        // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/spec/targets/armeb_unknown_linux_gnueabi.rs#L20
                        _ if target == "armeb-unknown-linux-gnueabi" => subarch = "v8",
                        // Legacy Arm architectures (pre-v7 except v6m) don't have *class target feature.
                        "" => subarch = "v6",
                        "v4t" | "v5te" | "v6" | "v6k" => {}
                        _ => {
                            known = false;
                            if env::var_os("PORTABLE_ATOMIC_DENY_WARNINGS").is_some() {
                                panic!("unrecognized Arm subarch: {}", target)
                            }
                            println!(
                                "cargo:warning={}: unrecognized Arm subarch: {}",
                                env!("CARGO_PKG_NAME"),
                                target
                            );
                        }
                    }
                    if known && (subarch.starts_with("v8") || subarch.starts_with("v9")) {
                        // Armv8-M is not considered as v8 by LLVM.
                        // https://github.com/rust-lang/rust/blob/1.100.0/library/stdarch/crates/core_arch/src/arm_shared/mod.rs
                        if mclass {
                            // Armv8-M Mainline is a superset of Armv7-M.
                            // Armv8-M Baseline is a superset of Armv6-M.
                            // That said, LLVM handles thumbv8m.main without v8m like v6m, not v7m: https://godbolt.org/z/Ph96v9zae
                            // TODO: Armv9-M has not yet been released,
                            // so it is not clear how it will be handled here.
                            v6 = true;
                            v7 = suffix == "main";
                        } else {
                            v7 = true;
                        }
                    }
                    v7 |= known && subarch.starts_with("v7");
                    v6 |= v7 || known && subarch.starts_with("v6");
                } else {
                    if env::var_os("PORTABLE_ATOMIC_DENY_WARNINGS").is_some() {
                        panic!("unrecognized Arm target: {}", target)
                    }
                    println!(
                        "cargo:warning={}: unrecognized Arm target: {}",
                        env!("CARGO_PKG_NAME"),
                        target
                    );
                }
                if let Some(features) = rustflags.target_cpu.and_then(|cpu| {
                    generated::ARM_CPU_FEATURES.iter().find_map(|&(name, features)| {
                        if name == cpu { Some(features) } else { None }
                    })
                }) {
                    v6 |= features.contains(&"v6");
                    v7 |= features.contains(&"v7");
                    mclass |= features.contains(&"mclass");
                }
                for &(enabled, name) in &rustflags.target_feature {
                    // See comment in aarch64 case.
                    macro_rules! dep {
                        ($($name:ident),* $(,)?) => {
                            if enabled {
                                $($name = true;)*
                            }
                        };
                    }
                    macro_rules! rev_dep {
                        ($($name:ident),* $(,)?) => {
                            if !enabled {
                                $($name = false;)*
                            }
                        };
                    }
                    // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/target_features.rs#L160
                    match name {
                        b"v8" | b"v8m.main" | b"v8.1m.main" | b"mve" | b"mve.fp" => {
                            dep!(v6, v7);
                        }
                        b"v7" => {
                            v7 = enabled;
                            dep!(v6);
                        }
                        b"v6t2" | b"v6k" | b"v8m" | b"v6m" => {
                            dep!(v6);
                            rev_dep!(v7);
                        }
                        b"thumb2" => rev_dep!(v7),
                        b"v6" => {
                            v6 = enabled;
                            rev_dep!(v7);
                        }
                        b"v5te" => rev_dep!(v6, v7),
                        b"mclass" => mclass = enabled,
                        _ => {}
                    }
                }
                emit_target_feature_fallback("v7", v7);
                emit_target_feature_fallback("v6", v6);
                emit_target_feature_fallback("mclass", mclass);
            }
        }
        "riscv32" | "riscv64" => {
            // target_feature "zacas" is available as unstable on rustc side
            // since nightly-2025-02-26 (https://github.com/rust-lang/rust/pull/137417),
            // and stabilized in Rust 1.94 (https://github.com/rust-lang/rust/pull/145948).
            let has_zacas = version.probe(87, 2025, 2, 25);
            if !has_zacas || needs_target_feature_fallback(&version, Some(94)) {
                // target_feature "zaamo"/"zabha" is available as unstable on rustc side
                // since nightly-2024-10-02 (https://github.com/rust-lang/rust/pull/130877),
                // and stabilized in Rust 1.94 (https://github.com/rust-lang/rust/pull/145948).
                let has_za = version.probe(83, 2024, 10, 1);
                let check_za = !has_za || needs_target_feature_fallback(&version, Some(94));
                // On LLVM 20+, GCC, and rustc (since the respective PRs above), A, Zabha, and Zacas
                // imply Zaamo. On older rustc, infer Zaamo only from extensions that are still
                // enabled at the end.
                // https://github.com/llvm/llvm-project/commit/956361ca080a689a96b6552d28681aaf0ad2f494
                // https://github.com/gnutools/gcc/commit/7b2b2e3d660edc8ef3a8cfbdfc2b0fd499459601
                // https://github.com/gnutools/gcc/commit/11c2453a16b725b7fb67778e1ab4636a51a1217d
                let a_zabha_imply_zaamo = version.llvm >= 20 || (version.llvm == 19 && has_za);
                let zacas_implies_zaamo = version.llvm >= 20 || (version.llvm == 19 && has_zacas);
                // available since LLVM 19 https://github.com/llvm/llvm-project/commit/89f87c387627150d342722b79c78cea2311cddf7 / https://github.com/llvm/llvm-project/commit/6b7444964a8d028989beee554a1f5c61d16a1cac
                let check_zabha = check_za && version.llvm >= 19;
                let mut zacas = false;
                let mut zabha = false;
                let mut zaamo = false;
                let mut a = false;
                // TODO: Handles cases where a specific target cpu
                // implicitly enables target feature.
                for &(enabled, name) in &rustflags.target_feature {
                    // See comment in aarch64 case.
                    macro_rules! dep {
                        ($($name:ident),* $(,)?) => {
                            if enabled {
                                $($name = true;)*
                            }
                        };
                    }
                    macro_rules! rev_dep {
                        ($($name:ident),* $(,)?) => {
                            if !enabled {
                                $($name = false;)*
                            }
                        };
                    }
                    // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/target_features.rs#L678
                    match name {
                        b"zacas" => {
                            zacas = enabled;
                            if zacas_implies_zaamo {
                                dep!(zaamo);
                            }
                        }
                        b"zaamo" => {
                            zaamo = enabled;
                            rev_dep!(a, zacas, zabha);
                        }
                        _ if !check_za => {}
                        b"a" if !a_zabha_imply_zaamo => a = enabled,
                        b"a" => dep!(zaamo),
                        // RVA23U64 was experimental in LLVM 19 and added to rustc in 1.91.
                        b"rva23u64" if version.llvm >= 20 || version.minor >= 91 => dep!(zaamo),
                        b"zabha" if check_zabha => {
                            zabha = enabled;
                            if a_zabha_imply_zaamo {
                                dep!(zaamo);
                            }
                        }
                        _ => {}
                    }
                }
                // amocas.{w,d,q} (and amocas.{b,h} if zabha is also available)
                // available as experimental since LLVM 17 https://github.com/llvm/llvm-project/commit/29f630a1ddcbb03caa31b5002f0cbc105ff3a869
                // available non-experimental since LLVM 20 https://github.com/llvm/llvm-project/commit/614aeda93b2225c6eb42b00ba189ba7ca2585c60
                emit_target_feature_fallback("zacas", zacas);
                // target_feature "zaamo"/"zabha" is available as unstable on rustc side
                // since nightly-2024-10-02 (https://github.com/rust-lang/rust/pull/130877),
                // and stabilized in Rust 1.94 (https://github.com/rust-lang/rust/pull/145948).
                if check_za {
                    if check_zabha {
                        // amo*.{b,h}
                        emit_target_feature_fallback("zabha", zabha);
                    }
                    // amo*.{w,d}
                    emit_target_feature_fallback("zaamo", a || zaamo || zabha || zacas);
                }
            }
        }
        "powerpc64" => {
            // target_feature "quadword-atomics" is unstable and available on rustc side since nightly-2024-09-28: https://github.com/rust-lang/rust/pull/130873
            if !version.probe(83, 2024, 9, 27) || needs_target_feature_fallback(&version, None) {
                // power8 features: https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0-rc3/llvm/lib/Target/PowerPC/PPC.td#L498
                let mut quadword_atomics = false;
                // Note that `-C target-cpu=native` is currently ignored.
                // (Technically, supporting it is possible on PowerPC64 Linux by reusing the code in src/imp/detect.
                let mut cpu = rustflags.target_cpu;
                if cpu.is_none()
                    && env::var("CARGO_CFG_TARGET_ENDIAN").expect("CARGO_CFG_TARGET_ENDIAN not set")
                        == "little"
                {
                    cpu = Some("ppc64le");
                }
                if let Some(mut cpu) = cpu {
                    match cpu {
                        // In the recent LLVM, "future" is based on pwr11 features,
                        // https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0-rc1/llvm/lib/Target/PowerPC/PPC.td#L571
                        // but on the minimum external LLVM version of the oldest rustc version which we can use asm_experimental_arch
                        // on this target (see matrix.sh), "future" is based on pwr10 features.
                        // https://github.com/llvm/llvm-project/blob/llvmorg-12.0.0/llvm/lib/Target/PowerPC/PPC.td#L370
                        "future" => cpu = "pwr10",
                        // powerpc64le is pwr8 by default https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0-rc3/llvm/lib/Target/PowerPC/PPC.td#L804
                        // See also https://github.com/rust-lang/rust/issues/59932
                        "ppc64le" => cpu = "pwr8",
                        _ => {}
                    }
                    if let Some(mut cpu_version) = strip_prefix(cpu, "pwr") {
                        cpu_version = strip_suffix(cpu_version, "x").unwrap_or(cpu_version); // for pwr5x and pwr6x
                        if let Ok(cpu_version) = cpu_version.parse::<u32>() {
                            quadword_atomics = cpu_version >= 8;
                        }
                    } else if generated::POWERPC_QUADWORD_ATOMICS_CPU.contains(&cpu) {
                        quadword_atomics = true;
                    }
                }
                for &(enabled, name) in &rustflags.target_feature {
                    // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/target_features.rs#L597
                    match name {
                        b"quadword-atomics" => quadword_atomics = enabled,
                        _ => {}
                    }
                }
                // lqarx and stqcx.
                emit_target_feature_fallback("quadword-atomics", quadword_atomics);
            }
            if env::var("CARGO_CFG_TARGET_ABI")
                .unwrap_or_default()
                .split(',')
                .any(|abi| abi == "spu")
            {
                // Cell Broadband Engine SPU syscalls support a subset of powerpc64 syscalls with the exact semantics: https://github.com/torvalds/linux/blob/v7.1/arch/powerpc/platforms/cell/spu_callbacks.c#L17
                // but have a different syscall sequence: https://github.com/mirror/newlib-cygwin/blob/newlib-4.4.0/libgloss/spu/linux_syscalls.c#L37
                // Note: There is no builtin SPU targets. And GCC 10 (https://gcc.gnu.org/gcc-9/changes.html)
                // and LLVM 3.3.0 (https://releases.llvm.org/3.3/docs/ReleaseNotes.html#non-comprehensive-list-of-changes-in-this-release)
                // removed support for SPU, so this is unlikely to be supported in rust-lang/rust: https://github.com/rust-lang/compiler-team/issues/614
                // Note: code referring this cfg is currently used only for testing.
                println!("cargo:rustc-cfg=portable_atomic_no_asm_syscall");
            }
            if env::var("CARGO_CFG_TARGET_POINTER_WIDTH")
                .expect("CARGO_CFG_TARGET_POINTER_WIDTH not set")
                == "32"
            {
                // Do not use weakref on PowerPC64 ILP32 due to LLVM bug:
                // - https://github.com/llvm/llvm-project/issues/52826
                // - https://github.com/llvm/llvm-project/issues/169283
                // Note: There is no builtin PowerPC64 ILP32 targets.
                println!("cargo:rustc-cfg=portable_atomic_no_outline_atomics");
            }
        }
        "s390x" => {
            // https://github.com/rust-lang/rust/pull/119431 merged in Rust 1.77 (nightly-2024-01-05).
            if !version.probe(77, 2024, 1, 4) {
                println!("cargo:rustc-cfg=portable_atomic_no_reg_addr");
            }
            let mut arch_version = 8; // LLVM's baseline (z10): https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0-rc3/llvm/lib/Target/SystemZ/SystemZProcessors.td#L16-L17
            // Note that `-C target-cpu=native` is currently ignored.
            if let Some(cpu) = rustflags.target_cpu {
                // LLVM and GCC recognize the same names:
                // https://github.com/llvm/llvm-project/blob/llvmorg-22.1.0-rc1/llvm/lib/Target/SystemZ/SystemZProcessors.td
                // https://github.com/gnutools/gcc/blob/releases/gcc-16.2.0/gcc/config/s390/s390.opt#L58-L128
                if let Some(v) = strip_prefix(cpu, "arch") {
                    if let Ok(v) = v.parse::<u32>() {
                        arch_version = v;
                    }
                } else {
                    match cpu {
                        "z196" => arch_version = 9,
                        "zEC12" | "z13" | "z14" => arch_version = 10, // 10-12
                        "z15" | "z16" | "z17" => arch_version = 13,   // 13-
                        _ => {}
                    }
                }
            }
            // arch9 (z196) features: https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0-rc3/llvm/lib/Target/SystemZ/SystemZFeatures.td#L103
            let arch9_features = arch_version >= 9;
            let mut fast_serialization = arch9_features;
            let mut load_store_on_cond = arch9_features;
            let mut distinct_ops = arch9_features;
            let mut interlocked_access1 = arch9_features;
            // arch10 (zEC12) features: https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0-rc3/llvm/lib/Target/SystemZ/SystemZFeatures.td#L157
            // interlocked-access2 is not available as a LLVM feature but added in the Tenth
            // Edition of the PoP: https://publibfi.boulder.ibm.com/epubs/pdf/dz9zr009.pdf
            // Linux also treats this as an arch10 feature (https://github.com/torvalds/linux/blob/v7.2/arch/s390/tools/gen_facilities.c#L46),
            // but it is treated as an arch9 feature in z/OS doc and QEMU:
            // https://www.ibm.com/docs/en/zos/3.2.0?topic=sdu-nil-provide-lock-via-immediate-ni-instruction
            // https://github.com/qemu/qemu/blob/v11.1.0/target/s390x/gen-features.c#L527
            // Therefore, this may actually be a feature that was found to be supported in z196
            // after the release, but for now, we conservatively treat it as an arch10 feature.
            let mut interlocked_access2 = arch_version >= 10;
            // arch13 (z15) features: https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0-rc3/llvm/lib/Target/SystemZ/SystemZFeatures.td#L303
            let mut misc_ext_3 = arch_version >= 13;
            for &(enabled, name) in &rustflags.target_feature {
                // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/target_features.rs#L937
                match name {
                    b"fast-serialization" => fast_serialization = enabled,
                    b"load-store-on-cond" => load_store_on_cond = enabled,
                    b"distinct-ops" => distinct_ops = enabled,
                    b"interlocked-access1" => interlocked_access1 = enabled,
                    b"interlocked-access2" => interlocked_access2 = enabled,
                    b"miscellaneous-extensions-3" => misc_ext_3 = enabled,
                    _ => {}
                }
            }
            // target_feature "miscellaneous-extensions-3" is available as unstable on rustc side
            // since nightly-2025-06-05 (https://github.com/rust-lang/rust/pull/141250),
            // and stabilized in Rust 1.93 (https://github.com/rust-lang/rust/pull/145656).
            if !version.probe(89, 2025, 6, 4) || needs_target_feature_fallback(&version, Some(93)) {
                // nand (nnr{,g}k), select (sel{,g}r), etc.
                emit_target_feature_fallback("miscellaneous-extensions-3", misc_ext_3);
            }
            // As of Rust 1.100, these target features are not available on rustc side:
            // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/target_features.rs#L937
            // bcr 14,0
            emit_target_feature_fallback("fast-serialization", fast_serialization);
            // {l,st}oc{,g}{,r}
            emit_target_feature_fallback("load-store-on-cond", load_store_on_cond);
            // {al,sl,n,o,x}{,g}rk
            emit_target_feature_fallback("distinct-ops", distinct_ops);
            // la{n,o,x}
            emit_target_feature_fallback("interlocked-access1", interlocked_access1);
            // atomic {n,o,x}i{,y}
            emit_target_feature_fallback("interlocked-access2", interlocked_access2);
        }
        "loongarch64" => {
            // target_feature "lsx" is available as unstable on rustc side,
            // and stabilized in Rust 1.89.
            if needs_target_feature_fallback(&version, Some(89)) {
                // lsx is enabled by default on builtin loongarch64 targets other than softfloat targets.
                let mut lsx = !target.ends_with("-softfloat");
                // Note that `-C target-cpu=native` is currently ignored.
                if let Some(cpu) = rustflags.target_cpu {
                    // https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0/llvm/lib/Target/LoongArch/LoongArch.td#L166
                    if cpu == "la464" || cpu == "la664" {
                        lsx = true;
                    }
                }
                for &(enabled, name) in &rustflags.target_feature {
                    match name {
                        // lasx implies lsx.
                        b"lsx" | b"lasx" if enabled => lsx = true,
                        // lsx implies d and f.
                        b"lsx" | b"d" | b"f" if !enabled => lsx = false,
                        _ => {}
                    }
                }
                // vld/vst
                emit_target_feature_fallback("lsx", lsx);
            }
            // target_feature "lam-bh"/"lamcas"/"scq" is available as unstable on rustc side
            // since nightly-2025-03-16 (https://github.com/rust-lang/rust/pull/138056),
            // and stabilized in Rust 1.97 (https://github.com/rust-lang/rust/pull/154510).
            if version.llvm >= 20
                && (!version.probe(87, 2025, 3, 15)
                    || needs_target_feature_fallback(&version, Some(97)))
            {
                let mut lam_bh = false;
                let mut lamcas = false;
                let mut scq = false;
                // Note that `-C target-cpu=native` is currently ignored.
                if let Some(cpu) = rustflags.target_cpu {
                    // https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0/llvm/lib/Target/LoongArch/LoongArch.td#L166
                    if generated::LOONGARCH64_LAM_BH_LAMCAS_SCQ_CPU.contains(&cpu) {
                        lam_bh = true;
                        lamcas = true;
                        scq = true;
                    }
                }
                for &(enabled, name) in &rustflags.target_feature {
                    // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/target_features.rs#L916
                    match name {
                        b"lam-bh" => lam_bh = enabled,
                        b"lamcas" => lamcas = enabled,
                        b"scq" => scq = enabled,
                        _ => {}
                    }
                }
                emit_target_feature_fallback("lam-bh", lam_bh);
                emit_target_feature_fallback("lamcas", lamcas);
                // sc.q
                emit_target_feature_fallback("scq", scq);
            }
        }
        "avr" => {
            // target_feature "rmw" is unstable and available on rustc side since nightly-2026-02-08: https://github.com/rust-lang/rust/pull/146900
            if !version.probe(95, 2026, 2, 7) || needs_target_feature_fallback(&version, None) {
                let mut rmw = false; // FamilyXMEGAU
                if let Some(cpu) = rustflags.target_cpu {
                    // https://github.com/llvm/llvm-project/blob/llvmorg-23.1.0-rc3/llvm/lib/Target/AVR/AVRDevices.td#L256
                    if generated::AVR_RMW_CPU.contains(&cpu) {
                        rmw = true;
                    }
                }
                for &(enabled, name) in &rustflags.target_feature {
                    // https://github.com/rust-lang/rust/blob/1.100.0/compiler/rustc_target/src/target_features.rs#L1000
                    match name {
                        b"rmw" => rmw = enabled,
                        _ => {}
                    }
                }
                emit_target_feature_fallback("rmw", rmw);
            }
        }
        "xtensa" => {
            // ESP32 / ESP32-S3 implement s32c1i, but it does not behave atomically
            // on addresses backed by external (PSRAM / data bus) memory, so the
            // compiler cannot expose atomic CAS on these CPUs. `src/imp/xtensa.rs`
            // implements the atomic operations itself and dispatches each one
            // based on the address at runtime; to select it we need to know which
            // of the two affected CPUs we are targeting. Infer from `target-cpu`,
            // or from the known Espressif target triples when no target-cpu is
            // specified.
            // ESP32-S2 has no s32c1i at all and is handled by the generic
            // no-CAS path, so it is intentionally absent here.
            let esp_cpu = match rustflags.target_cpu {
                Some("esp32") => Some("esp32"),
                // https://github.com/espressif/llvm-project/blob/release/esp_23.x/llvm/lib/Target/Xtensa/XtensaTargetMachine.cpp#L54
                // https://github.com/espressif/llvm-project/blob/xtensa_release_19.1.2/llvm/include/llvm/TargetParser/XtensaTargetParser.def#L92
                Some("esp32s3") | Some("esp32-s3") => Some("esp32s3"),
                Some(_) => None,
                None => match target {
                    "xtensa-esp32-none-elf" | "xtensa-esp32-espidf" => Some("esp32"),
                    "xtensa-esp32s3-none-elf" | "xtensa-esp32s3-espidf" => Some("esp32s3"),
                    _ => None,
                },
            };
            if let Some(cpu) = esp_cpu {
                target_cpu_fallback(cpu);
                println!("cargo:rustc-cfg=portable_atomic_xtensa_cas");
            }
        }
        _ => {}
    }
}

// HACK: Currently, it seems that the only way to handle unstable target
// features on the stable is to parse the `-C target-feature` in RUSTFLAGS.
//
// - #[cfg(target_feature = "unstable_target_feature")] doesn't work on stable.
// - CARGO_CFG_TARGET_FEATURE excludes unstable target features on stable.
//
// As mentioned in the [RFC2045], unstable target features are also passed to LLVM
// (e.g., https://godbolt.org/z/4rr7rMcfG), so this hack works properly on stable.
//
// [RFC2045]: https://rust-lang.github.io/rfcs/2045-target-feature.html#backend-compilation-options
fn needs_target_feature_fallback(version: &Version, stable: Option<u32>) -> bool {
    match stable {
        // In these cases, cfg(target_feature = "...") would work, so skip emitting our own fallback target_feature cfg.
        _ if version.nightly => false,
        Some(stabilized) if version.minor >= stabilized => false,
        _ => true,
    }
}
fn emit_target_feature_fallback(name: &str, has_target_feature: bool) {
    if has_target_feature {
        println!("cargo:rustc-cfg=portable_atomic_target_feature=\"{}\"", name);
    }
}

// `target_cpu` is not a valid cfg option. Where there is absolutely no other option, inject a cfg fallback.
fn target_cpu_fallback(cpu: &str) {
    println!("cargo:rustc-cfg=portable_atomic_target_cpu=\"{}\"", cpu);
}

// Adapted from https://github.com/crossbeam-rs/crossbeam/blob/crossbeam-utils-0.8.21/build-common.rs.
//
// The target triplets have the form of 'arch-vendor-system'.
//
// When building for Linux (e.g. the 'system' part is
// 'linux-something'), replace the vendor with 'unknown'
// so that mapping to rust standard targets happens correctly.
fn convert_custom_linux_target(target: &str) -> String {
    let mut parts: Vec<&str> = target.split('-').collect();
    let system = parts.get(2);
    if system == Some(&"linux") {
        parts[1] = "unknown";
    }
    parts.join("-")
}

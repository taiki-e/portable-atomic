#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
set -CeEuo pipefail
IFS=$'\n\t'
trap -- 's=$?; printf >&2 "%s\n" "${0##*/}:${LINENO}: \`${BASH_COMMAND}\` exit with ${s}"; exit ${s}' ERR
trap -- 'printf >&2 "%s\n" "${0##*/}: trapped SIGINT"; exit 1' SIGINT
cd -- "$(dirname -- "$0")"/..

# USAGE:
#    ./tools/no-std.sh [+toolchain] [target]...

# rustc -Z unstable-options --print all-target-specs-json | jq -r '. | to_entries[] | if .value.os then empty else .key end'
default_targets=(
  # arm
  # v4T
  armv4t-none-eabi
  thumbv4t-none-eabi
  # v5TE
  armv5te-none-eabi
  thumbv5te-none-eabi
  # v6
  armv6-none-eabi
  thumbv6-none-eabi
  # v7-A
  armv7a-none-eabi
  # v8-R
  armv8r-none-eabihf
  # v6-M
  thumbv6m-none-eabi
  # v7-M
  thumbv7m-none-eabi
  thumbv7em-none-eabi
  thumbv7em-none-eabihf
  # v8-M
  thumbv8m.base-none-eabi
  thumbv8m.main-none-eabi
  thumbv8m.main-none-eabihf

  # riscv32
  riscv32i-unknown-none-elf
  riscv32im-unknown-none-elf
  riscv32imc-unknown-none-elf
  riscv32ima-unknown-none-elf
  riscv32imac-unknown-none-elf
  riscv32imafc-unknown-none-elf
  riscv32gc-unknown-none-elf # custom target
  riscv32e-unknown-none-elf
  riscv32em-unknown-none-elf
  riscv32emc-unknown-none-elf
  # riscv64
  riscv64im-unknown-none-elf
  riscv64imac-unknown-none-elf
  riscv64gc-unknown-none-elf

  # avr
  avr-none

  # msp430
  msp430-none-elf

  # l4re
  # aarch64-unknown-l4re-uclibc # TODO: version `GLIBC_2.42' not found
)

x() {
  (
    set -x
    "$@"
  )
}
x_cargo() {
  if [[ -n "${RUSTFLAGS:-}" ]]; then
    printf '%s\n' "+ RUSTFLAGS='${RUSTFLAGS}' \\"
  fi
  x cargo ${pre_args[@]+"${pre_args[@]}"} "${subcmd}" "$@"
  printf '\n'
}
retry() {
  for i in {1..10}; do
    if "$@"; then
      return 0
    else
      sleep "${i}"
    fi
  done
  "$@"
}
bail() {
  printf >&2 'error: %s\n' "$*"
  exit 1
}
info() {
  printf >&2 'info: %s\n' "$*"
}

pre_args=()
is_custom_toolchain=''
if [[ "${1:-}" == "+"* ]]; then
  if [[ "$1" == "+esp" ]]; then
    # shellcheck disable=SC1091
    . "${HOME}/export-esp.sh"
    is_custom_toolchain=1
  fi
  pre_args+=("$1")
  shift
fi
if [[ $# -gt 0 ]]; then
  targets=("$@")
else
  targets=("${default_targets[@]}")
fi

rustup_target_list=''
if [[ -z "${is_custom_toolchain}" ]]; then
  rustup_target_list=$(rustup ${pre_args[@]+"${pre_args[@]}"} target list | cut -d' ' -f1)
fi
rustc_target_list=$(rustc ${pre_args[@]+"${pre_args[@]}"} --print target-list)
rustc_version=$(rustc ${pre_args[@]+"${pre_args[@]}"} -vV | grep -E '^release:' | cut -d' ' -f2)
rustc_minor_version="${rustc_version#*.}"
rustc_minor_version="${rustc_minor_version%%.*}"
llvm_version=$(rustc ${pre_args[@]+"${pre_args[@]}"} -vV | { grep -E '^LLVM version:' || true; } | cut -d' ' -f3)
llvm_version="${llvm_version%%.*}"
commit_date=$(rustc ${pre_args[@]+"${pre_args[@]}"} -vV | grep -E '^commit-date:' | cut -d' ' -f2)
workspace_dir="${PWD}"
target_dir="${workspace_dir}/target"
nightly=''
if [[ "${rustc_version}" =~ nightly|dev ]]; then
  nightly=1
  if [[ -z "${is_custom_toolchain}" ]]; then
    retry rustup ${pre_args[@]+"${pre_args[@]}"} component add rust-src &>/dev/null
  fi
fi
if { sed --help 2>&1 || true; } | grep -Eq -e '-i extension'; then
  in_place=(-i '')
else
  in_place=(-i)
fi
export QEMU_AUDIO_DRV=none
export PORTABLE_ATOMIC_DENY_WARNINGS=1
# When RUSTDOCFLAGS is set, xtensa-lx-rt will mistakenly assume that is doc build.
# https://github.com/esp-rs/esp-hal/blob/xtensa-lx-rt-v0.22.0/xtensa-lx-rt/build.rs#L120
unset RUSTDOCFLAGS

setup_wokwi() {
  local target="$1"
  local test_dir="$2"
  local cpu="$3"
  export "CARGO_TARGET_${target_upper}_RUNNER"="${workspace_dir}/tools/runner.sh wokwi-cli ${target}"
  export WOKWI_TMPDIR="${workspace_dir}/tmp/wokwi"
  export WOKWI_WORKSPACE_DIR="${workspace_dir}"
  rm -rf -- "${WOKWI_TMPDIR}"
  mkdir -p -- "${WOKWI_TMPDIR}"
  cp -- "${workspace_dir}/${test_dir}/diagram-${cpu}.json" "${WOKWI_TMPDIR}/diagram.json"
}

run() {
  local target="$1"
  shift
  local target_rustflags="${RUSTFLAGS:-}"
  if [[ "${target}" == "avr-none" ]] && [[ "${rustc_minor_version}" -lt 88 ]]; then
    target=avr-unknown-gnu-atmega2560 # custom target
  fi
  local target_flags=()
  if ! grep -Fxq -- "${target}" <<<"${rustc_target_list}" || [[ -f "target-specs/${target}.json" ]]; then
    if [[ "${target}" == "riscv64im-unknown-none-elf" ]]; then
      target=riscv64i-unknown-none-elf # custom target
    fi
    if [[ ! -f "target-specs/${target}.json" ]]; then
      if [[ -n "${ALL_TARGETS_MUST_BE_AVAILABLE:-}" ]]; then
        bail "target '${target}' not available on ${rustc_version}"
      fi
      info "target '${target}' not available on ${rustc_version} (skipped)"
      return 0
    fi
    if { cargo ${pre_args[@]+"${pre_args[@]}"} -Z help || true; } | grep -Fq json-target-spec; then
      target_flags+=(-Z json-target-spec)
    fi
    if [[ "${rustc_minor_version}" -lt 91 ]] || [[ "${commit_date}" == '2025-08-05' ]]; then
      # Handle target-pointer-width change.
      mkdir -p -- tmp/target-specs
      sed -E 's/"target-(c-int|pointer)-width": ([0-9]+)/"target-\1-width": "\2"/g' "target-specs/${target}.json" >|"tmp/target-specs/${target}.json"
      target_flags+=(--target "${workspace_dir}/tmp/target-specs/${target}.json")
    else
      target_flags+=(--target "${workspace_dir}/target-specs/${target}.json")
    fi
  else
    target_flags+=(--target "${target}")
  fi
  target_lower="${target//-/_}"
  target_lower="${target_lower//./_}"
  target_upper=$(tr '[:lower:]' '[:upper:]' <<<"${target_lower}")
  subcmd=run
  if [[ -z "${CI:-}" ]]; then
    case "${target}" in
      armv4t* | thumbv4t*)
        if ! type -P mgba-test-runner >/dev/null; then
          info "no-std test for ${target} requires mgba-test-runner (switched to build-only)"
          subcmd=build
        fi
        ;;
      avr*)
        if ! type -P "${SIMAVR:-simavr}" >/dev/null; then
          info "no-std test for ${target} requires simavr (switched to build-only)"
          subcmd=build
        fi
        ;;
      msp430*)
        if ! type -P "${MSPDEBUG:-mspdebug}" >/dev/null; then
          info "no-std test for ${target} requires mspdebug (switched to build-only)"
          subcmd=build
        fi
        ;;
      aarch64*-l4re*)
        if ! type -P l4image >/dev/null; then
          info "no-std test for ${target} requires l4image (switched to build-only)"
          subcmd=build
        fi
        ;;
    esac
  fi
  case "${target}" in
    riscv64*)
      # Work around LLD bug fixed in https://github.com/llvm/llvm-project/pull/219143.
      target_rustflags+=" -C debuginfo=0"
      ;;
    xtensa*)
      # TODO: run test with simulator on CI
      if ! type -P "${WOKWI_CLI:-wokwi-cli}" >/dev/null; then
        info "no-std test for ${target} requires wokwi-cli (switched to build-only)"
        subcmd=build
      fi
      ;;
  esac
  local args=("${target_flags[@]}")
  local release=''
  if grep -Fxq -- "${target}" <<<"${rustup_target_list}"; then
    retry rustup ${pre_args[@]+"${pre_args[@]}"} target add "${target}" &>/dev/null
  elif [[ -n "${nightly}" ]]; then
    args+=(-Z build-std="core")
  else
    info "target '${target}' requires nightly compiler (skipped)"
    return 0
  fi

  # NB: sync with tools/build.sh
  local assume_single_core_target_rustflags=''
  local assume_privileged_target_rustflags=''
  case "${target}" in
    armv[4-5]t* | thumbv[4-5]t* | thumbv6m* | xtensa-esp32s2-*)
      target_rustflags+=" --cfg portable_atomic_unsafe_assume_single_core"
      ;;
    arm* | thumb* | xtensa*)
      assume_single_core_target_rustflags+=" --cfg portable_atomic_unsafe_assume_single_core"
      assume_privileged_target_rustflags+=" --cfg portable_atomic_unsafe_assume_privileged"
      ;;
    riscv??[ie]-* | riscv??[ie]m-* | riscv??[ie]mc-*)
      target_rustflags+=" --cfg portable_atomic_unsafe_assume_single_core --cfg portable_atomic_s_mode"
      ;;
    riscv*)
      assume_single_core_target_rustflags+=" --cfg portable_atomic_unsafe_assume_single_core --cfg portable_atomic_s_mode"
      assume_privileged_target_rustflags+=" --cfg portable_atomic_unsafe_assume_privileged --cfg portable_atomic_s_mode"
      ;;
  esac
  local test_dir
  # NB: sync with tools/build.sh
  case "${target}" in
    armv4t* | thumbv4t*)
      test_dir=tests/gba
      case "${commit_date}" in
        2022-08-11)
          # gba uses a lot of features unavailable on this version.
          printf '%s\n' "testing target '${target}' is not supported on this version (skipped)"
          return 0
          ;;
      esac
      linker=link.ld
      target_rustflags+=" -C link-arg=-T${linker}"
      ;;
    armv7a*)
      test_dir=tests/no-std-qemu
      ;;
    arm* | thumb* | riscv*)
      test_dir=tests/no-std-qemu
      case "${commit_date}" in
        2022-08-11)
          case "${target}" in
            riscv32gc-unknown-none-elf)
              # cannot link object files with different floating-point ABI
              info "target '${target}' in broken on this version (skipped)"
              return 0
              ;;
          esac
          ;;
      esac
      linker=link.x
      target_rustflags+=" -C link-arg=-T${linker}"
      ;;
    avr*)
      test_dir=tests/avr
      case "${commit_date}" in
        2020-12-25)
          test_dir=tests/avr-old-nightly
          release=1
          ;;
      esac
      export "CARGO_TARGET_${target_upper}_RUNNER"="${workspace_dir}/tools/runner.sh simavr ${target}"
      if [[ "${target}" == "avr-none" ]]; then
        # "error: target requires explicitly specifying a cpu with `-C target-cpu`"
        target_rustflags+=" -C target-cpu=atmega2560"
      fi
      ;;
    msp430*)
      test_dir=tests/msp430
      case "${commit_date}" in
        2021-12-14)
          # We also need to patch compiler_builtins to fix linker error (see .github/workflows/ci.yml).
          test_dir=tests/msp430-old-nightly
          release=1
          ;;
        2022* | 2023-08-23)
          # multiple definition of `__muldi3'
          info "target '${target}' in broken on this version (skipped)"
          return 0
          ;;
        2025-08-05)
          # "invalid signature for `extern "msp430-interrupt"` function" due to https://github.com/rust-lang/rust/issues/143072
          info "target '${target}' in broken on this version (skipped)"
          return 0
          ;;
      esac
      export "CARGO_TARGET_${target_upper}_RUNNER"="${workspace_dir}/tools/runner.sh mspdebug ${target}"
      # Refs: https://github.com/rust-embedded/msp430-quickstart/blob/535cd3c810ec6096a1dd0546ea290ed94aa6fd01/.cargo/config
      linker=link.x
      target_rustflags+=" -C link-arg=-T${linker}"
      target_rustflags+=" -C link-arg=-nostartfiles"
      target_rustflags+=" -C link-arg=-mcpu=msp430"
      target_rustflags+=" -C link-arg=-lmul_f5"
      target_rustflags+=" -C link-arg=-lgcc"
      ;;
    xtensa*)
      test_dir=tests/xtensa
      linker=linkall.x
      target_rustflags+=" -C link-arg=-Wl,-T${linker} -C link-arg=-nostartfiles"
      local cpu
      cpu=$(cut -d- -f2 <<<"${target}")
      args+=(--features "esp-println/${cpu},esp-hal/${cpu}")
      if [[ "${subcmd}" != "build" ]]; then
        setup_wokwi "${target}" "${test_dir}" "${cpu}"
      fi
      ;;
    aarch64*-l4re*)
      test_dir=tests/l4re
      export "CARGO_TARGET_${target_upper}_RUNNER"="${workspace_dir}/tools/runner.sh l4image ${target}"
      if [[ "${subcmd}" != "build" ]]; then
        L4RE_SYSROOTS="$(dirname -- "$(dirname -- "$(type -P aarch64-l4re-gcc)")")"/sysroots/aarch64-l4re
        export L4RE_SYSROOTS
        export L4RE_TMPDIR="${workspace_dir}/tmp/l4re"
        mkdir -p -- "${L4RE_TMPDIR}"
        (
          cd -- "${L4RE_TMPDIR}"
          [[ -e l4re_hello-2_arm_virt.elf ]] || retry curl --proto '=https' --tlsv1.2 -fsSL --retry 10 -O https://l4re.org/download/snapshots/pre-built-images/arm64/l4re_hello-2_arm_virt.elf
          [[ -e workdir-arm ]] || l4image -i l4re_hello-2_arm_virt.elf --outputdir workdir-arm extract
          [[ -e workdir-arm/hello ]] || rm -- workdir-arm/hello
          if [[ -e workdir-arm/hello-2.cfg ]]; then
            rm -- workdir-arm/hello-2.cfg
            # https://l4re.org/doc/l4re_tutorial.html
            cat >workdir-arm/l4re-test-2.cfg <<EOF
local L4 = require("L4");
L4.default_loader:start({ log = { "test" } }, "rom/l4re-test");
EOF
            sed -E "${in_place[@]}" 's/hello/l4re-test/g' workdir-arm/modules.list
          fi
        )
      fi
      ;;
    *) bail "unrecognized target '${target}'" ;;
  esac
  case "${target}" in
    avr* | msp430*) ;;
    *) args+=(--all-features) ;;
  esac

  (
    cd -- "${test_dir}"
    if [[ -z "${release}" ]]; then
      CARGO_TARGET_DIR="${target_dir}/no-std-test" \
        RUSTFLAGS="${target_rustflags}" \
        x_cargo "${args[@]}" "$@"
    fi
    CARGO_TARGET_DIR="${target_dir}/no-std-test" \
      RUSTFLAGS="${target_rustflags}" \
      x_cargo "${args[@]}" --release "$@"
    if [[ -n "${assume_single_core_target_rustflags}" ]]; then
      if [[ -z "${release}" ]]; then
        CARGO_TARGET_DIR="${target_dir}/no-std-test-single-core" \
          RUSTFLAGS="${target_rustflags}${assume_single_core_target_rustflags}" \
          x_cargo "${args[@]}" "$@"
      fi
      CARGO_TARGET_DIR="${target_dir}/no-std-test-single-core" \
        RUSTFLAGS="${target_rustflags}${assume_single_core_target_rustflags}" \
        x_cargo "${args[@]}" --release "$@"
      if [[ -z "${release}" ]]; then
        CARGO_TARGET_DIR="${target_dir}/no-std-test-privileged" \
          RUSTFLAGS="${target_rustflags}${assume_privileged_target_rustflags}" \
          x_cargo "${args[@]}" "$@"
      fi
      CARGO_TARGET_DIR="${target_dir}/no-std-test-privileged" \
        RUSTFLAGS="${target_rustflags}${assume_privileged_target_rustflags}" \
        x_cargo "${args[@]}" --release "$@"
    fi
    case "${target}" in
      thumbv[4-5]t* | armv[4-5]t*)
        CARGO_TARGET_DIR="${target_dir}/no-std-test-disable-fiq" \
          RUSTFLAGS="${target_rustflags} --cfg portable_atomic_disable_fiq" \
          x_cargo "${args[@]}" "$@"
        CARGO_TARGET_DIR="${target_dir}/no-std-test-disable-fiq" \
          RUSTFLAGS="${target_rustflags} --cfg portable_atomic_disable_fiq" \
          x_cargo "${args[@]}" --release "$@"
        case "${target}" in
          armv4t* | thumbv4t*)
            cd -- ../no-std-qemu
            target_rustflags="${target_rustflags//link\.ld/link.x}"
            # Run with qemu-system-arm.
            subcmd=run
            CARGO_TARGET_DIR="${target_dir}/no-std-test" \
              RUSTFLAGS="${target_rustflags}" \
              x_cargo "${args[@]}" "$@"
            CARGO_TARGET_DIR="${target_dir}/no-std-test" \
              RUSTFLAGS="${target_rustflags}" \
              x_cargo "${args[@]}" --release "$@"
            CARGO_TARGET_DIR="${target_dir}/no-std-test-disable-fiq" \
              RUSTFLAGS="${target_rustflags} --cfg portable_atomic_disable_fiq" \
              x_cargo "${args[@]}" "$@"
            CARGO_TARGET_DIR="${target_dir}/no-std-test-disable-fiq" \
              RUSTFLAGS="${target_rustflags} --cfg portable_atomic_disable_fiq" \
              x_cargo "${args[@]}" --release "$@"
            ;;
        esac
        ;;
      armv6-* | thumbv6-* | armv7a*)
        CARGO_TARGET_DIR="${target_dir}/no-std-test-single-core-disable-fiq" \
          RUSTFLAGS="${target_rustflags}${assume_single_core_target_rustflags} --cfg portable_atomic_disable_fiq" \
          x_cargo "${args[@]}" "$@"
        CARGO_TARGET_DIR="${target_dir}/no-std-test-single-core-disable-fiq" \
          RUSTFLAGS="${target_rustflags}${assume_single_core_target_rustflags} --cfg portable_atomic_disable_fiq" \
          x_cargo "${args[@]}" --release "$@"
        case "${target}" in
          armv7a*)
            CARGO_TARGET_DIR="${target_dir}/no-std-test-single-core-thumb" \
              RUSTFLAGS="${target_rustflags}${assume_single_core_target_rustflags} -C target-feature=+thumb-mode" \
              x_cargo "${args[@]}" "$@"
            CARGO_TARGET_DIR="${target_dir}/no-std-test-single-core-thumb" \
              RUSTFLAGS="${target_rustflags}${assume_single_core_target_rustflags} -C target-feature=+thumb-mode" \
              x_cargo "${args[@]}" --release "$@"
            CARGO_TARGET_DIR="${target_dir}/no-std-test-privileged-thumb" \
              RUSTFLAGS="${target_rustflags}${assume_privileged_target_rustflags} -C target-feature=+thumb-mode" \
              x_cargo "${args[@]}" "$@"
            CARGO_TARGET_DIR="${target_dir}/no-std-test-privileged-thumb" \
              RUSTFLAGS="${target_rustflags}${assume_privileged_target_rustflags} -C target-feature=+thumb-mode" \
              x_cargo "${args[@]}" --release "$@"
            ;;
        esac
        ;;
      riscv*)
        case "${target}" in
          riscv??[ie]-* | riscv??[ie]m-* | riscv??[ie]mc-*)
            # .option arch requires 1.72
            if [[ "${rustc_minor_version}" -ge 72 ]]; then
              CARGO_TARGET_DIR="${target_dir}/no-std-test-force-amo" \
                RUSTFLAGS="${target_rustflags} --cfg portable_atomic_force_amo" \
                x_cargo "${args[@]}" "$@"
              CARGO_TARGET_DIR="${target_dir}/no-std-test-force-amo" \
                RUSTFLAGS="${target_rustflags} --cfg portable_atomic_force_amo" \
                x_cargo "${args[@]}" --release "$@"
              CARGO_TARGET_DIR="${target_dir}/no-std-test-zaamo" \
                RUSTFLAGS="${target_rustflags} -C target-feature=+zaamo" \
                x_cargo "${args[@]}" "$@"
              CARGO_TARGET_DIR="${target_dir}/no-std-test-zaamo" \
                RUSTFLAGS="${target_rustflags} -C target-feature=+zaamo" \
                x_cargo "${args[@]}" --release "$@"
            fi
            ;;
        esac
        # Support for Zabha extension requires LLVM 19+.
        if [[ "${llvm_version}" -ge 19 ]]; then
          CARGO_TARGET_DIR="${target_dir}/no-std-test-zabha" \
            RUSTFLAGS="${target_rustflags} -C target-feature=+zaamo,+zabha" \
            x_cargo "${args[@]}" "$@"
          CARGO_TARGET_DIR="${target_dir}/no-std-test-zabha" \
            RUSTFLAGS="${target_rustflags} -C target-feature=+zaamo,+zabha" \
            x_cargo "${args[@]}" --release "$@"
          CARGO_TARGET_DIR="${target_dir}/no-std-test-zacas" \
            RUSTFLAGS="${target_rustflags} -C target-feature=+zaamo,+zacas" \
            x_cargo "${args[@]}" "$@"
          CARGO_TARGET_DIR="${target_dir}/no-std-test-zacas" \
            RUSTFLAGS="${target_rustflags} -C target-feature=+zaamo,+zacas" \
            x_cargo "${args[@]}" --release "$@"
          CARGO_TARGET_DIR="${target_dir}/no-std-test-zabha-zacas" \
            RUSTFLAGS="${target_rustflags} -C target-feature=+zaamo,+zabha,+zacas" \
            x_cargo "${args[@]}" "$@"
          CARGO_TARGET_DIR="${target_dir}/no-std-test-zabha-zacas" \
            RUSTFLAGS="${target_rustflags} -C target-feature=+zaamo,+zabha,+zacas" \
            x_cargo "${args[@]}" --release "$@"
        fi
        ;;
      avr*)
        # Note: We cannot test everything at once due to size.
        # non-128-bit integers are covered by the run with the default feature.
        # integers can be grouped because they are small enough.
        # NB: Sync feature list with tests/avr/Cargo.toml
        for feature in i128,u128 f32,f64; do
          # CARGO_TARGET_DIR="${target_dir}/no-std-test" \
          #     RUSTFLAGS="${target_rustflags}" \
          #     x_cargo "${args[@]}" --no-default-features --features "${feature}" "$@"
          CARGO_TARGET_DIR="${target_dir}/no-std-test" \
            RUSTFLAGS="${target_rustflags}" \
            x_cargo "${args[@]}" --no-default-features --features "${feature}" --release "$@"
        done

        # Run with qemu-system-avr.
        subcmd=run
        export "CARGO_TARGET_${target_upper}_RUNNER"="${workspace_dir}/tools/runner.sh qemu-system ${target}"
        if [[ -z "${release}" ]]; then

          CARGO_TARGET_DIR="${target_dir}/no-std-test" \
            RUSTFLAGS="${target_rustflags} --cfg qemu" \
            x_cargo "${args[@]}" "$@"
        fi
        CARGO_TARGET_DIR="${target_dir}/no-std-test" \
          RUSTFLAGS="${target_rustflags} --cfg qemu" \
          x_cargo "${args[@]}" --release "$@"
        for feature in i128,u128 f32,f64; do
          # CARGO_TARGET_DIR="${target_dir}/no-std-test" \
          #     RUSTFLAGS="${target_rustflags} --cfg qemu" \
          #     x_cargo "${args[@]}" --no-default-features --features "${feature}" "$@"
          CARGO_TARGET_DIR="${target_dir}/no-std-test" \
            RUSTFLAGS="${target_rustflags} --cfg qemu" \
            x_cargo "${args[@]}" --no-default-features --features "${feature}" --release "$@"
        done

        # Run with wokwi-cli.
        # TODO(avr): run test with wokwi on CI
        if type -P "${WOKWI_CLI:-wokwi-cli}" >/dev/null; then
          subcmd=run
          setup_wokwi "${target}" "${test_dir}" "mega"
          if [[ -z "${release}" ]]; then
            CARGO_TARGET_DIR="${target_dir}/no-std-test" \
              RUSTFLAGS="${target_rustflags}" \
              x_cargo "${args[@]}" "$@"
          fi
          CARGO_TARGET_DIR="${target_dir}/no-std-test" \
            RUSTFLAGS="${target_rustflags}" \
            x_cargo "${args[@]}" --release "$@"
          for feature in i128,u128 f32,f64; do
            # CARGO_TARGET_DIR="${target_dir}/no-std-test" \
            #     RUSTFLAGS="${target_rustflags}" \
            #     x_cargo "${args[@]}" --no-default-features --features "${feature}" "$@"
            CARGO_TARGET_DIR="${target_dir}/no-std-test" \
              RUSTFLAGS="${target_rustflags}" \
              x_cargo "${args[@]}" --no-default-features --features "${feature}" --release "$@"
          done
          rmw=' -C target-feature=+rmw'
          case "${commit_date}" in
            # CARGO_ENCODED_RUSTFLAGS is available since Cargo 1.55.
            2020-12-25) rmw+=' --cfg portable_atomic_target_feature="rmw"' ;;
          esac
          if [[ -z "${release}" ]]; then
            CARGO_TARGET_DIR="${target_dir}/no-std-test-rmw" \
              RUSTFLAGS="${target_rustflags}${rmw}" \
              x_cargo "${args[@]}" "$@"
          fi
          CARGO_TARGET_DIR="${target_dir}/no-std-test-rmw" \
            RUSTFLAGS="${target_rustflags}${rmw}" \
            x_cargo "${args[@]}" --release "$@"
          for feature in i128,u128 f32,f64; do
            # CARGO_TARGET_DIR="${target_dir}/no-std-test-rmw" \
            #     RUSTFLAGS="${target_rustflags}${rmw}" \
            #     x_cargo "${args[@]}" --no-default-features --features "${feature}" "$@"
            CARGO_TARGET_DIR="${target_dir}/no-std-test-rmw" \
              RUSTFLAGS="${target_rustflags}${rmw}" \
              x_cargo "${args[@]}" --no-default-features --features "${feature}" --release "$@"
          done
        else
          info "no-std test for ${target} requires wokwi-cli (switched to build-only)"
        fi
        ;;
      msp430*)
        # Note: We cannot test everything at once due to size.
        # bool, ptr, isize, usize, i8, u8 are covered by the run with the default feature.
        # integers can be grouped because they are small enough.
        # NB: Sync feature list with tests/msp430/Cargo.toml
        for feature in i16,u16,i32,u32,i64,u64,i128,u128 f32 f64; do
          case "${feature}" in
            # TODO: LLVM segfault
            f32 | f64) continue ;;
          esac
          # CARGO_TARGET_DIR="${target_dir}/no-std-test" \
          #     RUSTFLAGS="${target_rustflags}" \
          #     x_cargo "${args[@]}" --no-default-features --features "${feature}" "$@"
          CARGO_TARGET_DIR="${target_dir}/no-std-test" \
            RUSTFLAGS="${target_rustflags}" \
            x_cargo "${args[@]}" --no-default-features --features "${feature}" --release "$@"
        done
        ;;
      xtensa-esp32-* | xtensa-esp32s3-*)
        CARGO_TARGET_DIR="${target_dir}/no-std-test-critical-section" \
          RUSTFLAGS="${target_rustflags}" \
          x_cargo "${args[@]}" --features portable-atomic/critical-section "$@"
        CARGO_TARGET_DIR="${target_dir}/no-std-test-critical-section" \
          RUSTFLAGS="${target_rustflags}" \
          x_cargo "${args[@]}" --release --features portable-atomic/critical-section "$@"
        ;;
    esac
  )
}

for target in "${targets[@]}"; do
  run "${target}"
done

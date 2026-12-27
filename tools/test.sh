#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
set -CeEuo pipefail
IFS=$'\n\t'
trap -- 's=$?; printf >&2 "%s\n" "${0##*/}:${LINENO}: \`${BASH_COMMAND}\` exit with ${s}"; exit ${s}' ERR
trap -- 'printf >&2 "%s\n" "${0##*/}: trapped SIGINT"; exit 1' SIGINT
CDPATH='' cd -P -- "$(dirname -- "$0")"/..

# USAGE:
#    ./tools/test.sh [+toolchain] [cargo_options]...
#    ./tools/test.sh [+toolchain] build|miri|valgrind|valgrind-cross [cargo_options]...

# NB: sync with:
# - docs.rs metadata in Cargo.toml
# - env.TEST_FEATURES in .github/workflows/ci.yml.
# - test_features list in tools/build.sh.
test_features="float,std,serde,critical-section"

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
  if [[ -n "${RUSTDOCFLAGS:-}" ]]; then
    printf '%s\n' "+ RUSTDOCFLAGS='${RUSTDOCFLAGS}' \\"
  fi
  if [[ -n "${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-}" ]]; then
    printf '%s\n' "+ CARGO_PROFILE_RELEASE_CODEGEN_UNITS='${CARGO_PROFILE_RELEASE_CODEGEN_UNITS}' \\"
  fi
  if [[ -n "${CARGO_PROFILE_RELEASE_LTO:-}" ]]; then
    printf '%s\n' "+ CARGO_PROFILE_RELEASE_LTO='${CARGO_PROFILE_RELEASE_LTO}' \\"
  fi
  if [[ "${cmd}" == "miri" ]] && [[ -n "${MIRIFLAGS:-}" ]]; then
    printf '%s\n' "+ MIRIFLAGS='${MIRIFLAGS}' \\"
  fi
  if type -P cargo-hack >/dev/null; then
    x "${cargo}" ${pre_args[@]+"${pre_args[@]}"} hack "$@"
  else
    x "${cargo}" ${pre_args[@]+"${pre_args[@]}"} "$@"
  fi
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

pre_args=()
if [[ "${1:-}" == "+"* ]]; then
  pre_args+=("$1")
  shift
fi
cmd='test'
case "${1:-}" in
  build | miri | valgrind | valgrind-cross)
    cmd="$1"
    shift
    ;;
esac
target=''
target_flags=()
build_std=()
release=()
tests=()
cargo_options=()
rest_cargo_options=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --)
      rest_cargo_options=("$@")
      break
      ;;
    --target)
      if [[ -n "${target}" ]]; then
        bail "multiple --target option"
      fi
      shift
      target="$1"
      ;;
    --target=*)
      if [[ -n "${target}" ]]; then
        bail "multiple --target option"
      fi
      target="${1#--target=}"
      ;;
    --tests) tests=("$1") ;;
    -Z*)
      arg="$1"
      case "${arg}" in
        -Z)
          shift
          arg="$1"
          ;;
        -Z*) arg="${arg#-Z}" ;;
      esac
      case "${arg}" in
        build-std | build-std=*)
          if [[ ${#build_std[@]} -gt 0 ]]; then
            bail "multiple -Z build-std option"
          fi
          build_std=(-Z "${arg}")
          ;;
        *) cargo_options+=(-Z "${arg}") ;;
      esac
      ;;
    -r | --release) release=(--release) ;;
    *) cargo_options+=("$1") ;;
  esac
  shift
done

cargo="${cargo:-cargo}"
if type -P rustup >/dev/null; then
  rustup_target_list=$(rustup ${pre_args[@]+"${pre_args[@]}"} target list | cut -d' ' -f1)
fi
rustc_target_list=$(rustc ${pre_args[@]+"${pre_args[@]}"} --print target-list)
rustc_version=$(rustc ${pre_args[@]+"${pre_args[@]}"} -vV | grep -E '^release:' | cut -d' ' -f2)
rustc_minor_version="${rustc_version#*.}"
rustc_minor_version="${rustc_minor_version%%.*}"
commit_date=$(rustc ${pre_args[@]+"${pre_args[@]}"} -vV | grep -E '^commit-date:' | cut -d' ' -f2)
host=$(rustc ${pre_args[@]+"${pre_args[@]}"} -vV | grep -E '^host:' | cut -d' ' -f2)
workspace_dir="${PWD}"
target_dir="${workspace_dir}/target"
nightly=''
if [[ "${rustc_version}" =~ nightly|dev ]]; then
  nightly=1
  if type -P rustup >/dev/null; then
    retry rustup ${pre_args[@]+"${pre_args[@]}"} component add rust-src &>/dev/null
  fi
fi
export RUST_TEST_THREADS=1
export PORTABLE_ATOMIC_DENY_WARNINGS=1

args=()
if [[ -z "${target}" ]] && [[ ${#build_std[@]} -gt 0 ]]; then
  target="${target:-"${host}"}"
fi
if [[ -n "${target}" ]]; then
  if ! grep -Fxq -- "${target}" <<<"${rustc_target_list}" || [[ -f "target-specs/${target}.json" ]]; then
    if [[ ! -f "target-specs/${target}.json" ]]; then
      bail "target '${target}' not available on ${rustc_version}"
    fi
    if grep -Fq json-target-spec < <(cargo ${pre_args[@]+"${pre_args[@]}"} -Z help || true); then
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
    target_flags=(--target "${target}")
  fi
  args+=("${target_flags[@]}")
  if type -P rustup >/dev/null; then
    if grep -Fxq -- "${target}" <<<"${rustup_target_list}"; then
      retry rustup ${pre_args[@]+"${pre_args[@]}"} target add "${target}" &>/dev/null
    elif [[ -n "${nightly}" ]]; then
      if [[ ${#build_std[@]} -eq 0 ]]; then
        build_std=(-Z build-std)
      fi
    else
      bail "target '${target}' requires nightly compiler"
    fi
  fi
fi
if [[ "${cmd}" == "build"* ]]; then
  args+=(--features "${test_features}")
elif type -P cargo-hack >/dev/null; then
  args+=(--features "${test_features}" --ignore-unknown-features)
elif [[ -n "${CI:-}" ]]; then
  bail "cargo-hack is required"
else
  printf >&2 'warning: cargo-hack is required to run full tests\n'
  args+=(--features "${test_features}")
fi
case "${cmd}" in
  build*) ;;
  *) args+=(--workspace --exclude bench) ;;
esac
target="${target:-"${host}"}"
target_lower="${target//-/_}"
target_lower="${target_lower//./_}"
target_upper=$(tr '[:lower:]' '[:upper:]' <<<"${target_lower}")
randomize_layout=' -Z randomize-layout'
cranelift=''
gcc=''
if [[ "${RUSTFLAGS:-}" =~ -Z\ *codegen-backend=cranelift ]]; then
  cranelift=1
  retry rustup ${pre_args[@]+"${pre_args[@]}"} component add rustc-codegen-cranelift-preview &>/dev/null
elif [[ "${RUSTFLAGS:-}" =~ -Z\ *codegen-backend=gcc ]]; then
  gcc=1
  retry rustup ${pre_args[@]+"${pre_args[@]}"} component add rustc-codegen-gcc-preview "gcc-${target}-preview" &>/dev/null
else
  case "$(basename -- "${cargo%.exe}")" in
    cargo-clif) cranelift=1 ;;
  esac
fi
if [[ -n "${cranelift}" ]] || [[ -n "${gcc}" ]]; then
  # panic=unwind is not supported yet.
  # https://github.com/rust-lang/rustc_codegen_cranelift#not-yet-supported
  flags=' -C panic=abort -Z panic_abort_tests'
  export RUSTFLAGS="${RUSTFLAGS:-}${flags}"
  export RUSTDOCFLAGS="${RUSTDOCFLAGS:-}${flags}"
fi

case "${cmd}" in
  *valgrind*)
    # TODO: always pass randomize-layout
    export RUSTFLAGS="${RUSTFLAGS:-} --cfg valgrind"
    export RUSTDOCFLAGS="${RUSTDOCFLAGS:-} --cfg valgrind"
    ;;
esac
case "${cmd}" in
  build*)
    args+=(--no-run ${release[@]+"${release[@]}"})
    x_cargo test ${build_std[@]+"${build_std[@]}"} ${cargo_options[@]+"${cargo_options[@]}"} "${args[@]}" >&2
    manifest_path=$(cargo ${pre_args[@]+"${pre_args[@]}"} locate-project --message-format=plain)
    binary_path=$(
      "${cargo}" ${pre_args[@]+"${pre_args[@]}"} test ${build_std[@]+"${build_std[@]}"} ${cargo_options[@]+"${cargo_options[@]}"} "${args[@]}" -q --message-format=json \
        | jq -r --arg manifest_path "${manifest_path}" 'select(.manifest_path == $manifest_path) | if .executable then .executable else empty end'
    )
    printf '%s\n' "${binary_path}"
    exit 0
    ;;
  miri)
    retry rustup ${pre_args[@]+"${pre_args[@]}"} component add miri &>/dev/null
    miriflags="${MIRIFLAGS:-}"
    for flag in -Zmiri-strict-provenance -Zmiri-symbolic-alignment-check -Zmiri-disable-isolation; do
      if [[ " ${miriflags} " != *" ${flag} "* ]]; then
        miriflags+=" ${flag}"
      fi
    done
    export MIRIFLAGS="${miriflags}"
    export RUSTFLAGS="${RUSTFLAGS:-}${randomize_layout}"
    export RUSTDOCFLAGS="${RUSTDOCFLAGS:-}${randomize_layout}"
    export QUICKCHECK_TESTS=10
    x_cargo miri test ${cargo_options[@]+"${cargo_options[@]}"} "${args[@]}" ${rest_cargo_options[@]+"${rest_cargo_options[@]}"}
    exit 0
    ;;
  valgrind)
    # Refs: https://valgrind.org/docs/manual/mc-manual.html
    # See also https://wiki.wxwidgets.org/Valgrind_Suppression_File_Howto for suppression file.
    # NB: Sync with valgrind-cross case.
    valgrind="valgrind -v --error-exitcode=1 --error-limit=no --leak-check=full --track-origins=yes --fair-sched=yes --gen-suppressions=all"
    supp="${workspace_dir}/tools/valgrind/${target%%-*}.supp"
    if [[ -f "${supp}" ]]; then
      valgrind+=" --suppressions=${supp}"
    fi
    export "CARGO_TARGET_${target_upper}_RUNNER"="${valgrind}"
    # doctest on Valgrind is very slow
    if [[ ${#tests[@]} -eq 0 ]]; then
      tests=(--tests)
    fi
    ;;
  valgrind-cross)
    export RUSTFLAGS="${RUSTFLAGS:-} --cfg valgrind_cross"
    export RUSTDOCFLAGS="${RUSTDOCFLAGS:-} --cfg valgrind_cross"
    # Refs: https://valgrind.org/docs/manual/mc-manual.html
    # See also https://wiki.wxwidgets.org/Valgrind_Suppression_File_Howto for suppression file.
    # NB: Sync with valgrind case.
    valgrind="valgrind -v --error-exitcode=1 --error-limit=no --leak-check=full --track-origins=yes --fair-sched=yes --gen-suppressions=all"
    supp="${workspace_dir}/tools/valgrind/${target%%-*}.supp"
    if [[ -f "${supp}" ]]; then
      valgrind+=" --suppressions=${supp}"
    fi
    args+=(--exclude api-test)
    # https://github.com/taiki-e/setup-cross-toolchain-action#valgrind-runner
    valgrind_version='3.28.1'
    case "${target}" in
      arm*hf | thumb*hf) arch=armhf ;;
      arm* | thumb*) arch=arm ;;
      loongarch64*)
        arch=loong64
        valgrind_version=3.27.0.GIT
        # Rebuild std because this Valgrind fork does not support LSX instructions.
        export RUSTFLAGS="${RUSTFLAGS} -C target-feature=-lsx"
        if [[ ${#build_std[@]} -eq 0 ]]; then
          build_std=(-Z build-std)
        fi
        ;;
      mipsel-*) arch=mipsle ;;
      mips64el-*) arch=mips64le ;;
      powerpc-*) arch=ppc ;;
      powerpc64-*) arch=ppc64 ;;
      powerpc64le-*) arch=ppc64le ;;
      riscv64*) arch=riscv64 ;;
      s390x*) arch=s390x ;;
      *) bail "unrecognized target for valgrind-cross: ${target}" ;;
    esac
    mkdir -p -- tmp
    # Workaround for false positive with sub-word arithmetic on pre-v8 PowerPC and s390x.
    case "${arch}" in
      ppc) valgrind+=" --expensive-definedness-checks=yes" ;;
      ppc64)
        if [[ ! "${RUSTFLAGS:-}" =~ target-cpu=pwr([8-9]|[1-9][0-9]) ]]; then
          valgrind+=" --expensive-definedness-checks=yes"
        fi
        ;;
      ppc64le)
        if [[ "${RUSTFLAGS:-}" == *'target-cpu='* ]] && [[ ! "${RUSTFLAGS:-}" =~ target-cpu=pwr([8-9]|[1-9][0-9]) ]]; then
          valgrind+=" --expensive-definedness-checks=yes"
        fi
        ;;
      s390x)
        if [[ "${RUSTFLAGS:-}" =~ target-cpu=(z15|arch13) ]]; then
          valgrind+=" --expensive-definedness-checks=yes"
        fi
        ;;
    esac
    # --privileged is for better performance.
    cat >|tmp/valgrind-cross <<EOF
#!/usr/bin/env bash
set -CeEuxo pipefail
docker run --rm --init --user "$(id -u):$(id -g)" \\
  --privileged \\
  --mount type=bind,source=${workspace_dir},target=${workspace_dir} --workdir ${workspace_dir} \\
  -e CI -e GITHUB_ACTIONS -e RUST_BACKTRACE -e RUST_TEST_THREADS \\
  -e PORTABLE_ATOMIC_DENY_WARNINGS \\
  --platform=linux/${arch} ghcr.io/taiki-e/valgrind:${valgrind_version}-${arch}-cross \\
  ${valgrind} "\$@"
EOF
    chmod +x ./tmp/valgrind-cross
    export "CARGO_TARGET_${target_upper}_RUNNER"="${workspace_dir}/tmp/valgrind-cross"
    # Skip debug mode because it's slow.
    release=(--release)
    # doctest on Valgrind is very slow
    if [[ ${#tests[@]} -eq 0 ]]; then
      tests=(--tests)
    fi
    ;;
  test) ;;
  *) bail "unrecognized command '${cmd}'" ;;
esac

run() {
  local runner_var="CARGO_TARGET_${target_upper}_RUNNER"
  # Use merged doctests stabilized for 2024 edition on nightly.
  # https://github.com/rust-lang/rust/pull/149565
  if [[ -n "${nightly}" && ${rustc_minor_version} -gt 94 ]]; then
    export RUSTDOCFLAGS="${RUSTDOCFLAGS} -Z unstable-options --merge-doctests=yes"
  elif [[ ${#tests[@]} -eq 0 && "${!runner_var:-}" == *qemu* ]]; then
    # Unmerged doctests on QEMU is slow.
    tests=(--tests)
  fi

  if [[ ${#release[@]} -eq 0 ]]; then
    x_cargo test ${build_std[@]+"${build_std[@]}"} ${tests[@]+"${tests[@]}"} "$@"
  fi

  # release mode + doctests is slow on some platforms (probably related to the fact that they compile binaries for each example)
  x_cargo test ${build_std[@]+"${build_std[@]}"} --release --tests "$@"

  if [[ -n "${cranelift}" ]] || [[ -n "${gcc}" ]]; then
    return # LTO is not supported
  fi

  CARGO_TARGET_DIR="${target_dir}/fat-lto" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
    CARGO_PROFILE_RELEASE_LTO=fat \
    x_cargo test ${build_std[@]+"${build_std[@]}"} --release --tests "$@"

  if [[ "${cmd}" != 'test' || -z "${nightly}" || "${cargo}" != 'cargo' ]] \
    || [[ ${rustc_minor_version} -lt 66 ]]; then
    return
  fi
  case "${target}" in
    # The sanitizer targets have their own standard library configuration.
    *-linux-gnuasan | *-linux-gnumsan | *-linux-gnutsan) return ;;
    arm64ec-pc-windows-msvc)
      if [[ ${rustc_minor_version} -lt 84 ]]; then
        # LINK : fatal error LNK1000: unknown error at 00007FF6ABEA2DE8; consult documentation for technical support options
        return
      fi
      ;;
  esac

  local extra_args=(-Z build-std)
  if [[ ${#build_std[@]} -gt 0 ]]; then
    extra_args=("${build_std[@]}")
  fi
  if [[ ${#target_flags[@]} -eq 0 ]]; then
    extra_args+=(--target "${host}")
  fi
  # https://github.com/RalfJung/cargo-careful/blob/v0.4.10/src/main.rs#L15
  local checks='-C debug-assertions=on -Z extra-const-ub-checks -Z strict-init-checks --cfg careful'
  local developer_dir
  if [[ "${host}" == *-darwin* && "${target}" == *-darwin* ]] && developer_dir=$(xcode-select --print-path); then
    local checker="${developer_dir}/usr/lib/libMainThreadChecker.dylib"
    if [[ -f "${checker}" ]]; then
      extra_args+=(--config "env.DYLD_INSERT_LIBRARIES='${checker}'")
    fi
  fi
  local flags="${randomize_layout}"
  case "${target}" in
    # Since nightly-2022-12-23, -Z build-std + -Z randomize-layout + release mode on Windows
    # sometimes causes segfault in build script or proc-macro.
    *-windows-*) flags='' ;;
    *-linux-musl*) flags+=" -C target-feature=-crt-static" ;;
  esac
  CARGO_TARGET_DIR="${target_dir}/careful" \
    RUSTFLAGS="${checks} ${RUSTFLAGS:-}${flags}" \
    RUSTDOCFLAGS="${checks} ${RUSTDOCFLAGS:-}${flags}" \
    x_cargo test "${extra_args[@]}" ${release[@]+"${release[@]}"} ${tests[@]+"${tests[@]}"} "$@"
}

run ${cargo_options[@]+"${cargo_options[@]}"} "${args[@]}" ${rest_cargo_options[@]+"${rest_cargo_options[@]}"}

#!/usr/bin/env bash
# Temporary benchmark. Usage: run.sh causes | run.sh suite
set -euo pipefail

packages=(-p web-doctor -p axum-doctor -p web-doctor-core --all-features --locked)
test_targets=(--lib --bins --tests)
system=$(cd "$(dirname "$0")" && pwd)/system.ps1
out=target/bench
mkdir -p "$out" target/tmp
summary=${GITHUB_STEP_SUMMARY:-$out/summary.md}

windows=false
exe=
if [[ ${OS:-} == Windows_NT ]]; then
  windows=true
  exe=.exe
fi
native() { if $windows; then cygpath -wa "$1"; else echo "$PWD/$1"; fi; }

export RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-stable}
REAL_CARGO=$(rustup which cargo)
export REAL_CARGO

# Prints a TSV file in the log and as a Markdown table in the job summary.
report() {
  echo "== $1"
  awk -F'\t' '
    NR == FNR { for (i = 1; i <= NF; i++) if (length($i) > width[i]) width[i] = length($i); next }
    { for (i = 1; i < NF; i++) printf "%-" width[i] + 2 "s", $i; print $NF }
  ' "$2" "$2"
  {
    echo "### $1 on ${RUNNER_OS:-local}"
    echo
    awk -F'\t' '{ gsub(/\t/, " | "); print "| " $0 " |" }
      NR == 1 { gsub(/[^|]+/, " --- "); print "|" $0 "|" }' "$2"
    echo
  } >> "$summary"
}

causes() {
  echo 'fn main() {}' > "$out/trivial.rs"
  rustc -O -o "$out/trivial$exe" "$out/trivial.rs"
  if $windows; then
    rustc -O -C target-feature=+crt-static -o "$out/trivial_static$exe" "$out/trivial.rs"
  else
    cp "$out/trivial" "$out/trivial_static"
  fi
  cargo build -p axum-doctor --all-features --locked --bins --example windows_root_cause

  TRIVIAL=$(native "$out/trivial$exe")
  TRIVIAL_STATIC=$(native "$out/trivial_static$exe")
  BENCH_TARGET=$(native target/tmp)
  if $windows; then
    BENCH_DIRS="$(cygpath -wa "$TEMP");$BENCH_TARGET;C:\\bench;D:\\bench"
    pwsh -NoProfile -File "$system" describe
  else
    BENCH_DIRS="${TMPDIR:-/tmp}:$BENCH_TARGET"
  fi
  export TRIVIAL TRIVIAL_STATIC BENCH_TARGET BENCH_DIRS
  "target/debug/examples/windows_root_cause$exe" > "$out/causes.tsv"
  report "Causes" "$out/causes.tsv"

  if $windows; then
    pwsh -NoProfile -File "$system" cpu "$REAL_CARGO" "$TRIVIAL" > "$out/cpu.tsv"
    report "CPU time of one process" "$out/cpu.tsv"
    if command -v objdump > /dev/null; then
      for file in "$REAL_CARGO" "$TRIVIAL" target/debug/cargo-axum-doctor.exe; do
        echo "== DLLs of $file, $(stat -c %s "$file") bytes"
        objdump -p "$file" | sed -n 's/.*DLL Name: //p' | sort -fu | paste -sd' ' - || true
      done
    fi
  else
    grep -m1 'model name' /proc/cpuinfo 2> /dev/null || true
    TIMEFORMAT='%R wall, %U user, %S system'
    echo "== seconds for 100 runs of cargo metadata --no-deps of this repo"
    time for ((i = 0; i < 100; i++)); do
      "$REAL_CARGO" metadata --no-deps --format-version=1 > /dev/null
    done
    echo "== seconds for 100 runs of the trivial exe"
    time for ((i = 0; i < 100; i++)); do "$TRIVIAL"; done
  fi
}

# Writes the CPU seconds that all processors have spent so far.
cpu_state() {
  if $windows; then
    pwsh -NoProfile -File "$system" snapshot > "$1"
  elif [[ -r /proc/stat ]]; then
    awk '$1 == "cpu" {
      printf "user\t%.2f\nkernel\t%.2f\nidle\t%.2f\n", ($2 + $3) / 100, ($4 + $7 + $8) / 100, ($5 + $6) / 100
    }' /proc/stat > "$1"
  else
    printf 'user\t0\nkernel\t0\nidle\t0\n' > "$1"
  fi
}

suite_run() {
  local name=$1 start end
  shift
  cpu_state "$out/before.tsv"
  start=$(date +%s%N)
  if ! "$@" > "$out/run.log" 2>&1; then
    tail -60 "$out/run.log"
    printf '%s\tFAILED\t\t\t\t\n' "$name" >> "$out/suite.tsv"
    return
  fi
  end=$(date +%s%N)
  cpu_state "$out/after.tsv"
  grep -aE 'Summary|^test result' "$out/run.log" | sed "s/^ */$name: /"
  awk -F'\t' -v name="$name" -v ns=$((end - start)) '
    NR == FNR { before[$1] = $2; next }
    { spent = $2 - before[$1] }
    $1 == "user" || $1 == "kernel" || $1 == "idle" { cpu[$1] = spent; next }
    spent >= 0.3 { others = others sprintf("%s %.1f, ", $1, spent) }
    END { printf "%s\t%.2f\t%.1f\t%.1f\t%.1f\t%s\n", name, ns / 1e9, cpu["user"], cpu["kernel"], cpu["idle"], others }
  ' "$out/before.tsv" "$out/after.tsv" >> "$out/suite.tsv"
}

suite() {
  local real_bin
  cargo nextest run "${packages[@]}" --no-run
  cargo test "${packages[@]}" --no-run "${test_targets[@]}"
  cargo nextest run -p axum-doctor --all-features --locked \
    --example windows_root_cause --no-capture 2>&1 | grep 'test env'
  if $windows; then pwsh -NoProfile -File "$system" describe; fi

  real_bin=$(dirname "$(if $windows; then cygpath -u "$REAL_CARGO"; else echo "$REAL_CARGO"; fi)")
  printf 'run\twall s\tuser s\tkernel s\tidle s\tlong-lived processes, CPU s\n' > "$out/suite.tsv"
  for round in 1 2; do
    suite_run "$round nextest" cargo nextest run "${packages[@]}"
    suite_run "$round nextest, toolchain bin first in PATH" \
      env "PATH=$real_bin:$PATH" cargo nextest run "${packages[@]}"
    suite_run "$round cargo test" cargo test "${packages[@]}" --no-fail-fast "${test_targets[@]}"
  done
  report "Suite" "$out/suite.tsv"
}

case ${1:-} in
  causes | suite) "$1" ;;
  *) echo "usage: run.sh causes | suite" >&2 && exit 2 ;;
esac

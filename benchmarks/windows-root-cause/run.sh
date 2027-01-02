#!/usr/bin/env bash
# Temporary benchmark: measures the causes, the suite and every process of it on one machine.
set -euo pipefail

packages=(-p web-doctor -p axum-doctor -p web-doctor-core --all-features --locked)
here=$(cd "$(dirname "$0")" && pwd)
out=target/bench
mkdir -p "$out" target/tmp

windows=false
exe=
if [[ ${OS:-} == Windows_NT ]]; then
  windows=true
  exe=.exe
fi
native() { if $windows; then cygpath -wa "$1"; else echo "$PWD/$1"; fi; }
system() { pwsh -NoProfile -File "$here/system.ps1" "$@"; }

export RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-stable}
REAL_CARGO=$(rustup which cargo)
export REAL_CARGO

align() {
  awk -F'\t' '
    NR == FNR { for (i = 1; i <= NF; i++) if (length($i) > width[i]) width[i] = length($i); next }
    { for (i = 1; i < NF; i++) printf "%-" width[i] + 2 "s", $i; print $NF }
  ' "$1" "$1"
}

causes() {
  echo 'fn main() {}' > "$out/trivial.rs"
  rustc -O -o "$out/trivial$exe" "$out/trivial.rs"
  cp "$out/trivial$exe" "$out/trivial_static$exe"
  TRIVIAL=$(native "$out/trivial$exe")
  TRIVIAL_STATIC=$(native "$out/trivial_static$exe")
  BENCH_TARGET=$(native target/tmp)
  export TRIVIAL TRIVIAL_STATIC BENCH_TARGET
  export BENCH_DIRS=$BENCH_TARGET BENCH_N=${BENCH_N:-30}
  echo "== Causes"
  "target/debug/examples/windows_root_cause$exe" > "$out/causes.tsv"
  align "$out/causes.tsv"
}

# Writes the CPU seconds that all processors have spent so far.
cpu_state() {
  if $windows; then
    system snapshot > "$1"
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
  "$@" cargo nextest run "${packages[@]}" > "$out/run.log" 2>&1 || { tail -60 "$out/run.log"; return 1; }
  end=$(date +%s%N)
  cpu_state "$out/after.tsv"
  awk -F'\t' -v name="$name" -v ns=$((end - start)) '
    NR == FNR { before[$1] = $2; next }
    { cpu[$1] = $2 - before[$1] }
    END { printf "%s\t%.2f\t%.1f\t%.1f\t%.1f\n", name, ns / 1e9, cpu["user"], cpu["kernel"], cpu["idle"] }
  ' "$out/before.tsv" "$out/after.tsv" >> "$out/suite.tsv"
}

traced_suite() {
  local directory tracer
  if $windows; then
    directory=$(native "$out")
    system trace-start "$directory"
    suite_run "traced"
    system trace-stop "$directory"
    # These samples show the format if the summary below cannot read it.
    touch "$out/commands.csv"
    head -1 "$out/commands.csv"
    grep -m1 '^ *Process, *Start' "$out/commands.csv" || true
    grep -m1 'EventID[^<]*>2<' "$out/processes.xml" || head -2 "$out/processes.xml"
    python "$here/processes.py" "$out/processes.xml" "$out/commands.csv"
  elif command -v bpftrace > /dev/null; then
    sudo bpftrace -o "$out/processes.tsv" "$here/processes.bt" &
    tracer=$!
    sleep 5
    suite_run "traced"
    sudo pkill -INT -x bpftrace
    wait "$tracer" || true
    sudo chmod a+r "$out/processes.tsv"
    python3 "$here/processes.py" "$out/processes.tsv"
  fi
}

# Samples the CPU, so kernel time can be split by driver. Needs the Windows Performance Toolkit.
profiled_suite() {
  local directory
  directory=$(native "$out")
  if ! system profile-start "$directory"; then return; fi
  suite_run "profiled"
  system profile-stop "$directory"
  echo "== CPU samples by process and module"
  head -150 "$out/profile.txt"
}

if $windows; then system describe; else grep -m1 'model name' /proc/cpuinfo || true; fi
cargo nextest run "${packages[@]}" --no-run
cargo build -p axum-doctor --all-features --locked --bins --example windows_root_cause
causes

printf 'run\twall s\tuser s\tkernel s\tidle s\n' > "$out/suite.tsv"
if $windows; then
  mkdir -p /d/suite-temp
  # shellcheck disable=SC2016
  env 'TEMP=D:\suite-temp' pwsh -NoProfile -Command '"== TEMP on D: gives $env:TEMP"'
  on_d=(env 'TEMP=D:\suite-temp' 'TMP=D:\suite-temp')
  suite_run "1 TEMP on C:"
  suite_run "2 TEMP on D:" "${on_d[@]}"
  suite_run "3 TEMP on D:" "${on_d[@]}"
  suite_run "4 TEMP on C:"
else
  suite_run "1"
  suite_run "2"
fi
traced_suite
if $windows; then profiled_suite || echo "profiling failed"; fi
echo "== Suite"
align "$out/suite.tsv" | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"

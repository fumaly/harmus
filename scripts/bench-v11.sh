#!/usr/bin/env bash
# Reproducible benchmarks for Harmus.
#
#   bash scripts/bench-v11.sh                                  # current tree
#   HARMUS_BASE=/path/to/v1.0.0 bash scripts/bench-v11.sh      # compare with v1.0.0
#
# Everything here is local and deterministic: no network, no API key, no model
# provider. CLI timings are the average of HARMUS_BENCH_RUNS runs after one
# warm-up run; in-process numbers are the median of three runs of
# `examples/bench`.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RUNS="${HARMUS_BENCH_RUNS:-5}"
FIXTURE="${HARMUS_BENCH_FIXTURE:-$(mktemp -d)}"
OWN_FIXTURE=0

cleanup() {
  if [ "$OWN_FIXTURE" = "1" ]; then
    rm -rf "$FIXTURE"
  fi
}
trap cleanup EXIT

# Average milliseconds per run of a command, after one warm-up run.
time_avg_ms() {
  local reps="$1"
  shift
  python3 - "$reps" "$@" <<'PY'
import subprocess
import sys
import time

reps = int(sys.argv[1])
cmd = sys.argv[2:]
run = dict(stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
subprocess.run(cmd, **run)
start = time.perf_counter()
for _ in range(reps):
    subprocess.run(cmd, **run)
print(f"{(time.perf_counter() - start) * 1000 / reps:.2f}")
PY
}

# Median of each metric across repeated runs of the in-process benchmark.
bench_medians() {
  local bench="$1"
  local reps="$2"
  local tmp
  tmp="$(mktemp)"
  for _ in $(seq "$reps"); do
    "$bench" "$FIXTURE" >>"$tmp"
  done
  python3 - "$tmp" <<'PY'
import statistics
import sys
from collections import defaultdict

values = defaultdict(list)
with open(sys.argv[1]) as handle:
    for line in handle:
        parts = line.split()
        if len(parts) < 3:
            continue
        try:
            value = float(parts[-2])
        except ValueError:
            continue
        values[" ".join(parts[:-2])].append(value)
for name in sorted(values):
    print(f"  {name:<18} {statistics.median(values[name]):8.2f} ms")
PY
  rm -f "$tmp"
}

build_fixture() {
  if [ -z "${HARMUS_BENCH_FIXTURE:-}" ]; then
    OWN_FIXTURE=1
  fi
  mkdir -p "$FIXTURE/src"
  printf '[package]\nname = "bench-fixture"\nversion = "0.1.0"\n' >"$FIXTURE/Cargo.toml"
  for i in $(seq 1 400); do
    {
      echo "pub mod module_$i {"
      echo "    pub fn compute_$i(input: u64) -> u64 {"
      echo "        input.wrapping_mul($i)"
      echo "    }"
      echo "    pub struct State$i { pub value: u64 }"
      echo "}"
    } >"$FIXTURE/src/module_$i.rs"
  done
}

report_tree() {
  local label="$1" tree="$2" bin bench
  echo "== $label =="
  ( cd "$tree/crates" && cargo build --release -p harmus-core >/dev/null 2>&1 )
  bin="$tree/crates/target/release"
  if [ ! -x "$bin/harmus-core" ]; then
    echo "  ! $bin/harmus-core was not built; skipping $label"
    echo
    return
  fi
  ( cd "$tree/crates" && cargo build --release -p harmus-core --example bench >/dev/null 2>&1 ) || true
  bench="$bin/examples/bench"

  printf '  %-18s %8s ms\n' "startup" "$(time_avg_ms "$RUNS" "$bin/harmus-core" version)"

  rm -rf "$FIXTURE/.harmus"
  "$bin/harmus-core" index --cwd "$FIXTURE" >/dev/null 2>&1 || true
  printf '  %-18s %8s ms\n' "index warm" "$(time_avg_ms "$RUNS" "$bin/harmus-core" index --cwd "$FIXTURE")"
  printf '  %-18s %8s ms\n' "index rebuild" "$(time_avg_ms "$RUNS" "$bin/harmus-core" index --refresh --cwd "$FIXTURE")"

  if [ -x "$bench" ]; then
    bench_medians "$bench" 3
  fi

  if "$bin/harmus-core" modes --json --cwd "$FIXTURE" >/dev/null 2>&1; then
    printf '  %-18s %8s ms\n' "modes" "$(time_avg_ms "$RUNS" "$bin/harmus-core" modes --json --cwd "$FIXTURE")"
  fi
  if "$bin/harmus-core" answer "where is compute_1 implemented?" --cwd "$FIXTURE" >/dev/null 2>&1; then
    printf '  %-18s %8s ms\n' "answer (where)" "$(time_avg_ms "$RUNS" "$bin/harmus-core" answer "where is compute_1 implemented?" --cwd "$FIXTURE")"
    printf '  %-18s %8s ms\n' "answer (tests)" "$(time_avg_ms "$RUNS" "$bin/harmus-core" answer "which tests cover compute_1?" --cwd "$FIXTURE")"
    printf '  %-18s %8s ms\n' "answer (impact)" "$(time_avg_ms "$RUNS" "$bin/harmus-core" answer "what could break if compute_1 changes?" --cwd "$FIXTURE")"
  fi
  echo
}

build_fixture

if [ -n "${HARMUS_BASE:-}" ]; then
  report_tree "v1.0.0 baseline ($HARMUS_BASE)" "$HARMUS_BASE"
fi
report_tree "current tree ($ROOT)" "$ROOT"

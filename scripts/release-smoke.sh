#!/usr/bin/env sh
# M8.2.01: build on a clean host. Copies the sources (never target/, _cache/ or
# worktrees) to a fresh directory, builds the toolchain there with a clean
# target dir and a scrubbed environment, then creates and builds a sample
# package with the resulting binary. Dev-environment leakage (AE_* variables,
# a stale target dir, a cached compiler) fails the smoke test.
set -eu

repo=$(cd "$(dirname "$0")/.." && pwd)
scratch=$(mktemp -d "${TMPDIR:-/tmp}/ae-release-smoke.XXXXXX")
trap 'rm -rf "$scratch"' EXIT

echo "smoke: copying sources to $scratch/src"
mkdir -p "$scratch/src"
( cd "$repo" && git archive HEAD ) | tar -x -C "$scratch/src"

echo "smoke: building the toolchain with a clean environment"
(
  cd "$scratch/src"
  # Scrub the development environment: no pre-set target dir, no backend or
  # cache overrides, no allocator limits.
  env -u AE_BACKEND -u AE_CC -u AE_CACHE_LIMIT -u AE_ALLOC_LIMIT -u AE_ROUTE_REPORT \
      -u CARGO_TARGET_DIR -u RUSTFLAGS \
      CARGO_TARGET_DIR="$scratch/target" \
      cargo build --release --locked
)

echo "smoke: creating and building a sample package"
ae="$scratch/target/release/ae"
if [ ! -x "$ae" ]; then ae="$scratch/target/release/ae.exe"; fi
"$ae" new "$scratch/sample"
(
  cd "$scratch/sample"
  env -u AE_BACKEND -u AE_CC -u AE_CACHE_LIMIT -u AE_ALLOC_LIMIT -u AE_ROUTE_REPORT \
      "$ae" build -o sample-bin
)
out=$("$scratch/sample/sample-bin")
if [ "$out" != "Hello, ae!" ]; then
  echo "smoke: sample printed '$out', expected 'Hello, ae!'" >&2
  exit 1
fi
echo "smoke: ok"

#!/usr/bin/env sh
# M8.2.03: exercise a rollback. Builds the toolchain from a pinned older ref
# and from HEAD, creates a package with the newer one, builds it, then rebuilds
# the same project with the older one and requires identical output — the
# "install the previous release after the candidate" check, using git refs as
# the release artifacts.
set -eu

old_ref=${1:-}
if [ -z "$old_ref" ]; then
  echo "usage: sh scripts/rollback-smoke.sh <older-ref>" >&2
  exit 2
fi

repo=$(cd "$(dirname "$0")/.." && pwd)
scratch=$(mktemp -d "${TMPDIR:-/tmp}/ae-rollback.XXXXXX")
trap 'rm -rf "$scratch"' EXIT

echo "rollback: building the older toolchain ($old_ref)"
mkdir -p "$scratch/old"
( cd "$repo" && git archive "$old_ref" ) | tar -x -C "$scratch/old"
( cd "$scratch/old" && CARGO_TARGET_DIR="$scratch/old/target" cargo build --release --locked >/dev/null )
old_ae="$scratch/old/target/release/ae"
[ -x "$old_ae" ] || old_ae="$scratch/old/target/release/ae.exe"

echo "rollback: building the candidate toolchain (HEAD)"
# A dedicated target dir keeps the candidate out of the configured cache and
# makes its location predictable.
( cd "$repo" && CARGO_TARGET_DIR="$scratch/new-target" cargo build --release --locked >/dev/null )
new_ae="$scratch/new-target/release/ae"
[ -x "$new_ae" ] || new_ae="$scratch/new-target/release/ae.exe"

echo "rollback: creating the project with the candidate"
"$new_ae" new "$scratch/project" >/dev/null
( cd "$scratch/project" && "$new_ae" build -o candidate-bin >/dev/null )
candidate=$("$scratch/project/candidate-bin")
( cd "$scratch/project" && "$old_ae" build -o rollback-bin >/dev/null )
rollback=$("$scratch/project/rollback-bin")
if [ "$candidate" != "$rollback" ]; then
  echo "rollback: candidate printed '$candidate', previous release printed '$rollback'" >&2
  exit 1
fi
echo "rollback: ok ($candidate)"

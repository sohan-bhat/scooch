#!/usr/bin/env bash
set -eu

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
work="$RUNNER_TEMP/solve"
mkdir -p "$work"

fast=(image png zune-jpeg zune-core image-webp tiff weezl fdeflate miniz_oxide fax jpeg-encoder rayon rayon-core crossbeam-deque crossbeam-epoch crossbeam-utils either num-traits bytemuck byteorder-lite moxcms pxfm simd-adler32 crc32fast adler2 libm)
app=(--config 'profile.release.package."*".opt-level="s"')
for name in "${fast[@]}"; do
  app+=(--config "profile.release.package.$name.opt-level=3")
done

build() {
  local label="$1"
  shift
  CARGO_TARGET_DIR="$work/$label" "$@" build --quiet --release -p scooch-core --example bench
}

build old env CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=4 cargo
build daemon cargo
build app cargo "${app[@]}"

echo "## Solve time per release profile on $(uname -m), $(sysctl -n machdep.cpu.brand_string)"
echo
echo "old is 0.1.3, thin LTO and 4 codegen units. daemon is this branch, fat LTO and 1 codegen unit. app is the window profile, size for the shell crates and speed for the engine and the decoders."
for round in 1 2; do
  for label in old daemon app; do
    echo
    echo "### $label, round $round"
    echo
    echo '```'
    "$work/$label/release/examples/bench" fox
    echo '```'
  done
done

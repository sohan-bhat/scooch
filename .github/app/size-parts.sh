#!/usr/bin/env bash
set -eu

compiled="$1"
root="$(cd "$(dirname "$0")/../.." && pwd)"
app="$root/crates/scooch-app"
arch=$(uname -m)
[ "$arch" = x86_64 ] || arch=arm64
work="$RUNNER_TEMP/parts"
mkdir -p "$work"

(cd "$app/ui" && npm ci --ignore-scripts --no-audit --no-fund >/dev/null && npm run build >/dev/null)
cargo install cargo-bloat --locked --quiet || true

echo "## Where the bytes go on $arch"
echo
echo "### scooch-app by crate"
echo
echo '```'
(cd "$app" && CARGO_PROFILE_RELEASE_STRIP=false cargo bloat --release --crates -n 30 2>/dev/null) || echo "cargo bloat did not finish"
echo '```'
echo
echo "### scooch by crate"
echo
echo '```'
(cd "$root" && CARGO_PROFILE_RELEASE_STRIP=false cargo bloat --release -p scooch --bin scooch --crates -n 30 2>/dev/null) || echo "cargo bloat did not finish"
echo '```'

lipo -thin "$arch" "$compiled/scooch-app" -output "$work/app"
lipo -thin "$arch" "$compiled/scooch" -output "$work/daemon"
perl -0pi -e 's/\nfn main\(\) \{\n/\nfn main() {\n    if std::env::args_os().next().is_some_and(|first| std::path::Path::new(&first).file_name().is_some_and(|name| name == "scooch")) {\n        #[cfg(target_os = "macos")]\n        if std::env::args_os().nth(1).is_some_and(|first| first == scooch::live::HELPER) {\n            let _ = scooch::live::helper::main();\n            return;\n        }\n        let _ = scooch::run();\n        return;\n    }\n/' "$app/src/main.rs"
grep -q 'scooch::run()' "$app/src/main.rs"
(cd "$app" && cargo build --quiet --release)
merged="$app/target/release/scooch-app"
git -C "$root" checkout -- crates/scooch-app/src/main.rs

one=$(stat -f %z "$work/app")
two=$(stat -f %z "$work/daemon")
both=$(stat -f %z "$merged")
echo
echo "### One program for the window and the daemon on $arch"
echo
echo "| program | bytes |"
echo "|---|---|"
echo "| scooch-app | $one |"
echo "| scooch | $two |"
echo "| both apart | $((one + two)) |"
echo "| one program that is both | $both |"
echo "| saved | $((one + two - both)) |"

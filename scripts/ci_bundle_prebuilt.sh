#!/usr/bin/env bash
# Bundle installers from binaries that are already built.
#
# `tauri build --target universal-apple-darwin` compiles both architectures and
# then runs lipo + the official bundler (dmg, .app, updater .app.tar.gz).
# Compiling is the slow part and already happened in parallel jobs, so this
# puts a `cargo` on PATH that returns success for `cargo build` and forwards
# every other subcommand (metadata, rustc -vV) to the real cargo. Tauri then
# lipos the binaries in target/<triple>/release/ and bundles them as usual.
#
# The prebuilt binaries must already be at:
#   src-tauri/target/aarch64-apple-darwin/release/<name>
#   src-tauri/target/x86_64-apple-darwin/release/<name>
set -euo pipefail

real_cargo=$(command -v cargo)
wrapper=$(mktemp -d)
cat > "$wrapper/cargo" << EOF
#!/usr/bin/env bash
set -euo pipefail
if [[ "\${1:-}" == "build" ]]; then
  echo "ci: reusing prebuilt release binaries (skipping cargo build)"
  exit 0
fi
exec $(printf '%q' "$real_cargo") "\$@"
EOF
chmod +x "$wrapper/cargo"
export PATH="$wrapper:$PATH"
exec npx tauri build "$@"

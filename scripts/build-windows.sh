#!/usr/bin/env bash
# Gera o instalador do Windows (NSIS) a partir do Linux, com cargo-xwin.
#
# Requisitos (uma vez):
#   sudo apt install -y nsis lld llvm clang
#   rustup target add x86_64-pc-windows-msvc
#   cargo binstall -y cargo-xwin   (ou cargo install cargo-xwin)
#   src-tauri/windows-bundle/ com ffmpeg.exe, ffmpeg-LICENSE.txt e models/*.onnx
#     (ffmpeg: build win64-lgpl de github.com/BtbN/FFmpeg-Builds; modelos: scripts/baixar-modelos.sh)
#
# Saída: target/x86_64-pc-windows-msvc/release/bundle/nsis/*-setup.exe
set -euo pipefail
cd "$(dirname "$0")/.."

bundle=src-tauri/windows-bundle
for f in ffmpeg.exe ffmpeg-LICENSE.txt models/gtcrn_simple.onnx "models/wespeaker_en_voxceleb_CAM++.onnx"; do
  [[ -s "$bundle/$f" ]] || { echo "falta $bundle/$f (ver cabeçalho do script)"; exit 1; }
done

# O onnxruntime (dentro do sherpa-onnx) pede "PathCch.lib"; o SDK baixado pelo xwin só tem
# "pathcch.lib" e "PATHCCH.lib", e no Linux o nome precisa bater exatamente.
sdk_um="${XWIN_CACHE_DIR:-$HOME/.cache/cargo-xwin/xwin}/sdk/lib/um/x86_64"
if [[ -f "$sdk_um/pathcch.lib" && ! -e "$sdk_um/PathCch.lib" ]]; then
  ln -s pathcch.lib "$sdk_um/PathCch.lib"
fi

cargo tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc

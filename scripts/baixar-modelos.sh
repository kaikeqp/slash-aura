#!/usr/bin/env bash
# Baixa os modelos ONNX da análise de voz para a pasta de dados do app.
# Uso: scripts/baixar-modelos.sh [pasta]   (padrão: ~/.local/share/dev.kaike.slashaura/models)
set -euo pipefail

dir="${1:-${XDG_DATA_HOME:-$HOME/.local/share}/dev.kaike.slashaura/models}"
mkdir -p "$dir"
base=https://github.com/k2-fsa/sherpa-onnx/releases/download

baixar() {
  local url="$1" file="$dir/$(basename "$1")"
  if [[ -s "$file" ]]; then
    echo "já existe: $file"
  else
    echo "baixando $(basename "$url")…"
    curl -fL --progress-bar -o "$file.part" "$url" && mv "$file.part" "$file"
  fi
}

# Impressão de voz (WeSpeaker CAM++, treinado em VoxCeleb, ~28 MB)
baixar "$base/speaker-recongition-models/wespeaker_en_voxceleb_CAM++.onnx"
# Remoção de ruído/música (GTCRN, ~0,5 MB)
baixar "$base/speech-enhancement-models/gtcrn_simple.onnx"

echo "Modelos em $dir"

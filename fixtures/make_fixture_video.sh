#!/usr/bin/env bash
# Gera vídeos sintéticos de 2 min para testes (saída fora do git, em fixtures/out/).
# Keyframe a cada 2 s: seeks entre keyframes testam se o player busca o quadro exato.
set -euo pipefail

out="${1:-$(dirname "$0")/out}"
mkdir -p "$out"

common=(-y -hide_banner -loglevel error
  -f lavfi -i "testsrc2=size=1280x720:rate=30:duration=120"
  -f lavfi -i "sine=frequency=440:duration=120"
  -c:v libx264 -pix_fmt yuv420p -g 60 -shortest)

ffmpeg "${common[@]}" -c:a aac "$out/sample_h264_aac.mp4"
ffmpeg "${common[@]}" -c:a ac3 "$out/sample_h264_ac3.mkv"

echo "Gerados em $out:"
ls -lh "$out"

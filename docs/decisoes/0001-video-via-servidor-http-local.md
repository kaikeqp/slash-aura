# 0001 — Vídeo entregue por servidor HTTP local

**Data:** 2026-11-29 · **Status:** aceita

## Contexto

O `<video>` da webview precisa ler arquivos locais grandes com seek preciso. As opções eram o
protocolo de assets do Tauri (`convertFileSrc`) ou um servidor HTTP próprio em `127.0.0.1`.
Há relatos de bugs de Range/seek do protocolo de assets no WebKitGTK (tauri#3725, #6375, #15472).

## Prova (M0, Ubuntu 26.04, WebKitGTK 2.52.6, Tauri 2, VM sem aceleração de GPU)

Vídeos sintéticos de 120 s, 1280×720, keyframe a cada 2 s (`fixtures/make_fixture_video.sh`).

| Arquivo | Protocolo de assets | Servidor HTTP local |
|---|---|---|
| MP4 H.264/AAC | erro de mídia 4 (`MEDIA_ERR_SRC_NOT_SUPPORTED`) | toca, com som; seek para 16,440 s com erro de 0,0 ms |
| MKV H.264/AC3 | erro de mídia 4 | carrega metadados e toca, com som |

`requestVideoFrameCallback` está disponível. `webkitAudioDecodedByteCount` não existe no WebKitGTK,
então o som foi confirmado de ouvido.

## Decisão

O vídeo é servido pela crate `media-server` (axum + `tower-http::ServeFile`):

- escuta só em `127.0.0.1`, numa porta aleatória;
- exige um token por sessão e só entrega arquivos registrados;
- trata Range/206.

A UI obtém a URL pelo comando `media_url`. O protocolo de assets foi desligado
(`protocol-asset` removido, sem `assetProtocol` no `tauri.conf.json`).

## Consequências

- O mesmo caminho funciona no WebView2 (Windows) e no Android, sem depender do motor.
- O motor de pausa pode usar `requestVideoFrameCallback`.
- Pendente: repetir a prova no Windows quando houver build para lá.

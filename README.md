# Slash Aura

Player desktop para treinar *listening* em inglês: o vídeo toca sem legenda, pausa ao fim de cada
trecho de diálogo e oferece ajuda progressiva (legenda em inglês, depois em português).

Stack: Rust — Tauri 2 (núcleo nativo) + Leptos (UI em WASM). Uso pessoal.
Planejamento em [docs/plano-implementacao.md](docs/plano-implementacao.md).

## Pré-requisitos (Ubuntu)

```bash
# Rust + alvo WASM
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup target add wasm32-unknown-unknown

# Bibliotecas do Tauri, ffmpeg, plugins de vídeo e linker rápido
sudo apt install libwebkit2gtk-4.1-dev build-essential libxdo-dev libssl-dev \
  libayatana-appindicator3-dev librsvg2-dev ffmpeg gstreamer1.0-plugins-bad mold

# CLIs (binários prontos, sem compilar)
cargo install cargo-binstall
cargo binstall -y --locked trunk tauri-cli
```

O linker `mold` já está configurado em `.cargo/config.toml`.

## Rodar

```bash
cargo tauri dev                        # sobe o Trunk (UI) e abre a janela
./fixtures/make_fixture_video.sh       # vídeos de teste em fixtures/out/
```

## Testar

```bash
cargo test -p aura-core                # domínio puro, rápido
cargo check -p ui --target wasm32-unknown-unknown
```

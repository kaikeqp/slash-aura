# Plano de implementação — Slash Aura (ContextPlay)

> Base: `plano_projeto_player_ingles.md` (PRD). Este documento traduz o PRD em decisões técnicas,
> mapa de módulos, contratos e marcos de execução. Escopo principal: **P0**.

## 0. Premissas fixadas

- **App desktop**, com caminho planejado para **mobile** depois.
- **Rust** como linguagem: **Tauri 2** (núcleo nativo) + **Leptos** (UI em Rust compilada para WASM,
  rodando na webview do Tauri).
- **Uso próprio, um único usuário.** Sem contas, instalador, distribuição, telemetria, i18n ou
  endurecimento para rede. Linux (esta máquina, Ubuntu 26.04) é a plataforma de referência.
  Continua valendo: usar só mídia e legendas que você tem direito de usar, sem DRM.

Substituições em relação ao PRD (§6): React/TS → Leptos; Python/FastAPI → comandos Tauri em Rust;
servidor HTTP → protocolo de assets do Tauri; PySceneDetect → filtro `scdet` do ffmpeg;
Silero VAD (P1) → modelo ONNX via crate `ort`.

---

## 1. Ponto de partida (2026-11-29)

| Item | Situação | Ação |
|---|---|---|
| Repositório | vazio, `master` sem commits | criar workspace do zero |
| Rust | **ausente** | `rustup` (stable) + `rustup target add wasm32-unknown-unknown` |
| Dependências do Tauri | **faltam** headers (`libwebkit2gtk-4.1-dev` etc.) | `sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev` |
| Ferramentas CLI | ausentes | `cargo install --locked trunk tauri-cli` (ou `cargo binstall` para evitar compilar — mais leve na RAM) |
| GStreamer | `libav`, `good`, `ugly` instalados | adicionar `gstreamer1.0-plugins-bad`. Com isso o WebKitGTK toca **MP4, MKV, H.264, AAC e AC3** — melhor que o Chrome |
| ffmpeg / ffprobe | ausentes | `sudo apt install ffmpeg` (validação de mídia e fixtures; análise de áudio no P1) |
| RAM | ~5,3 GB | compilação Rust + rust-analyzer pesam: ver §2.9 |

---

## 2. Decisões técnicas

### 2.1 Arquitetura

```
┌──────────────────────── processo Tauri (Rust nativo) ────────────────────────┐
│ src-tauri: comandos (invoke), estado do app, eventos de janela               │
│    │            │                     │                                       │
│ crates/store  crates/media          crates/core  ◄── compartilhado ──┐        │
│ (rusqlite)    (ffprobe/ffmpeg)      (lógica pura)                    │        │
└──────────────────────────────────────────────────────────────────────┼────────┘
        ▲ invoke (JSON via serde)                                       │
        │                       asset protocol (vídeo com Range)        │
┌───────┴──────────────── webview (WebKitGTK) ──────────────────────────┼────────┐
│ ui (Leptos → WASM): telas, overlay de legenda, painel de avaliação,   │        │
│ motor de pausa (web-sys: HtmlVideoElement + requestVideoFrameCallback)│        │
│ usa crates/core diretamente: tipos, busca de cue, máquina de estados ─┘        │
└───────────────────────────────────────────────────────────────────────────────┘
```

A grande vantagem de ter tudo em Rust: **`crates/core` compila tanto nativo quanto para WASM**. Tipos
(`Cue`, `PausePoint`, `Manifest`, erros), busca de legenda por tempo e a **máquina de estados do
player** são o mesmo código no backend e na UI, testados com `cargo test`, sem duplicar contratos.

Regra: `core` não faz I/O nem depende de Tauri, Leptos, SQLite ou do sistema de arquivos. Tudo o que
importa (parser, segmentação, transições) é testável ali.

### 2.2 Vídeo na webview

> **Decidido no M0** ([decisoes/0001](decisoes/0001-video-via-servidor-http-local.md)): o protocolo de
> assets falha no WebKitGTK (erro de mídia 4 em MP4 e MKV); o **servidor HTTP local** toca os dois
> com seek exato. O vídeo é servido pela crate `media-server`. O texto abaixo registra a análise
> original.

- Caminho preferido: `convertFileSrc(path)` → `asset://localhost/...` com `assetProtocol.enable` e
  escopo `$HOME/**`. O protocolo de assets do Tauri 2 responde requisições Range, necessárias para seek.
- **Problema confirmado** (tauri#3725, #6375, #15472): no WebKitGTK, vídeo pelo asset protocol tem
  bugs de Range/seek. A primeira requisição vai sem Range e o player trava ou não faz seek. No
  WebView2 (Windows) funciona. O **M0 continua sendo uma prova de conceito**: tocar um MP4 e um MKV com
  AC3 locais, fazer seek para o meio e checar a precisão e se `requestVideoFrameCallback` existe.
- **Caminho provável, usado pela comunidade:** servidor HTTP mínimo embutido no processo Tauri
  (`axum` + `tower-http::ServeFile`, que já trata Range/206), em `127.0.0.1:0` (porta aleatória) e
  com token na URL. A UI não muda: só a função que gera a URL do vídeo.
- **Plano C:** `tauri-plugin-libmpv` (MPL-2.0), que embute o mpv na janela. Toca qualquer codec, mas
  fica fora do DOM, exige janela transparente e a API é JS, então precisaria de bindings para Leptos.
- Em AppImage, usar `bundleMediaFramework: true` para levar os plugins do GStreamer.
- Codecs: no Linux quem decodifica é o GStreamer, então com os plugins acima MKV/AC3 funcionam. O
  `ffprobe` na importação serve para avisar se faltar suporte. No mobile isso muda (§9).

### 2.3 Importação

- Seletor de arquivo nativo (`tauri-plugin-dialog`), um para o vídeo e dois para as legendas EN e PT.
  O vídeo é registrado **pelo caminho**, sem cópia.
- O texto original dos SRTs fica guardado no banco, para reprocessar mesmo que o arquivo suma.
- Se o vídeo for movido, a biblioteca marca "arquivo não encontrado" e oferece reapontar o caminho
  sem perder o progresso. O `videoId` é um UUID e não depende do caminho.

### 2.4 Legendas (`core::srt`)

- Parser próprio e tolerante (o formato é simples e precisamos controlar cada caso de erro).
- **Codificação:** `utf-8` (com/sem BOM) → `chardetng` + `encoding_rs` → `windows-1252`. SRTs em
  português costumam vir em cp1252. A codificação detectada é registrada, com aviso se surgir `�`.
- Normalização: CRLF; tags `<i>`, `<font>`, `{\an8}`; índices ausentes ou fora de ordem; `,` ou `.`
  nos milissegundos; descarte de cues com fim ≤ início (com aviso); ordenação por início.
- Cues de efeito sonoro (`[music]`, `♪…♪`, `(laughs)`) são marcados `non_speech`: aparecem na tela,
  mas não contam como fala para segmentação nem para "última fala".
- Sobreposição de cues é permitida: o overlay empilha os cues ativos.
- EN e PT são associados **só por tempo**, nunca pelo índice da linha.

### 2.5 Offsets

- `tempo_exibido = tempo_do_cue + offset_da_faixa`, um offset por faixa, salvo no banco.
- A prévia é instantânea porque a UI aplica o offset localmente; o valor é persistido com debounce
  de ~500 ms.
- **Pausas ficam em tempo de vídeo**, calculadas com o offset EN vigente. Se o offset EN mudar, os
  pontos `auto` se deslocam pelo mesmo delta (os `manual` não) e a UI oferece "recalcular pausas
  automáticas". O offset PT não afeta pausas.

### 2.6 Pausas como pontos de corte (`core::pauses`)

O usuário edita **pontos de pausa**; os segmentos são derivados deles.

- Os pontos ordenados dividem `[0, duração)` em trechos: segmento *i* = `[ponto_{i-1}, ponto_i)`. O
  fim de um é o início do próximo, então não há salto nem repetição acidental.
- Cada ponto tem `id` estável, `origin` (`Auto` | `Manual`) e `status` (`Active` | `Deleted`). Um
  ponto automático excluído continua guardado, para o recálculo **não ressuscitá-lo**.
- O id do segmento é o id do seu ponto final, então tentativas e progresso sobrevivem a edições em
  outras partes do episódio.
- O corte fica **dentro da lacuna** depois da fala: `cue.end + min(lacuna/2, 400 ms)`.

### 2.7 Motor de pausa (UI)

O evento `timeupdate` dispara a cada ~250 ms, impreciso demais para pausar no lugar certo. Por isso a
UI usa `requestVideoFrameCallback` via `web-sys`/`js-sys`, com fallback para `requestAnimationFrame`,
e pausa quando `currentTime >= fim - 30 ms`. Ao avançar com "Entendi" não há seek, porque o vídeo já
está no início do próximo trecho. Seek só acontece em replays, atribuindo `currentTime` (exato).

### 2.8 Persistência (`crates/store`)

- `rusqlite` com feature `bundled` (funciona igual no Android/iOS depois) + `rusqlite_migration`.
  Modo WAL. A importação roda **numa transação**: se falhar, nada é gravado.
- Banco em `app_data_dir()` do Tauri (`~/.local/share/<identifier>/library.db`).
- O progresso é salvo a cada transição de estado e a cada 5 s durante a reprodução. No evento de
  fechar janela (`WindowEvent::CloseRequested`), o lado Rust grava o último estado recebido.

### 2.9 Compilar em 5 GB de RAM

- `.cargo/config.toml`: `[build] jobs = 2`. Linker `mold` (`sudo apt install mold`) acelera e usa
  menos memória no link.
- `[profile.dev] debug = "line-tables-only"`; `[profile.dev.package."*"] opt-level = 1` (dependências
  otimizadas compilam uma vez e deixam o vídeo/UI fluidos no dev).
- rust-analyzer: `rust-analyzer.numThreads = 2` e `cargo.targetDir` separado, para não disputar lock
  e RAM com o `cargo tauri dev`.
- Testes: `cargo test -p core` (sem compilar Tauri) durante o desenvolvimento do domínio.
- Não deixar `cargo tauri dev` / `trunk serve` rodando ao terminar.

### 2.10 Comunicação UI ↔ nativo

- `withGlobalTauri: true` + um módulo `ui/src/api.rs` com binding `wasm_bindgen` para
  `window.__TAURI__.core.invoke`, serializando com `serde-wasm-bindgen`. Uma função Rust tipada por
  comando, usando os tipos de `core`.
- Erros: `core::AppError { code, message }` (serializável), com `code` estável (`VIDEO_NOT_FOUND`,
  `VIDEO_CODEC_UNSUPPORTED`, `SRT_EMPTY`, `SRT_INVALID_TIMESTAMPS`, `SRT_ENCODING`,
  `SUBTITLE_DURATION_MISMATCH`…). Avisos não bloqueantes vão em `warnings: Vec<Warning>`.

---

## 3. Mapa do repositório

```
slash-aura/
  Cargo.toml                    # workspace
  .cargo/config.toml            # jobs, linker
  README.md                     # pré-requisitos, rodar, testar
  docs/
    plano-projeto.md            # PRD
    plano-implementacao.md      # este documento
    decisoes/                   # ADRs curtos (ex.: 0001-video-asset-protocol.md)
  crates/
    core/                       # PURO, compila para wasm32 e nativo
      src/
        types.rs                #   Cue, Track, PausePoint, Segment, Manifest, AppError
        srt.rs                  #   parse + normalização
        encoding.rs             #   detecção/decodificação de charset
        cue_lookup.rs           #   cue(s) ativo(s) em t com offset; "última fala"
        segmentation.rs         #   estratégias GapOnly e Scored + seleção por DP
        pauses.rs               #   pontos → segmentos, edições, deslocamento por offset, recálculo
        player.rs               #   máquina de estados: transition(state, event) -> (state, effects)
      tests/                    #   testes de integração com fixtures
    store/                      # rusqlite, migrações, repositórios (nativo)
    media/                      # ffprobe/ffmpeg via std::process::Command (nativo, só desktop)
    tools/                      # binário eval_pauses (relatório de segmentação)
  src-tauri/
    tauri.conf.json             # assetProtocol, withGlobalTauri, identifier
    capabilities/default.json   # dialog, permissões mínimas
    src/
      main.rs, state.rs
      commands/                 # library.rs, import.rs, tracks.rs, pauses.rs, progress.rs
  ui/                           # Leptos (CSR) servido pelo Trunk
    Trunk.toml, index.html, style/
    src/
      main.rs, app.rs, api.rs   #   rotas (leptos_router), bindings invoke
      pages/                    #   library, import, watch, pauses
      components/               #   video_player, subtitle_overlay, assessment_panel,
                                #   offset_control, timeline, file_status
      player/
        engine.rs               #   HtmlVideoElement, rVFC, execução de Effects
        shortcuts.rs
  fixtures/
    sample_en.srt, sample_pt.srt         # escritos à mão, cobrindo casos difíceis
    broken_*.srt                         # BOM, cp1252, tempos inválidos, sobreposição
    make_fixture_video.sh                # gera vídeos sintéticos (fora do git)
```

---

## 4. Contratos

### 4.1 Banco (migração 1)

```sql
videos(id TEXT PK, title, path, size_bytes, duration_ms, container, video_codec, audio_codec,
       status TEXT, created_at, updated_at)
subtitle_tracks(id PK, video_id FK, lang TEXT CHECK(lang IN ('en','pt-BR')), original_name,
       raw_text, encoding, offset_ms INTEGER DEFAULT 0, warnings_json, UNIQUE(video_id, lang))
subtitle_cues(id PK, track_id FK, seq, start_ms, end_ms, text, non_speech INTEGER)
pause_points(id TEXT PK, video_id FK, at_ms, origin TEXT, status TEXT, score REAL,
       reasons_json, strategy TEXT, updated_at)
playback_progress(video_id PK FK, position_ms, segment_id, help_level, player_state_json, updated_at)
segment_attempts(video_id FK, segment_id, help_level_reached, understood INTEGER NULL,
       replay_count, last_cue_replays, updated_at, PRIMARY KEY(video_id, segment_id))
```

`understood`: `1` = Entendi, `0` = Continuar sem entender, `NULL` = ainda não avaliado.

### 4.2 Comandos Tauri

| Comando | Uso |
|---|---|
| `import_video { video_path, en_path, pt_path, title? }` | valida, faz probe, parseia, segmenta e grava numa transação → `ImportReport { video, warnings }` |
| `list_videos` / `get_video` / `delete_video` / `relink_video` | biblioteca (excluir não apaga o arquivo) |
| `get_cues { video_id, lang }` | cues normalizados, em tempo bruto (o offset é aplicado na UI) |
| `set_offset { video_id, lang, offset_ms }` | persiste o offset e desloca os pontos `auto` se for EN |
| `get_manifest { video_id }` | manifest v1 (formato do PRD §6.3) |
| `list_pauses` / `add_pause` / `move_pause` / `delete_pause` / `recompute_pauses` | edição de pausas |
| `get_progress` / `save_progress` | posição, segmento, nível de ajuda, estado |
| `record_attempt { video_id, segment_id, … }` | registro de tentativa |

O protocolo de assets fica limitado a `$HOME/**`. Para um app de uso próprio é suficiente.

### 4.3 Máquina de estados (`core::player`)

```rust
pub enum HelpLevel { None, En, Pt }

pub enum State {
    Playing   { segment: SegmentId, help: HelpLevel, replays: u32 }, // None = PLAYING_UNSUBTITLED; En/Pt = REPLAY_EN/PT
    Awaiting  { segment: SegmentId, help: HelpLevel, replays: u32 }, // AWAITING_SELF_ASSESSMENT
    CueReplay { cue: CueRef, return_to: Box<State>, return_time_ms: u64 },
    PausedByUser { resume: Box<State> },
    Finished,
}

pub enum Event { SegmentEnd, Understood, NotUnderstood, Continue, RepeatSegment,
                 ReplayLastCue { now_ms: u64 }, CueReplayEnd, RaiseHelp, TogglePause,
                 Seek { to_ms: u64 }, EpisodeEnd }

pub enum Effect { Seek(u64), Play, Pause, ShowSubtitle(Option<Lang>),
                  RecordAttempt(Attempt), SaveProgress }

pub fn transition(s: &State, e: Event, ctx: &Ctx) -> (State, Vec<Effect>);
```

A UI só executa os `Effect`, então a máquina inteira é testada com `cargo test`, sem webview.

| De | Evento | Para | Efeitos |
|---|---|---|---|
| Playing(h) | SegmentEnd | Awaiting(h) | Pause, SaveProgress |
| Awaiting(h) | Understood | Playing(None, próximo) | RecordAttempt(1), ShowSubtitle(None), Play — sem seek |
| Awaiting(None) | NotUnderstood | Playing(En) | Seek(início), ShowSubtitle(En), Play |
| Awaiting(En) | NotUnderstood | Playing(Pt) | Seek(início), ShowSubtitle(Pt), Play |
| Awaiting(Pt) | NotUnderstood / RepeatSegment | Playing(Pt) | Seek(início), Play |
| Awaiting(Pt) | Continue | Playing(None, próximo) | RecordAttempt(0) |
| Playing / Awaiting | ReplayLastCue | CueReplay | Seek(cue.start − margem), mantém a legenda atual, Play |
| CueReplay | CueReplayEnd | return_to | Seek(return_time); se voltar para Awaiting: Pause e reexibe o painel |
| Playing(h) | RaiseHelp | Playing(h+1, máx. Pt) | ShowSubtitle, sem seek |
| qualquer | Seek para outro segmento | Playing(None, novo) | ShowSubtitle(None) |

"Última fala" é o último cue EN de fala com `start + offset ≤ t`. Se `t` estiver nos primeiros 300 ms
desse cue, usa o anterior. O trecho tocado é `[start − margem, end + margem]`, com margem padrão de
300 ms (configurável) e limitado pelos cues vizinhos.

---

## 5. Segmentação baseline (`core::segmentation`)

Duas estratégias com a mesma interface, para cumprir a comparação exigida pelo PRD:

1. **`GapOnly`**: candidatos = finais de cue de fala; pontuação = lacuna até a próxima fala.
2. **`Scored`** (padrão): a mesma base mais sinais do texto:
   - lacuna ≥ 700 ms (+), ≥ 1500 ms (++), proporcional até um teto;
   - pontuação final `.?!` (+); termina em `,` `...` `-` `—` ou sem pontuação (−);
   - próximo cue começa em minúscula ou com `...` (− forte: a frase continua);
   - próximo cue é `non_speech` longo, como música ou risada (+).

**Seleção global por programação dinâmica**, não gulosa: escolhe a sequência que maximiza
`Σ score − penalidade(duração)`. A penalidade é 0 entre 8 s e ~45 s, cresce suavemente até 70 s e fica
proibitiva acima disso. Trechos abaixo de 8 s não são permitidos, exceto no fim do vídeo. Com
~600–900 cues por episódio, o custo O(n²) é instantâneo. Sem bom candidato antes de 70 s, a DP pega o
"menor prejuízo", sempre num fim de cue, nunca no meio de uma fala.

Todos os números ficam em `SegmentationParams`, com os valores iniciais do PRD.
`cargo run -p tools --bin eval_pauses -- <video_id|arquivos>` imprime, para cada estratégia: número de
pausas e duração média, mediana e máxima dos trechos. Também gera um CSV ponto a ponto, com o motivo
de cada pausa, para revisão humana (meta de ≥ 85 % de pausas naturais).

No P1, novos sinais (`silencedetect`, `scdet`, VAD) entram como contribuições ao score, sem mudar a
seleção. `GapOnly` continua como fallback determinístico.

---

## 6. Marcos de execução (P0)

Cada marco termina com testes passando, app executável e um commit.

### M0 — Toolchain, esqueleto e prova de vídeo (≈ 1–1,5 dia)
- Instalar os pré-requisitos (§1); workspace Cargo; `cargo tauri init` com Leptos/Trunk;
  `.cargo/config.toml` (§2.9).
- **Prova de vídeo:** abrir pelo diálogo nativo um MP4 (H.264/AAC) e um MKV (H.264/AC3) gerados com
  ffmpeg. Verificar se tocam com som, se o seek para o meio funciona, a precisão do `currentTime` após
  o seek e se `requestVideoFrameCallback` existe. Registrar o resultado em `docs/decisoes/0001`. Se
  o asset protocol falhar, implementar já o plano B (§2.2).
- **Pronto quando:** `cargo tauri dev` abre a janela, toca e faz seek nos dois arquivos.

### M1 — Núcleo de legendas e importação (≈ 2–3 dias)
- `core::srt` + `core::encoding`, com testes para: BOM, CRLF, cp1252, multilinha, índices faltando,
  tempo inválido, fim < início, sobreposição, tags, arquivo vazio, `non_speech`.
- `store` (migração 1, repositórios, transação) e `media::probe` (ffprobe → duração e codecs; se o
  ffprobe não existir, aviso e segue sem metadados).
- Comando `import_video` e tela de importação: três seletores nativos, lista de erros e avisos
  (legenda bem mais longa que o vídeo, número de cues, codificação detectada, codec).
- **Pronto quando:** importar os fixtures grava tudo certo; arquivos quebrados dão mensagens claras;
  um teste que injeta falha no meio da importação mostra que o banco ficou intacto.

### M2 — Player, legendas e offsets (≈ 2–3 dias)
- Componente `video_player` (`NodeRef<Video>`), `subtitle_overlay` e `core::cue_lookup` (busca
  binária; testes com offsets ±, cues sobrepostos, um cue PT cobrindo vários EN).
- `offset_control`: ±100 ms / ±1 s e campo numérico, prévia imediata, `set_offset` com debounce.
- **Pronto quando:** trocar legenda ou offset não altera `currentTime`, e o offset sobrevive a
  reiniciar o app.

### M3 — Segmentação e pausas (≈ 2 dias)
- `core::segmentation` (duas estratégias + DP) e `core::pauses`. Testes de propriedade com
  `proptest`: segmentos sempre contíguos e cobrindo `[0, duração)`, nenhum ponto dentro de cue de
  fala, nenhum segmento < 8 s (exceto o último), recálculo preserva pontos manuais e excluídos.
- Comandos de pausas + `get_manifest`; binário `eval_pauses`.
- **Pronto quando:** o manifest do fixture tem pausas plausíveis e o relatório sai.

### M4 — Máquina de estados e fluxo de estudo (≈ 3 dias)
- `core::player` com um teste para **cada linha** da tabela §4.3, incluindo "última fala" a partir de
  Awaiting e de Playing(Pt).
- `player::engine` (rVFC, execução de efeitos), `assessment_panel` (Entendi / Não entendi / Repetir /
  Continuar / Última fala) e atalhos `Espaço Enter R F L ← →`, com as setas desativadas quando o
  painel está aberto.
- `record_attempt`.
- **Pronto quando:** o fluxo completo do PRD §4.1 funciona no vídeo de fixture.

### M5 — Progresso, edição de pausas e retomada (≈ 3 dias)
- Salvar e restaurar posição, segmento, nível de ajuda e estado; gravação no fechamento da janela.
- Tela de pausas: timeline com marcadores + lista (ouvir os 3 s antes do ponto, mover ±250 ms,
  excluir, adicionar no tempo atual, recalcular).
- Biblioteca com "continuar" e indicação de arquivo ausente / reapontar.
- README final.
- **Pronto quando:** o checklist da §8 foi executado de verdade, item a item.

Estimativa P0: **~14–17 dias** de trabalho focado (ordem de grandeza). Rust + Leptos custa um pouco
mais na UI que React, mas o domínio compartilhado economiza nos contratos e nos testes.

---

## 7. Mídia de teste

- `fixtures/make_fixture_video.sh` gera com ffmpeg ~2 min de `testsrc2`, com tons `sine` nos
  intervalos dos cues e silêncio nas lacunas, alinhados a `sample_en.srt`/`sample_pt.srt`. Saídas:
  MP4 (H.264/AAC) e MKV (H.264/AC3). Os vídeos gerados ficam fora do git.
- Para avaliar pausas de verdade (P1): episódios seus, com uso autorizado, ou filmes abertos da
  Blender Foundation (ex.: *Tears of Steel*, falado em inglês, CC-BY). Confirmar se existe legenda
  pt-BR antes de usar.

---

## 8. Critérios de aceitação → verificação

Para um app de uso próprio, a automação fica no domínio (`cargo test`) e o fluxo na janela é
verificado manualmente por checklist. E2E automatizado (`tauri-driver` + WebKitWebDriver) é opcional
e pode entrar depois, se o checklist ficar trabalhoso.

| # PRD §10 | Marco | Automatizado | Manual |
|---|---|---|---|
| 1 Importar vídeo + 2 SRT e reproduzir | M1, M2 | store/import | ✔ |
| 2 Pausa por conteúdo, não por blocos fixos | M3, M4 | proptest + `eval_pauses` | ✔ |
| 3 Não entendi → EN → PT, mesmo trecho | M4 | `core::player` | ✔ |
| 4 Entendi → próximo, sem legenda | M4 | `core::player` | ✔ |
| 5 Última fala com margem configurável | M4 | `cue_lookup` + `player` | ✔ |
| 6 Offsets EN/PT persistidos e independentes | M2 | store | ✔ (reiniciar o app) |
| 7 Remover/alterar pausa e ver o efeito | M5 | `core::pauses` | ✔ |
| 8 Offline, sem chave de API | todos | sem rede em runtime; fontes/CSS locais | ✔ |
| 9 Fechar/reabrir sem perder progresso | M5 | store | ✔ |
| 10 Mensagens úteis; biblioteca nunca corrompida | M1 | falha injetada na importação | ✔ |

---

## 9. Depois do P0

- **P1 — sinais de áudio/vídeo (`crates/media`):**
  - o áudio é extraído uma vez para PCM mono de 16 kHz, em cache;
  - `silencedetect` lido da saída do ffmpeg;
  - cortes de cena pelo filtro `scdet` do ffmpeg, com o vídeo reduzido (substitui PySceneDetect);
  - Silero VAD em ONNX via `ort` (sem PyTorch).
  - Cada sinal só fica se melhorar a revisão humana em relação ao `Scored`.
- **Mobile (Tauri 2 Android/iOS):**
  - `core`, `store` e `ui` são reaproveitados; `media` fica atrás de `cfg(desktop)`;
  - a análise continua no desktop, que exporta um **pacote de estudo** (vídeo convertido para
    H.264/AAC MP4 + manifest + cues em JSON) para o celular;
  - no Android a webview é Chromium, por isso não há MKV/AC3 garantido, e a conversão vira parte da
    exportação;
  - a UI é pensada para toque desde o M2: botões grandes e layout que se adapta a telas estreitas.
- **P2:** filtros da biblioteca, revisão espaçada dos trechos com `understood = 0/NULL`.
- **Empacotamento próprio:** `cargo tauri build` gera AppImage/.deb para instalar na sua máquina. Não
  há assinatura nem atualização automática.

---

## 10. Riscos específicos

| Risco | Mitigação |
|---|---|
| Vídeo/seek pelo asset protocol no WebKitGTK | prova no M0; plano B com servidor HTTP local embutido |
| `requestVideoFrameCallback` ausente no WebKitGTK | fallback `requestAnimationFrame` (precisão de ~16 ms, suficiente com o corte dentro da lacuna) |
| Compilação estourando a RAM | `jobs = 2`, mold, perfil dev enxuto, `cargo test -p core` no dia a dia |
| Maturidade do Leptos (componentes, testes de UI) | UI fina; lógica em `core`; sem bibliotecas de componentes externas |
| SRT pt-BR em cp1252 | detecção de charset + aviso visível |
| Pausa vazando para a próxima fala | rVFC + corte no meio da lacuna |
| Recálculo apagando correções | `origin`/`status` por ponto; exclusões persistem |
| Codecs no Android | conversão na exportação do pacote móvel |

---

## 11. O que já existe e foi aproveitado (pesquisa de 2026-11-29)

| Necessidade | Escolha | Observação |
|---|---|---|
| Encoding de SRT | **usar** `encoding_rs` + `chardetng` | chardetng não detecta UTF-16: checar o BOM antes |
| Parser SRT | **próprio** em `core` | `srtparse` (MIT) e `aspasia` (0BSD) servem de referência; as outras estão paradas ou têm licença ruim |
| ffprobe/ffmpeg | **usar** `ffmpeg-sidecar` (MIT) | processo externo com eventos; desligar a feature `download_ffmpeg` |
| VAD (P1) | **usar** `voice_activity_detector` | Silero V5 via `ort`; fixar a versão do `ort` e conferir a licença no repositório |
| Invoke Leptos → Tauri | binding `wasm_bindgen` próprio (já em `ui/src/api.rs`) | igual ao template oficial; `tauri-sys` não foi publicado para a v2 |
| Persistência | `rusqlite` | `tauri-plugin-sql` é descartado por ser menos tipado |
| Sincronizar PT↔EN (P1/P2) | **estudar** `alass` (Rust) | `alass-core::align` alinha só por intervalos de tempo. É GPL-3.0: usar como CLI externo |
| UX de pausa/replay | **inspirar** em mpv-sub-pause-advanced (MIT), mpv-sub-scripts, sub-voracious, asbplayer (AGPL: não copiar código) | pausar um pouco antes do fim, repetir a linha atual ou a anterior, ocultar e revelar a legenda |

Nenhum projeto encontrado agrupa cues em **blocos de diálogo**: todos pausam a cada legenda. A
segmentação da §5 é o diferencial deste app. Não há componente de player ou timeline pronto para
Leptos.

## 12. Decisões a confirmar (têm padrão; não bloqueiam o M0)

1. **Nome:** "Slash Aura" (repositório) vs. "ContextPlay" (PRD). Padrão: *Slash Aura*,
   identifier `dev.kaike.slashaura`.
2. **Margem da "última fala"** e limites de segmento: padrões do PRD, ajustáveis numa tela de
   configurações simples.

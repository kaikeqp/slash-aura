//! Player de estudo: vídeo sem legenda que pausa ao fim de cada trecho contextual e oferece
//! ajuda progressiva (EN → PT). A lógica vive em `aura_core::player`; aqui só executamos efeitos.

use std::{sync::Arc, time::Duration};

use aura_core::{
    cue_lookup::{CueIndex, replay_range},
    library::{AttemptRecord, OpenedVideo, StudySettings},
    player::{self, Attempt, Effect as Fx, Event, HelpLevel, State},
    segmentation::{self, PauseFrequency, SegmentationParams, Strategy, VoiceSimilarity},
    segments::Segments,
    types::Lang,
};
use leptos::{ev, html, prelude::*, task::spawn_local};

use crate::api;

/// "Última fala" iniciada há menos disso = o usuário quis a anterior.
const LAST_CUE_GRACE_MS: u64 = 300;
/// Contexto antes e depois da fala repetida.
const LAST_CUE_MARGIN_MS: u64 = 300;
const ARROW_STEP_MS: u64 = 5_000;
/// Replay de trecho recomeça este tanto antes da primeira fala dele.
const REPLAY_LEAD_MS: u64 = 500;
/// O motor lê o tempo a cada ~15 ms; antecipar evita que a pausa invada a próxima fala.
const BOUNDARY_LEAD_MS: u64 = 30;
/// Enquanto o vídeo toca, o progresso é salvo neste intervalo (e também a cada pausa de avaliação).
const SAVE_EVERY: Duration = Duration::from_secs(5);
/// Sem mexer o mouse por este tempo enquanto toca, os controles somem (modo cinema).
const IDLE_AFTER_MS: f64 = 2_500.0;
const TOAST_FOR: Duration = Duration::from_secs(4);

#[derive(Clone, Copy)]
struct Track {
    index: RwSignal<Option<Arc<CueIndex>>>,
    offset_ms: RwSignal<i64>,
}

impl Track {
    fn new(cues: Option<Vec<aura_core::types::Cue>>, offset_ms: i64) -> Self {
        Self {
            index: RwSignal::new(cues.map(|c| Arc::new(CueIndex::new(c)))),
            offset_ms: RwSignal::new(offset_ms),
        }
    }
}

/// Ícones em SVG: glifos de texto (▶, ❚❚) ficam desalinhados conforme a fonte.
pub fn play_icon() -> impl IntoView {
    view! {
        <svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true">
            <path d="M8 5.5v13l11-6.5z" fill="currentColor"></path>
        </svg>
    }
}

fn pause_icon() -> impl IntoView {
    view! {
        <svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true">
            <rect x="6.5" y="5" width="4" height="14" rx="1" fill="currentColor"></rect>
            <rect x="13.5" y="5" width="4" height="14" rx="1" fill="currentColor"></rect>
        </svg>
    }
}

/// `set_interval` que é cancelado quando o componente sai da tela. Sem isso o timer continua
/// rodando, lê sinais já descartados e o `panic` mata a UI inteira.
fn every(interval: Duration, tick: impl Fn() + 'static) {
    if let Ok(handle) = set_interval_with_handle(tick, interval) {
        on_cleanup(move || handle.clear());
    }
}

fn help_label(help: HelpLevel) -> &'static str {
    match help {
        HelpLevel::None => "sem legenda",
        HelpLevel::En => "legenda EN",
        HelpLevel::Pt => "legenda PT",
    }
}

fn clock(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

#[component]
pub fn StudyPlayer(
    video: Arc<OpenedVideo>,
    on_back: Callback<()>,
    /// Troca para outro vídeo já aberto (episódio anterior/próximo).
    on_switch: Callback<Arc<OpenedVideo>>,
) -> impl IntoView {
    let video_ref = NodeRef::<html::Video>::new();
    let video_id = StoredValue::new(video.id.clone());
    let en = Track::new(Some(video.en.cues.clone()), video.en_offset_ms);
    let pt = Track::new(video.pt.as_ref().map(|t| t.cues.clone()), video.pt_offset_ms);
    let track_of = move |lang: Lang| match lang {
        Lang::En => en,
        Lang::PtBr => pt,
    };
    let mode = RwSignal::new(None::<Lang>);
    let now_ms = RwSignal::new(0u64);
    let duration_ms = RwSignal::new(None::<u64>);
    let settings = video.progress.settings;
    let strategy = RwSignal::new(settings.strategy);
    let frequency = RwSignal::new(settings.frequency);
    let state = RwSignal::new(State::start());
    let attempts = RwSignal::new(Vec::<Attempt>::new());
    let video_path = RwSignal::new(Some(video.path.clone()));
    // Troca de voz entre falas (análise nativa em segundo plano); vazia até a análise terminar.
    let voices = RwSignal::new(VoiceSimilarity::default());
    let use_voices = RwSignal::new(settings.use_voices);
    let voice_status = RwSignal::new(String::new());
    let voice_busy = RwSignal::new(false);
    // Interface: controles somem enquanto o vídeo toca sem o mouse se mexer; avisos em "toast".
    let idle = RwSignal::new(false);
    let last_activity = StoredValue::new(js_sys::Date::now());
    let settings_open = RwSignal::new(false);
    let toast = RwSignal::new(None::<String>);
    let toast_generation = StoredValue::new(0u32);
    // Posição salva da última sessão; aplicada quando os trechos estiverem prontos.
    let pending_restore = StoredValue::new(Some(video.progress.position_ms).filter(|&p| p > 0));

    // Mostra um aviso por alguns segundos (um aviso novo substitui o anterior).
    // Usa as versões `try_` porque avisos podem chegar de trabalho assíncrono que termina depois
    // de o player sair da tela.
    let push = move |msg: String| {
        let Some(current) = toast_generation.try_get_value().map(|g| g + 1) else {
            return;
        };
        toast_generation.try_set_value(current);
        toast.try_set(Some(msg));
        set_timeout(
            move || {
                if toast_generation.try_get_value() == Some(current) {
                    toast.try_set(None);
                }
            },
            TOAST_FOR,
        );
    };

    // Pausas calculadas no próprio WASM a partir da legenda inglesa (com o offset EN).
    let segments = Memo::new(move |_| {
        let duration = duration_ms.get()?;
        let offset = en.offset_ms.get();
        let pauses: Vec<u64> = en.index.with(|index| {
            index.as_ref().map_or_else(Vec::new, |index| {
                let params = SegmentationParams::for_frequency(frequency.get());
                let plan = |v: &VoiceSimilarity| {
                    segmentation::plan_with_voices(index.cues(), offset, duration, strategy.get(), &params, v)
                };
                let chosen = if use_voices.get() {
                    voices.with(plan)
                } else {
                    plan(&VoiceSimilarity::default())
                };
                chosen.into_iter().map(|c| c.at_ms).collect()
            })
        });
        let speech_starts: Vec<u64> = en.index.with(|index| {
            index.as_ref().map_or_else(Vec::new, |index| {
                let speech = index.cues().iter().filter(|c| !c.non_speech);
                speech.map(|c| c.start_ms.saturating_add_signed(offset)).collect()
            })
        });
        Some(Segments::new(pauses, duration).with_speech_starts(speech_starts, REPLAY_LEAD_MS))
    });

    let save_progress = move || {
        let settings = StudySettings {
            frequency: frequency.get_untracked(),
            strategy: strategy.get_untracked(),
            use_voices: use_voices.get_untracked(),
        };
        let (id, position, duration) = (
            video_id.get_value(),
            now_ms.get_untracked(),
            duration_ms.get_untracked(),
        );
        spawn_local(async move {
            if let Err(e) = api::save_progress(&id, position, duration, settings).await {
                push(format!("não consegui salvar o progresso: {e}"));
            }
        });
    };

    let apply = move |effects: Vec<Fx>| {
        let Some(video) = video_ref.get_untracked() else {
            return;
        };
        for effect in effects {
            match effect {
                Fx::Seek(ms) => video.set_current_time(ms as f64 / 1000.0),
                Fx::Play => drop(video.play()),
                Fx::Pause => drop(video.pause()),
                Fx::ShowSubtitle(lang) => mode.set(lang),
                Fx::RecordAttempt(attempt) => {
                    attempts.update(|a| a.push(attempt));
                    if let Some(segs) = segments.get_untracked() {
                        let record = AttemptRecord {
                            segment_start_ms: segs.start(attempt.segment),
                            segment_end_ms: segs.end(attempt.segment),
                            help_reached: attempt.help_reached,
                            replays: attempt.replays,
                            understood: attempt.understood,
                        };
                        let id = video_id.get_value();
                        spawn_local(async move {
                            if let Err(e) = api::record_attempt(&id, record).await {
                                push(format!("não consegui registrar a resposta: {e}"));
                            }
                        });
                    }
                }
            }
        }
    };

    let dispatch = move |event: Event| {
        let Some(segs) = segments.get_untracked() else {
            return;
        };
        let (next, effects) = player::transition(&state.get_untracked(), event, &segs);
        let checkpoint = matches!(next, State::Awaiting(_) | State::Finished);
        let finished = matches!(next, State::Finished);
        state.set(next);
        apply(effects);
        if checkpoint {
            save_progress();
        }
        if finished {
            let id = video_id.get_value();
            spawn_local(async move {
                if let Err(e) = api::set_completed(&id, true).await {
                    push(format!("Não consegui marcar como visto: {e}"));
                }
            });
        }
    };

    // Navegação entre episódios da mesma série: salva o progresso deste e abre o outro.
    let prev_episode = StoredValue::new(video.prev_episode.clone());
    let next_episode = StoredValue::new(video.next_episode.clone());
    let go_to_episode = move |id: String| {
        save_progress();
        spawn_local(async move {
            match api::open_video(&id).await {
                Ok(opened) => on_switch.run(Arc::new(opened)),
                Err(e) => push(format!("Não consegui abrir o episódio: {e}")),
            }
        });
    };

    // Motor de pausa: lê o tempo do vídeo e dispara o fim do trecho / da fala repetida.
    every(Duration::from_millis(15), move || {
        let Some(video) = video_ref.get_untracked() else {
            return;
        };
        let t = (video.current_time() * 1000.0) as u64;
        if now_ms.get_untracked() != t {
            now_ms.set(t);
        }
        if video.paused() {
            return;
        }
        let Some(segs) = segments.get_untracked() else {
            return;
        };
        if let Some((at, event)) = state.with_untracked(|s| s.boundary(&segs))
            && t + BOUNDARY_LEAD_MS >= at
        {
            dispatch(event);
        }
    });

    // Retomada: volta ao início (primeira fala) do trecho onde a última sessão parou.
    Effect::new(move |_| {
        let Some(segs) = segments.get() else { return };
        if let Some(position) = pending_restore.get_value() {
            pending_restore.set_value(None);
            let i = segs.index_at(position);
            dispatch(Event::Seek {
                to_ms: segs.replay_start(i),
            });
            push(format!(
                "Retomando do trecho {} ({})",
                i + 1,
                clock(segs.start(i))
            ));
        }
    });

    // Pausas mudaram (vozes, estratégia, frequência): reancorar no trecho atual. Lê o tempo do
    // próprio vídeo, que já reflete um seek recém-feito (o `now_ms` só atualiza no próximo tique).
    Effect::new(move |_| {
        if segments.get().is_some() {
            let now = video_ref
                .get_untracked()
                .map_or(0, |v| (v.current_time() * 1000.0) as u64);
            dispatch(Event::Resegment { now_ms: now });
        }
    });

    every(SAVE_EVERY, move || {
        if video_ref.get_untracked().is_some_and(|v| !v.paused()) {
            save_progress();
        }
    });
    // Preferências mudaram: salvar (não na primeira execução, que só registra as dependências).
    Effect::new(move |first: Option<()>| {
        let _ = (frequency.get(), strategy.get(), use_voices.get());
        if first.is_some() {
            save_progress();
        }
    });

    let replay_last_cue = move || {
        let now = now_ms.get_untracked();
        let offset = en.offset_ms.get_untracked();
        let range = en.index.with_untracked(|index| {
            index.as_ref().and_then(|index| {
                index
                    .last_speech(now, offset, LAST_CUE_GRACE_MS)
                    .map(|cue| replay_range(cue, offset, LAST_CUE_MARGIN_MS))
            })
        });
        match range {
            Some(range) => dispatch(Event::ReplayLastCue { now_ms: now, range }),
            None => push("Nenhuma fala antes deste ponto.".into()),
        }
    };
    let seek_by = move |delta: i64| {
        let to = now_ms.get_untracked().saturating_add_signed(delta);
        dispatch(Event::Seek {
            to_ms: to.min(duration_ms.get_untracked().unwrap_or(to)),
        });
    };

    // Qualquer atividade mostra os controles de novo; enquanto toca sem atividade, somem.
    let wake = move || {
        last_activity.set_value(js_sys::Date::now());
        if idle.get_untracked() {
            idle.set(false);
        }
    };
    every(Duration::from_millis(250), move || {
        let playing = video_ref.get_untracked().is_some_and(|v| !v.paused());
        let quiet = js_sys::Date::now() - last_activity.get_value() > IDLE_AFTER_MS;
        let should_hide = playing && quiet && !settings_open.get_untracked();
        if idle.get_untracked() != should_hide {
            idle.set(should_hide);
        }
    });

    let keys = window_event_listener(ev::keydown, move |e| {
        wake();
        if e.key() == "Escape" {
            settings_open.set(false);
            // Tira o foco do botão que abriu o menu (senão fica o contorno de foco).
            if let Some(element) = document().active_element()
                && let Ok(element) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(element)
            {
                let _ = element.blur();
            }
            return;
        }
        let event = match e.key().as_str() {
            " " => Event::TogglePause,
            "Enter" => Event::Understood,
            "n" | "N" => Event::NotUnderstood,
            "c" | "C" => Event::Continue,
            "r" | "R" => Event::RepeatSegment,
            "l" | "L" => Event::CycleHelp,
            "f" | "F" => {
                e.prevent_default();
                return replay_last_cue();
            }
            "ArrowLeft" => {
                e.prevent_default();
                return seek_by(-(ARROW_STEP_MS as i64));
            }
            "ArrowRight" => {
                e.prevent_default();
                return seek_by(ARROW_STEP_MS as i64);
            }
            _ => return,
        };
        e.prevent_default();
        dispatch(event);
    });
    on_cleanup(move || keys.remove());
    // Tirar o <video> da página não solta o pipeline de mídia do WebKit (~45 MB por abertura do
    // player, que nunca voltavam): é preciso esvaziar o `src` e chamar `load()`.
    on_cleanup(move || {
        if let Some(Some(video)) = video_ref.try_get_untracked() {
            let _ = video.pause();
            let _ = video.remove_attribute("src");
            video.load();
        }
    });

    let active_text = move |lang: Lang| -> Vec<String> {
        let track = track_of(lang);
        let (t, offset) = (now_ms.get(), track.offset_ms.get());
        track.index.with(|index| {
            index
                .as_ref()
                .map(|i| i.active(t, offset).iter().map(|c| c.text.clone()).collect())
                .unwrap_or_default()
        })
    };
    // (legenda principal, legenda secundária). No modo PT, o inglês aparece embaixo, menor,
    // para ligar a tradução ao que está sendo dito.
    let lines = Memo::new(move |_| match mode.get() {
        None => (Vec::new(), Vec::new()),
        Some(Lang::En) => (active_text(Lang::En), Vec::new()),
        Some(Lang::PtBr) => (active_text(Lang::PtBr), active_text(Lang::En)),
    });

    // Analisa as vozes sempre que vídeo e legenda EN mudam. Uma geração descarta resultados
    // atrasados de uma análise anterior.
    let generation = StoredValue::new(0u32);
    Effect::new(move |_| {
        let (Some(path), Some(index)) = (video_path.get(), en.index.get()) else {
            return;
        };
        let current = generation.get_value() + 1;
        generation.set_value(current);
        voices.set(VoiceSimilarity::default());
        voice_busy.set(true);
        voice_status.set("Analisando as vozes… na primeira vez leva ~10 s por 10 min de vídeo.".into());
        let offset = en.offset_ms.get_untracked();
        spawn_local(async move {
            let result = api::analyze_voices(&path, index.cues(), offset).await;
            // Saiu da tela (geração descartada) ou outra análise começou: ignora o resultado.
            if generation.try_get_value() != Some(current) {
                return;
            }
            voice_busy.try_set(false);
            match result {
                Ok(found) => {
                    voice_status.try_set(format!("Trocas de voz analisadas em {} falas.", found.0.len()));
                    voices.try_set(found);
                }
                Err(e) => {
                    voice_status.try_set(format!("Análise indisponível ({e}). Pausas só pela legenda."));
                    push("Não consegui analisar as vozes; pausas só pela legenda.".into());
                }
            }
        });
    });

    // Resumo curto para o topo: "Trecho 3 de 29 · sem legenda".
    let status = move || {
        let segs = segments.get()?;
        let current = state.get();
        let study = current.study().copied()?;
        let what = match &current {
            State::Awaiting(_) => "sua vez",
            State::CueReplay { .. } => "repetindo a fala",
            State::Paused(_) => "pausado",
            _ => help_label(study.help),
        };
        Some(format!("Trecho {} de {} · {what}", study.segment + 1, segs.len()))
    };

    let assess_card = move || match state.get() {
        State::Awaiting(s) => {
            // A sugestão (tecla N) segue a ordem sem legenda → EN → PT; as outras ficam à mão.
            let suggested = s.help.raised();
            let repeat_button = move |help: HelpLevel| {
                let is_suggested = help == suggested;
                view! {
                    <button class:suggested=is_suggested on:click=move |_| dispatch(Event::RepeatWith(help))>
                        {help_label(help)}
                        {is_suggested.then(|| view! { <kbd>"N"</kbd> })}
                    </button>
                }
            };
            Some(
                view! {
                    <div class="assess" on:click=|e| e.stop_propagation()>
                        <h2>"Entendeu este trecho?"</h2>
                        <div class="row">
                            <button class="primary" on:click=move |_| dispatch(Event::Understood)>
                                "Entendi" <kbd>"Enter"</kbd>
                            </button>
                            <Show when=move || s.max_help == HelpLevel::Pt>
                                <button on:click=move |_| dispatch(Event::Continue)>
                                    "Seguir sem entender" <kbd>"C"</kbd>
                                </button>
                            </Show>
                        </div>
                        <span class="label">"Não entendi? Repetir o trecho com:"</span>
                        <div class="row">
                            {repeat_button(HelpLevel::None)}
                            {repeat_button(HelpLevel::En)}
                            {repeat_button(HelpLevel::Pt)}
                        </div>
                        <div class="row">
                            <button class="ghost" on:click=move |_| replay_last_cue()>
                                "Ouvir só a última fala" <kbd>"F"</kbd>
                            </button>
                        </div>
                    </div>
                }
                .into_any(),
            )
        }
        State::Finished => {
            let (understood, total) = attempts.with(|a| (a.iter().filter(|a| a.understood).count(), a.len()));
            let next = next_episode.get_value().map(|next| {
                view! {
                    <button class="primary" on:click=move |_| go_to_episode(next.id.clone())>
                        {format!("Próximo episódio ({})", next.label)}
                    </button>
                }
            });
            let has_next = next.is_some();
            Some(
                view! {
                    <div class="assess" on:click=|e| e.stop_propagation()>
                        <h2>{if has_next { "Fim do episódio" } else { "Fim" }}</h2>
                        <p class="muted">
                            {format!("Nesta sessão: {understood} de {total} trechos marcados como entendidos.")}
                        </p>
                        <div class="row">
                            {next}
                            <button class:primary=!has_next on:click=move |_| on_back.run(())>
                                "Voltar à biblioteca"
                            </button>
                        </div>
                    </div>
                }
                .into_any(),
            )
        }
        _ => None,
    };

    let timeline_click = move |e: ev::MouseEvent| {
        e.stop_propagation();
        let (Some(duration), Some(target)) = (duration_ms.get_untracked(), e.current_target()) else {
            return;
        };
        let Ok(element) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(target) else {
            return;
        };
        let fraction = e.offset_x() as f64 / element.client_width().max(1) as f64;
        dispatch(Event::Seek {
            to_ms: (fraction * duration as f64) as u64,
        });
    };
    let percent = move |ms: u64| {
        let duration = duration_ms.get().unwrap_or(1).max(1);
        format!("{:.3}%", ms as f64 * 100.0 / duration as f64)
    };
    // Trecho atual destacado na linha do tempo.
    let current_range = move || {
        let segs = segments.get()?;
        // O índice pode estar velho por um instante quando os trechos mudam (ver `boundary`).
        let i = state.with(|s| s.study().map(|s| s.segment)).filter(|&i| i < segs.len())?;
        Some((percent(segs.start(i)), percent(segs.end(i) - segs.start(i))))
    };

    // Botão de legenda: mostra a atual e troca em ciclo (sem legenda → EN → PT → sem legenda).
    let current_help = move || state.with(|s| s.study().map_or(HelpLevel::None, |s| s.help));
    let help_short = move || match current_help() {
        HelpLevel::None => "CC",
        HelpLevel::En => "CC · EN",
        HelpLevel::Pt => "CC · PT",
    };
    let is_playing = move || matches!(state.get(), State::Playing(_) | State::CueReplay { .. });

    let back = move |_| {
        save_progress();
        on_back.run(());
    };
    let title = video.title.clone();
    let src = video.media_url.clone();
    let stop = |e: ev::MouseEvent| e.stop_propagation();

    view! {
        <div class="player" class:idle=move || idle.get() on:mousemove=move |_| wake()>
            <video
                node_ref=video_ref
                src=src
                on:click=move |_| {
                    settings_open.set(false);
                    dispatch(Event::TogglePause);
                }
                on:loadedmetadata=move |_| {
                    if let Some(v) = video_ref.get() {
                        duration_ms.set(Some((v.duration() * 1000.0) as u64));
                    }
                }
                on:ended=move |_| {
                    let event = segments.get_untracked().and_then(|segs| state.with_untracked(|s| s.boundary(&segs)));
                    if let Some((_, event)) = event {
                        dispatch(event);
                    }
                }
                on:error=move |_| {
                    let detail = video_ref
                        .get()
                        .and_then(|v| v.error())
                        .map(|e| format!("código {} — {}", e.code(), e.message()))
                        .unwrap_or_else(|| "sem detalhes".into());
                    push(format!("Erro ao tocar o vídeo: {detail}"));
                }
            ></video>

            <div class="subtitle">
                {move || {
                    let (primary, secondary) = lines.get();
                    view! {
                        {primary.into_iter().map(|line| view! { <p>{line}</p> }).collect_view()}
                        {secondary.into_iter().map(|line| view! { <p class="secondary">{line}</p> }).collect_view()}
                    }
                }}
            </div>

            <div class="overlay-top" on:click=stop>
                <button class="icon-btn" on:click=back title="Voltar à biblioteca">"←"</button>
                <span class="title">{title}</span>
                {move || status().map(|s| view! { <span class="chip">{s}</span> })}
                <span class="spacer"></span>
                {prev_episode.get_value().map(|prev| {
                    let title = format!("Episódio anterior ({})", prev.label);
                    view! {
                        <button class="icon-btn" title=title on:click=move |_| go_to_episode(prev.id.clone())>
                            "Anterior (" {prev.label.clone()} ")"
                        </button>
                    }
                })}
                {next_episode.get_value().map(|next| {
                    let title = format!("Próximo episódio ({})", next.label);
                    view! {
                        <button class="icon-btn" title=title on:click=move |_| go_to_episode(next.id.clone())>
                            "Próximo (" {next.label.clone()} ")"
                        </button>
                    }
                })}
                <Show when=move || voice_busy.get()>
                    <span class="chip busy" title=move || voice_status.get()>"analisando vozes"</span>
                </Show>
                <button
                    class="icon-btn"
                    class:on=move || settings_open.get()
                    title="Ajustes"
                    on:click=move |_| settings_open.update(|o| *o = !*o)
                >
                    "⚙"
                </button>
            </div>

            <Show when=move || settings_open.get()>
                <div class="settings" on:click=stop>
                    <section>
                        <h2>"Perguntas"</h2>
                        <div class="segmented">
                            {[(PauseFrequency::Fewer, "Menos"), (PauseFrequency::Normal, "Normal"), (PauseFrequency::More, "Mais")]
                                .into_iter()
                                .map(|(value, text)| {
                                    view! {
                                        <button class:active=move || frequency.get() == value on:click=move |_| frequency.set(value)>
                                            {text}
                                        </button>
                                    }
                                })
                                .collect_view()}
                        </div>
                        <span class="hint">"Com que frequência o vídeo para e pergunta se você entendeu."</span>
                    </section>
                    <section>
                        <h2>"Avançado"</h2>
                        <label class="switch">
                            "Usar troca de voz nas pausas"
                            <input
                                type="checkbox"
                                prop:checked=move || use_voices.get()
                                on:change=move |_| use_voices.update(|v| *v = !*v)
                            />
                        </label>
                        <span class="hint">{move || voice_status.get()}</span>
                        <div class="segmented">
                            <button class:active=move || strategy.get() == Strategy::Scored on:click=move |_| strategy.set(Strategy::Scored)>
                                "Pausa inteligente"
                            </button>
                            <button class:active=move || strategy.get() == Strategy::GapOnly on:click=move |_| strategy.set(Strategy::GapOnly)>
                                "Só pelas lacunas"
                            </button>
                        </div>
                    </section>
                </div>
            </Show>

            {assess_card}

            {move || toast.get().map(|t| view! { <div class="toast">{t}</div> })}

            <div class="overlay-bottom" on:click=stop>
                <div class="timeline" on:click=timeline_click title="Clique para navegar">
                    <div class="track">
                        {move || {
                            current_range()
                                .map(|(left, width)| view! { <div class="current" style:left=left style:width=width></div> })
                        }}
                        <div class="played" style:width=move || percent(now_ms.get())></div>
                        {move || {
                            segments
                                .get()
                                .map(|segs| {
                                    segs.pauses()
                                        .iter()
                                        .map(|&p| view! { <div class="marker" style:left=percent(p)></div> })
                                        .collect_view()
                                })
                        }}
                    </div>
                </div>
                <div class="controls">
                    <button
                        class="icon-btn play"
                        title="Tocar / pausar (Espaço)"
                        on:click=move |_| dispatch(Event::TogglePause)
                    >
                        {move || if is_playing() { pause_icon().into_any() } else { play_icon().into_any() }}
                    </button>
                    <button class="icon-btn" title="Voltar 5 s (←)" on:click=move |_| seek_by(-(ARROW_STEP_MS as i64))>
                        "−5 s"
                    </button>
                    <button class="icon-btn" title="Avançar 5 s (→)" on:click=move |_| seek_by(ARROW_STEP_MS as i64)>
                        "+5 s"
                    </button>
                    <button class="icon-btn" title="Repetir o trecho (R)" on:click=move |_| dispatch(Event::RepeatSegment)>
                        "Repetir trecho"
                    </button>
                    <button class="icon-btn" title="Ouvir só a última fala (F)" on:click=move |_| replay_last_cue()>
                        "Última fala"
                    </button>
                    <button
                        class="icon-btn"
                        class:on=move || current_help() != HelpLevel::None
                        title="Trocar legenda: sem, EN, PT (L)"
                        on:click=move |_| dispatch(Event::CycleHelp)
                    >
                        {help_short}
                    </button>
                    <span class="clock">
                        {move || clock(now_ms.get())} " / " {move || duration_ms.get().map(clock).unwrap_or_default()}
                    </span>
                </div>
            </div>
        </div>
    }
}

//! Player de estudo: vídeo sem legenda que pausa ao fim de cada trecho contextual e oferece
//! ajuda progressiva (EN → PT). A lógica vive em `aura_core::player`; aqui só executamos efeitos.

use std::{sync::Arc, time::Duration};

use aura_core::{
    cue_lookup::{CueIndex, replay_range},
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

#[derive(Clone, Copy)]
struct Track {
    index: RwSignal<Option<Arc<CueIndex>>>,
    offset_ms: RwSignal<i64>,
}

impl Track {
    fn new() -> Self {
        Self {
            index: RwSignal::new(None),
            offset_ms: RwSignal::new(0),
        }
    }
}

fn label(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "EN",
        Lang::PtBr => "PT",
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
    format!("{:02}:{:02}.{}", ms / 60_000, ms / 1000 % 60, ms % 1000 / 100)
}

#[component]
pub fn StudyPlayer() -> impl IntoView {
    let video_ref = NodeRef::<html::Video>::new();
    let src = RwSignal::new(None::<String>);
    let log = RwSignal::new(Vec::<String>::new());
    let en = Track::new();
    let pt = Track::new();
    let track_of = move |lang: Lang| match lang {
        Lang::En => en,
        Lang::PtBr => pt,
    };
    let mode = RwSignal::new(None::<Lang>);
    let now_ms = RwSignal::new(0u64);
    let duration_ms = RwSignal::new(None::<u64>);
    let strategy = RwSignal::new(Strategy::Scored);
    let frequency = RwSignal::new(PauseFrequency::More);
    let state = RwSignal::new(State::start());
    let attempts = RwSignal::new(Vec::<Attempt>::new());
    let video_path = RwSignal::new(None::<String>);
    // Troca de voz entre falas (análise nativa em segundo plano); vazia até a análise terminar.
    let voices = RwSignal::new(VoiceSimilarity::default());
    let use_voices = RwSignal::new(true);
    let voice_status = RwSignal::new(String::from("carregue vídeo e legenda EN"));

    let push = move |msg: String| log.update(|l| l.push(msg));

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
                    push(format!(
                        "trecho {}: {} (ajuda {:?}, {} repetição(ões))",
                        attempt.segment + 1,
                        if attempt.understood {
                            "entendi"
                        } else {
                            "continuei sem entender"
                        },
                        attempt.help_reached,
                        attempt.replays
                    ));
                    attempts.update(|a| a.push(attempt));
                }
            }
        }
    };

    let dispatch = move |event: Event| {
        let Some(segs) = segments.get_untracked() else {
            return;
        };
        let (next, effects) = player::transition(&state.get_untracked(), event, &segs);
        state.set(next);
        apply(effects);
    };

    // Motor de pausa: lê o tempo do vídeo e dispara o fim do trecho / da fala repetida.
    set_interval(
        move || {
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
        },
        Duration::from_millis(15),
    );

    // Pausas mudaram (legenda carregada, offset EN, estratégia): reancorar no trecho atual.
    Effect::new(move |_| {
        if segments.get().is_some() {
            dispatch(Event::Resegment {
                now_ms: now_ms.get_untracked(),
            });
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
            None => push("nenhuma fala antes deste ponto (carregue a legenda EN)".into()),
        }
    };
    let seek_by = move |delta: i64| {
        let to = now_ms.get_untracked().saturating_add_signed(delta);
        dispatch(Event::Seek {
            to_ms: to.min(duration_ms.get_untracked().unwrap_or(to)),
        });
    };

    let keys = window_event_listener(ev::keydown, move |e| {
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

    let lines = Memo::new(move |_| {
        let Some(lang) = mode.get() else { return Vec::new() };
        let track = track_of(lang);
        let (t, offset) = (now_ms.get(), track.offset_ms.get());
        track.index.with(|index| {
            index
                .as_ref()
                .map(|i| i.active(t, offset).iter().map(|c| c.text.clone()).collect())
                .unwrap_or_default()
        })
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
        voice_status.set("analisando vozes… (na primeira vez leva ~20 s por 10 min de vídeo)".into());
        let offset = en.offset_ms.get_untracked();
        spawn_local(async move {
            let result = api::analyze_voices(&path, index.cues(), offset).await;
            if generation.get_value() != current {
                return;
            }
            match result {
                Ok(found) => {
                    voice_status.set(format!("vozes: {} falas comparadas", found.0.len()));
                    voices.set(found);
                }
                Err(e) => {
                    voice_status.set("vozes: indisponível (pausas só pela legenda)".into());
                    push(format!("análise de vozes falhou: {e}"));
                }
            }
        });
    });

    let pick_video = move |_| {
        spawn_local(async move {
            let path = match api::pick_file("Vídeos", &["mp4", "m4v", "mkv", "webm"]).await {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(e) => return push(format!("erro no diálogo: {e}")),
            };
            push(format!("vídeo: {path}"));
            match api::media_url(&path).await {
                Ok(url) => {
                    state.set(State::start());
                    mode.set(None);
                    attempts.set(Vec::new());
                    duration_ms.set(None);
                    video_path.set(Some(path));
                    src.set(Some(url));
                }
                Err(e) => push(format!("erro em media_url: {e}")),
            }
        });
    };

    let pick_subtitles = move |lang: Lang| {
        spawn_local(async move {
            let path = match api::pick_file("Legendas SRT", &["srt"]).await {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(e) => return push(format!("erro no diálogo: {e}")),
            };
            match api::load_subtitles(&path).await {
                Ok(loaded) => {
                    push(format!(
                        "legenda {}: {} cues, {}{}, {} aviso(s)",
                        label(lang),
                        loaded.cues.len(),
                        loaded.encoding,
                        if loaded.had_encoding_errors {
                            " (com caracteres inválidos)"
                        } else {
                            ""
                        },
                        loaded.warnings.len()
                    ));
                    for warning in &loaded.warnings {
                        push(format!("  aviso: {warning}"));
                    }
                    track_of(lang)
                        .index
                        .set(Some(Arc::new(CueIndex::new(loaded.cues))));
                }
                Err(e) => push(format!("erro na legenda {}: {e}", label(lang))),
            }
        });
    };

    let status = move || {
        let segs = segments.get()?;
        let current = state.get();
        let study = current.study().copied();
        let what = match &current {
            State::Playing(s) if s.help == HelpLevel::None => "tocando",
            State::Playing(_) => "repetindo o trecho",
            State::Awaiting(_) => "aguardando sua avaliação",
            State::CueReplay { .. } => "repetindo a última fala",
            State::Paused(_) => "pausado",
            State::Finished => "fim do episódio",
        };
        Some(match study {
            Some(s) => format!(
                "Trecho {}/{} · {}–{} · ajuda: {:?} · repetições: {} · {what}",
                s.segment + 1,
                segs.len(),
                clock(segs.start(s.segment)),
                clock(segs.end(s.segment)),
                s.help,
                s.replays
            ),
            None => what.to_owned(),
        })
    };

    let panel = move || match state.get() {
        State::Awaiting(s) => {
            // A sugestão (tecla N) segue a ordem sem legenda → EN → PT; as outras ficam à mão.
            let suggested = s.help.raised();
            let repeat_button = move |help: HelpLevel| {
                let is_suggested = help == suggested;
                view! {
                    <button class:suggested=is_suggested on:click=move |_| dispatch(Event::RepeatWith(help))>
                        {help_label(help)}
                        {is_suggested.then_some(" (N)")}
                    </button>
                }
            };
            Some(
                view! {
                    <div class="panel">
                        <strong>"Entendeu este trecho?"</strong>
                        <button class="primary" on:click=move |_| dispatch(Event::Understood)>"Entendi (Enter)"</button>
                        <span class="group">
                            "Não entendi, repetir: "
                            {repeat_button(HelpLevel::None)}
                            {repeat_button(HelpLevel::En)}
                            {repeat_button(HelpLevel::Pt)}
                        </span>
                        <button on:click=move |_| replay_last_cue()>"Última fala (F)"</button>
                        <Show when=move || s.max_help == HelpLevel::Pt>
                            <button on:click=move |_| dispatch(Event::Continue)>"Continuar sem entender (C)"</button>
                        </Show>
                    </div>
                }
                .into_any(),
            )
        }
        State::Finished => {
            let (understood, total) = attempts.with(|a| (a.iter().filter(|a| a.understood).count(), a.len()));
            Some(
                view! {
                    <div class="panel">
                        <strong>"Fim do episódio"</strong>
                        {format!("{understood} de {total} trechos marcados como entendidos.")}
                    </div>
                }
                .into_any(),
            )
        }
        _ => None,
    };

    let timeline_click = move |e: ev::MouseEvent| {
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

    // "Mais ajuda" mostra para qual legenda vai trocar (sem legenda → EN → PT → sem legenda).
    let next_help = move || {
        let current = state.with(|s| s.study().map_or(HelpLevel::None, |s| s.help));
        format!("Mais ajuda → {} (L)", help_label(current.cycled()))
    };

    view! {
        <div class="toolbar">
            <button on:click=pick_video>"Escolher vídeo"</button>
            <button on:click=move |_| pick_subtitles(Lang::En)>"Legenda EN…"</button>
            <button on:click=move |_| pick_subtitles(Lang::PtBr)>"Legenda PT…"</button>
            <span class="spacer"></span>
            "Pausas: "
            <button class:active=move || strategy.get() == Strategy::Scored on:click=move |_| strategy.set(Strategy::Scored)>
                "Scored"
            </button>
            <button class:active=move || strategy.get() == Strategy::GapOnly on:click=move |_| strategy.set(Strategy::GapOnly)>
                "Só lacuna"
            </button>
            <span class="spacer-small"></span>
            "Perguntas: "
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
            <span class="spacer-small"></span>
            <button class:active=move || use_voices.get() on:click=move |_| use_voices.update(|v| *v = !*v)>
                "Usar vozes"
            </button>
        </div>
        <div class="status">{move || voice_status.get()}</div>
        <div class="stage">
            <video
                node_ref=video_ref
                src=move || src.get()
                on:click=move |_| dispatch(Event::TogglePause)
                on:loadedmetadata=move |_| {
                    if let Some(v) = video_ref.get() {
                        duration_ms.set(Some((v.duration() * 1000.0) as u64));
                        push(format!("metadados: duração {:.1}s, {}x{}", v.duration(), v.video_width(), v.video_height()));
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
                    push(format!("ERRO de mídia: {detail}"));
                }
            ></video>
            <div class="subtitle">
                {move || lines.get().into_iter().map(|line| view! { <p>{line}</p> }).collect_view()}
            </div>
        </div>
        <div class="timeline" on:click=timeline_click title="Clique para navegar">
            <div class="progress" style:width=move || percent(now_ms.get())></div>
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
        {panel}
        <div class="toolbar">
            <button on:click=move |_| dispatch(Event::TogglePause)>"⏯ (Espaço)"</button>
            <button on:click=move |_| seek_by(-(ARROW_STEP_MS as i64))>"−5 s (←)"</button>
            <button on:click=move |_| seek_by(ARROW_STEP_MS as i64)>"+5 s (→)"</button>
            <button on:click=move |_| dispatch(Event::RepeatSegment)>"Repetir trecho (R)"</button>
            <button on:click=move |_| replay_last_cue()>"Última fala (F)"</button>
            <button on:click=move |_| dispatch(Event::CycleHelp)>{next_help}</button>
            <span class="clock">{move || clock(now_ms.get())}</span>
        </div>
        <div class="status">{status}</div>
        <ul class="log">
            {move || log.get().into_iter().rev().map(|l| view! { <li>{l}</li> }).collect_view()}
        </ul>
    }
}

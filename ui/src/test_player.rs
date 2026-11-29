//! Player de teste: vídeo pelo servidor HTTP local (docs/decisoes/0001), legendas EN/PT
//! sobrepostas com troca exclusiva e offset por faixa. Será substituído pelo player de estudo (M4).

use std::{sync::Arc, time::Duration};

use aura_core::{cue_lookup::CueIndex, types::Lang};
use leptos::{html, prelude::*, task::spawn_local};
use wasm_bindgen::JsValue;

use crate::api;

/// Estado de uma faixa de legenda: cues indexados e offset próprio.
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

#[component]
pub fn TestPlayer() -> impl IntoView {
    let video_ref = NodeRef::<html::Video>::new();
    let (src, set_src) = signal(None::<String>);
    let (log, set_log) = signal(Vec::<String>::new());
    // Alvo do último seek pedido, para medir o erro quando `seeked` disparar.
    let (seek_target, set_seek_target) = signal(None::<f64>);
    let en = Track::new();
    let pt = Track::new();
    let track_of = move |lang: Lang| match lang {
        Lang::En => en,
        Lang::PtBr => pt,
    };
    // Legenda exibida: nenhuma, EN ou PT (nunca as duas).
    let mode = RwSignal::new(None::<Lang>);
    let now_ms = RwSignal::new(0u64);

    let push = move |msg: String| set_log.update(|l| l.push(msg));

    // `timeupdate` dispara só a cada ~250 ms; para a legenda trocar na hora certa, lemos o tempo a cada 50 ms.
    set_interval(
        move || {
            if let Some(video) = video_ref.get_untracked() {
                let t = (video.current_time() * 1000.0) as u64;
                if now_ms.get_untracked() != t {
                    now_ms.set(t);
                }
            }
        },
        Duration::from_millis(50),
    );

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

    let pick_video = move |_| {
        spawn_local(async move {
            let path = match api::pick_file("Vídeos", &["mp4", "m4v", "mkv", "webm"]).await {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(e) => return push(format!("erro no diálogo: {e}")),
            };
            push(format!("vídeo: {path}"));
            match api::media_url(&path).await {
                Ok(url) => set_src.set(Some(url)),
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
                        "legenda {}: {} cues, {}{}, {} aviso(s) — {path}",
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
                    mode.set(Some(lang));
                }
                Err(e) => push(format!("erro na legenda {}: {e}", label(lang))),
            }
        });
    };

    let seek_to = move |fraction: f64| {
        let Some(video) = video_ref.get() else { return };
        let duration = video.duration();
        if !duration.is_finite() {
            return push("duração ainda desconhecida".into());
        }
        let target = duration * fraction;
        set_seek_target.set(Some(target));
        video.set_current_time(target);
    };

    let report = move |_| {
        let Some(video) = video_ref.get() else { return };
        let has_rvfc =
            js_sys::Reflect::has(&video, &JsValue::from_str("requestVideoFrameCallback")).unwrap_or(false);
        push(format!(
            "requestVideoFrameCallback: {has_rvfc} | currentTime: {:.3}s",
            video.current_time()
        ));
    };

    let mode_button = move |target: Option<Lang>, text: &'static str| {
        view! {
            <button class:active=move || mode.get() == target on:click=move |_| mode.set(target)>
                {text}
            </button>
        }
    };

    let offset_controls = move || {
        mode.get().map(|lang| {
            let offset = track_of(lang).offset_ms;
            let nudge = move |delta: i64| offset.update(|o| *o += delta);
            view! {
                <span class="offset">
                    "Offset " {label(lang)} ": " {move || offset.get()} " ms "
                    <button on:click=move |_| nudge(-1000)>"−1 s"</button>
                    <button on:click=move |_| nudge(-100)>"−100 ms"</button>
                    <button on:click=move |_| nudge(100)>"+100 ms"</button>
                    <button on:click=move |_| nudge(1000)>"+1 s"</button>
                    <button on:click=move |_| offset.set(0)>"zerar"</button>
                </span>
            }
        })
    };

    view! {
        <h1>"Slash Aura — player de teste"</h1>
        <div class="toolbar">
            <button on:click=pick_video>"Escolher vídeo"</button>
            <button on:click=move |_| pick_subtitles(Lang::En)>"Legenda EN…"</button>
            <button on:click=move |_| pick_subtitles(Lang::PtBr)>"Legenda PT…"</button>
        </div>
        <div class="toolbar">
            "Legenda: " {mode_button(None, "Nenhuma")} {mode_button(Some(Lang::En), "EN")}
            {mode_button(Some(Lang::PtBr), "PT")} {offset_controls}
        </div>
        <div class="stage">
            <video
                node_ref=video_ref
                controls
                src=move || src.get()
                on:loadedmetadata=move |_| {
                    if let Some(v) = video_ref.get() {
                        push(format!("metadados: duração {:.3}s, {}x{}", v.duration(), v.video_width(), v.video_height()));
                    }
                }
                on:seeked=move |_| {
                    if let (Some(v), Some(target)) = (video_ref.get(), seek_target.get_untracked()) {
                        let now = v.current_time();
                        push(format!("seek: alvo {target:.3}s, obtido {now:.3}s, erro {:.1} ms", (now - target) * 1000.0));
                        set_seek_target.set(None);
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
        <div class="toolbar">
            <button on:click=move |_| seek_to(0.137)>"Seek 13,7%"</button>
            <button on:click=move |_| seek_to(0.5)>"Seek 50%"</button>
            <button on:click=move |_| seek_to(0.913)>"Seek 91,3%"</button>
            <button on:click=report>"Diagnóstico"</button>
        </div>
        <ul class="log">
            {move || log.get().into_iter().map(|l| view! { <li>{l}</li> }).collect_view()}
        </ul>
    }
}

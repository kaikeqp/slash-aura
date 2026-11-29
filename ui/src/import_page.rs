//! Importar episódio: vídeo (registrado pelo caminho) + legenda EN (obrigatória) + PT (opcional).

use leptos::{prelude::*, task::spawn_local};

use crate::{Screen, api, library_page::open_video};

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn stem(path: &str) -> String {
    let name = file_name(path);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .replace(['_', '.'], " ")
}

/// Um arquivo a escolher: ícone, explicação e o nome escolhido.
#[derive(Clone, Copy)]
struct Slot {
    icon: &'static str,
    title: &'static str,
    hint: &'static str,
    kind: &'static str,
    extensions: &'static [&'static str],
    optional: bool,
}

#[component]
pub fn ImportPage(screen: RwSignal<Screen>) -> impl IntoView {
    let video = RwSignal::new(None::<String>);
    let en = RwSignal::new(None::<String>);
    let pt = RwSignal::new(None::<String>);
    let title = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let pick = move |target: RwSignal<Option<String>>, slot: Slot| {
        spawn_local(async move {
            match api::pick_file(slot.kind, slot.extensions).await {
                Ok(Some(path)) => {
                    // Título sugerido a partir do nome do vídeo, se ainda não houver um.
                    if target == video && title.get_untracked().trim().is_empty() {
                        title.set(stem(&path));
                    }
                    target.set(Some(path));
                }
                Ok(None) => {}
                Err(e) => error.set(Some(e)),
            }
        })
    };

    let submit = move |_| {
        let (Some(video_path), Some(en_path)) = (video.get_untracked(), en.get_untracked()) else {
            return;
        };
        let (pt_path, title) = (pt.get_untracked(), title.get_untracked());
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match api::import_video(&video_path, &en_path, pt_path.as_deref(), Some(&title)).await {
                Ok(id) => open_video(id, screen, error),
                Err(e) => error.set(Some(e)),
            }
            busy.set(false);
        });
    };

    let row = move |target: RwSignal<Option<String>>, slot: Slot| {
        view! {
            <div class="file-row" class:done=move || target.with(Option::is_some)>
                <span class="icon">{move || if target.with(Option::is_some) { "✓" } else { slot.icon }}</span>
                <div class="info">
                    <div>
                        <strong>{slot.title}</strong>
                        {slot.optional.then(|| view! { <span class="muted">" (opcional)"</span> })}
                    </div>
                    <div class="name">
                        {move || target.get().map_or_else(|| slot.hint.to_owned(), |p| file_name(&p).to_owned())}
                    </div>
                </div>
                {slot.optional.then(|| view! {
                    <Show when=move || target.with(Option::is_some)>
                        <button class="link" on:click=move |_| target.set(None)>"tirar"</button>
                    </Show>
                })}
                <button on:click=move |_| pick(target, slot)>
                    {move || if target.with(Option::is_some) { "Trocar…" } else { "Escolher…" }}
                </button>
            </div>
        }
    };

    let srt: &'static [&'static str] = &["srt"];
    view! {
        <div class="page">
            <div class="page-header">
                <button class="ghost" on:click=move |_| screen.set(Screen::Library)>"← Biblioteca"</button>
                <h1>"Importar episódio"</h1>
            </div>
            <div class="import">
                {row(video, Slot {
                    icon: "🎬",
                    title: "Vídeo",
                    hint: "MP4, MKV ou WebM. Fica onde está: a biblioteca guarda só o caminho.",
                    kind: "Vídeos",
                    extensions: api::VIDEO_EXTENSIONS,
                    optional: false,
                })}
                {row(en, Slot {
                    icon: "🇬🇧",
                    title: "Legenda em inglês",
                    hint: "Arquivo .srt. Define onde o vídeo pausa.",
                    kind: "Legendas SRT",
                    extensions: srt,
                    optional: false,
                })}
                {row(pt, Slot {
                    icon: "🇧🇷",
                    title: "Legenda em português",
                    hint: "Arquivo .srt. Usada como ajuda quando a inglesa não basta.",
                    kind: "Legendas SRT",
                    extensions: srt,
                    optional: true,
                })}
                <label class="field-title">
                    <strong>"Título"</strong>
                    <input type="text" bind:value=title placeholder="nome do episódio" />
                </label>
                {move || error.get().map(|e| view! { <div class="notice">{e}</div> })}
                <div>
                    <button
                        class="primary"
                        disabled=move || busy.get() || video.with(Option::is_none) || en.with(Option::is_none)
                        on:click=submit
                    >
                        {move || if busy.get() { "Importando…" } else { "Importar e estudar" }}
                    </button>
                </div>
            </div>
        </div>
    }
}

//! Importar episódio: vídeo (registrado pelo caminho) + legenda EN (obrigatória) + PT (opcional).

use leptos::{prelude::*, task::spawn_local};

use crate::{Screen, api, library_page::open_video};

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn stem(path: &str) -> String {
    let name = file_name(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_owned()
}

#[component]
pub fn ImportPage(screen: RwSignal<Screen>) -> impl IntoView {
    let video = RwSignal::new(None::<String>);
    let en = RwSignal::new(None::<String>);
    let pt = RwSignal::new(None::<String>);
    let title = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let pick =
        move |target: RwSignal<Option<String>>, kind: &'static str, extensions: &'static [&'static str]| {
            spawn_local(async move {
                match api::pick_file(kind, extensions).await {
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

    let row = move |label: &'static str,
                    target: RwSignal<Option<String>>,
                    kind: &'static str,
                    extensions: &'static [&'static str],
                    optional: bool| {
        view! {
            <div class="field">
                <span class="label">{label}</span>
                <button on:click=move |_| pick(target, kind, extensions)>"Escolher…"</button>
                <span class="chosen">
                    {move || target.get().map_or_else(|| "nenhum arquivo".to_owned(), |p| file_name(&p).to_owned())}
                </span>
                {optional.then(|| view! {
                    <Show when=move || target.with(Option::is_some)>
                        <button on:click=move |_| target.set(None)>"tirar"</button>
                    </Show>
                })}
            </div>
        }
    };

    view! {
        <div class="toolbar">
            <button on:click=move |_| screen.set(Screen::Library)>"← Biblioteca"</button>
            <h1>"Importar episódio"</h1>
        </div>
        <div class="form">
            {row("Vídeo", video, "Vídeos", api::VIDEO_EXTENSIONS, false)}
            {row("Legenda em inglês", en, "Legendas SRT", &["srt"], false)}
            {row("Legenda em português (opcional)", pt, "Legendas SRT", &["srt"], true)}
            <div class="field">
                <span class="label">"Título"</span>
                <input type="text" bind:value=title placeholder="nome do episódio" />
            </div>
            <p class="hint">
                "O vídeo fica onde está: a biblioteca guarda só o caminho. As legendas são copiadas para o banco."
            </p>
            {move || error.get().map(|e| view! { <div class="notice">{e}</div> })}
            <button
                class="primary"
                disabled=move || busy.get() || video.with(Option::is_none) || en.with(Option::is_none)
                on:click=submit
            >
                {move || if busy.get() { "Importando…" } else { "Importar e estudar" }}
            </button>
        </div>
    }
}

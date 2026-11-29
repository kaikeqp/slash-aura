//! Biblioteca: episódios importados com progresso, abrir, remover e reapontar arquivo movido.

use std::sync::Arc;

use aura_core::library::VideoSummary;
use leptos::{prelude::*, task::spawn_local};

use crate::{Screen, api};

/// Abre um vídeo da biblioteca e troca para o player; erros vão para `message`.
pub fn open_video(id: String, screen: RwSignal<Screen>, message: RwSignal<Option<String>>) {
    spawn_local(async move {
        match api::open_video(&id).await {
            Ok(video) => screen.set(Screen::Watch(Arc::new(video))),
            Err(e) => message.set(Some(e)),
        }
    });
}

fn minutes(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

#[component]
pub fn LibraryPage(screen: RwSignal<Screen>) -> impl IntoView {
    let videos = RwSignal::new(None::<Vec<VideoSummary>>);
    let message = RwSignal::new(None::<String>);
    let confirm_delete = RwSignal::new(None::<String>);
    // (id, caminho) escolhido para reapontar que não parece o mesmo arquivo.
    let relink_conflict = RwSignal::new(None::<(String, String)>);

    let reload = move || {
        spawn_local(async move {
            match api::list_videos().await {
                Ok(list) => videos.set(Some(list)),
                Err(e) => message.set(Some(e)),
            }
        })
    };
    reload();

    let remove = move |id: String| {
        spawn_local(async move {
            if let Err(e) = api::delete_video(&id).await {
                message.set(Some(e));
            }
            confirm_delete.set(None);
            reload();
        })
    };

    let relink = move |id: String, path: Option<String>, force: bool| {
        spawn_local(async move {
            let path = match path {
                Some(path) => path,
                None => match api::pick_file("Vídeos", api::VIDEO_EXTENSIONS).await {
                    Ok(Some(path)) => path,
                    Ok(None) => return,
                    Err(e) => return message.set(Some(e)),
                },
            };
            match api::relink_video(&id, &path, force).await {
                Ok(()) => {
                    relink_conflict.set(None);
                    message.set(Some("Vídeo reapontado.".into()));
                    reload();
                }
                Err(e) if e == "DIFFERENT_FILE" => relink_conflict.set(Some((id, path))),
                Err(e) => message.set(Some(e)),
            }
        })
    };

    let card = move |video: VideoSummary| {
        let progress = video
            .duration_ms
            .map_or(0.0, |d| video.position_ms as f64 * 100.0 / d.max(1) as f64);
        let duration = video
            .duration_ms
            .map(|d| format!(" · {}", minutes(d)))
            .unwrap_or_default();
        let (open_id, relink_id, delete_id, confirm_id) = (
            video.id.clone(),
            video.id.clone(),
            video.id.clone(),
            video.id.clone(),
        );
        let is_confirming = move || confirm_delete.get().as_deref() == Some(confirm_id.as_str());
        let main_action = if video.file_found {
            let label = if video.position_ms > 0 {
                "Continuar"
            } else {
                "Estudar"
            };
            view! {
                <button class="primary" on:click=move |_| open_video(open_id.clone(), screen, message)>{label}</button>
            }
            .into_any()
        } else {
            view! { <button on:click=move |_| relink(relink_id.clone(), None, false)>"Reapontar arquivo…"</button> }
                .into_any()
        };
        view! {
            <div class="card">
                <div class="card-head">
                    <strong>{video.title.clone()}</strong>
                    {(!video.file_found).then(|| view! { <span class="badge">"arquivo não encontrado"</span> })}
                </div>
                <div class="bar">
                    <div class="fill" style:width=format!("{progress:.1}%")></div>
                </div>
                <div class="meta">
                    {format!("{} de {} trechos entendidos{duration}", video.understood, video.attempts)}
                </div>
                <div class="path">{video.path.clone()}</div>
                <div class="actions">
                    {main_action}
                    <Show
                        when=is_confirming
                        fallback=move || {
                            let id = delete_id.clone();
                            view! { <button on:click=move |_| confirm_delete.set(Some(id.clone()))>"Remover"</button> }
                        }
                    >
                        {
                            let id = video.id.clone();
                            view! {
                                "Remover da biblioteca? O arquivo de vídeo não é apagado. "
                                <button class="danger" on:click=move |_| remove(id.clone())>"Remover"</button>
                                <button on:click=move |_| confirm_delete.set(None)>"Cancelar"</button>
                            }
                        }
                    </Show>
                </div>
            </div>
        }
    };

    view! {
        <div class="toolbar">
            <h1>"Biblioteca"</h1>
            <span class="spacer"></span>
            <button class="primary" on:click=move |_| screen.set(Screen::Import)>"Importar episódio"</button>
        </div>
        {move || message.get().map(|m| view! { <div class="notice" on:click=move |_| message.set(None)>{m}</div> })}
        {move || {
            relink_conflict
                .get()
                .map(|(id, path)| {
                    let (id_force, path_force) = (id.clone(), path.clone());
                    view! {
                        <div class="notice">
                            "O arquivo escolhido não parece o mesmo vídeo (tamanho ou conteúdo diferentes). "
                            <button on:click=move |_| relink(id_force.clone(), Some(path_force.clone()), true)>
                                "Usar mesmo assim"
                            </button>
                            <button on:click=move |_| relink_conflict.set(None)>"Cancelar"</button>
                        </div>
                    }
                })
        }}
        {move || match videos.get() {
            None => view! { <p>"Carregando…"</p> }.into_any(),
            Some(list) if list.is_empty() => {
                view! {
                    <p class="empty">
                        "Nenhum episódio ainda. Importe um vídeo com a legenda em inglês (e, se tiver, a em português)."
                    </p>
                }
                    .into_any()
            }
            Some(list) => view! { <div class="cards">{list.into_iter().map(card).collect_view()}</div> }.into_any(),
        }}
    }
}

//! Biblioteca: episódios importados com miniatura e progresso; abrir, remover e reapontar.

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
    // Miniaturas de vídeos antigos são geradas em segundo plano: recarrega uma vez para mostrá-las.
    set_timeout(reload, std::time::Duration::from_secs(3));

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
        let watched = video
            .duration_ms
            .map_or(0.0, |d| video.position_ms as f64 * 100.0 / d.max(1) as f64);
        let mut meta = Vec::new();
        if let Some(d) = video.duration_ms {
            meta.push(minutes(d));
        }
        if video.attempts > 0 {
            meta.push(format!(
                "{} de {} trechos entendidos",
                video.understood, video.attempts
            ));
        } else {
            meta.push("ainda não estudado".into());
        }
        let found = video.file_found;
        let (open_id, thumb_id, relink_id, delete_id, confirm_id) = (
            video.id.clone(),
            video.id.clone(),
            video.id.clone(),
            video.id.clone(),
            video.id.clone(),
        );
        let open_thumb = move |_| {
            if found {
                open_video(thumb_id.clone(), screen, message);
            }
        };
        let is_confirming = move || confirm_delete.get().as_deref() == Some(confirm_id.as_str());
        let label = if video.position_ms > 0 {
            "Continuar"
        } else {
            "Estudar"
        };
        let main_action = move || {
            if found {
                let id = open_id.clone();
                view! { <button class="primary" on:click=move |_| open_video(id.clone(), screen, message)>{label}</button> }
                    .into_any()
            } else {
                let id = relink_id.clone();
                view! { <button on:click=move |_| relink(id.clone(), None, false)>"Reapontar arquivo…"</button> }
                    .into_any()
            }
        };
        view! {
            <div class="card">
                <div class="thumb" class:missing=!found on:click=open_thumb title=video.path.clone()>
                    {match video.thumbnail_url.clone() {
                        Some(url) => view! { <img src=url alt="" /> }.into_any(),
                        None => view! { <span>"🎬"</span> }.into_any(),
                    }}
                    {found.then(|| view! { <div class="play-hint">"▶"</div> })}
                    <div class="progress">
                        <div style:width=format!("{watched:.1}%")></div>
                    </div>
                </div>
                <div class="card-body">
                    <div class="card-title">{video.title.clone()}</div>
                    <div class="card-meta">{meta.join(" · ")}</div>
                    {(!found).then(|| view! { <span class="badge">"arquivo não encontrado"</span> })}
                    <div class="card-actions">
                        <Show
                            when=is_confirming
                            fallback=move || {
                                let id = delete_id.clone();
                                view! {
                                    {main_action()}
                                    <span class="spacer"></span>
                                    <button class="link" on:click=move |_| confirm_delete.set(Some(id.clone()))>
                                        "Remover"
                                    </button>
                                }
                            }
                        >
                            {
                                let id = video.id.clone();
                                view! {
                                    <span class="muted">"Remover? O vídeo não é apagado."</span>
                                    <button class="danger" on:click=move |_| remove(id.clone())>"Remover"</button>
                                    <button class="link" on:click=move |_| confirm_delete.set(None)>"Cancelar"</button>
                                }
                            }
                        </Show>
                    </div>
                </div>
            </div>
        }
    };

    view! {
        <div class="page">
            <div class="page-header">
                <div class="brand">
                    <span class="logo"></span>
                    <h1>"Slash Aura"</h1>
                    <span class="muted">"Biblioteca"</span>
                </div>
                <span class="spacer"></span>
                <button class="primary" on:click=move |_| screen.set(Screen::Import)>"+ Importar episódio"</button>
            </div>
            {move || {
                message
                    .get()
                    .map(|m| {
                        view! {
                            <div class="notice">
                                {m} <span class="spacer"></span>
                                <button class="link" on:click=move |_| message.set(None)>"✕"</button>
                            </div>
                        }
                    })
            }}
            {move || {
                relink_conflict
                    .get()
                    .map(|(id, path)| {
                        view! {
                            <div class="notice">
                                "O arquivo escolhido não parece o mesmo vídeo (tamanho ou conteúdo diferentes)."
                                <span class="spacer"></span>
                                <button on:click=move |_| relink(id.clone(), Some(path.clone()), true)>
                                    "Usar mesmo assim"
                                </button>
                                <button class="link" on:click=move |_| relink_conflict.set(None)>"Cancelar"</button>
                            </div>
                        }
                    })
            }}
            {move || match videos.get() {
                None => view! { <p class="muted">"Carregando…"</p> }.into_any(),
                Some(list) if list.is_empty() => {
                    view! {
                        <div class="empty">
                            <span class="big">"🎬"</span>
                            <h2>"Nenhum episódio ainda"</h2>
                            <span>"Importe um vídeo com a legenda em inglês (e, se tiver, a em português)."</span>
                            <button class="primary" on:click=move |_| screen.set(Screen::Import)>
                                "+ Importar episódio"
                            </button>
                        </div>
                    }
                        .into_any()
                }
                Some(list) => view! { <div class="cards">{list.into_iter().map(card).collect_view()}</div> }.into_any(),
            }}
        </div>
    }
}

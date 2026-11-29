//! Biblioteca por tipo: séries (agrupadas em temporadas e episódios), filmes e vídeos.
//! Abrir, remover e reapontar arquivo movido.

use std::sync::Arc;

use aura_core::library::{MediaKind, VideoSummary, episode_code, series_continue};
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

/// Episódio a retomar numa série e o texto do botão ("Continuar T1E02" / "Começar T1E01").
fn continue_action(episodes: &[VideoSummary]) -> Option<(String, String)> {
    let target = series_continue(episodes)?;
    let info = target.episode.as_ref()?;
    let started = episodes.iter().any(|e| e.last_opened_at.is_some());
    let verb = if started { "Continuar" } else { "Começar" };
    Some((
        target.id.clone(),
        format!("{verb} {}", episode_code(info.season, info.episode)),
    ))
}

fn minutes(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Series,
    Movies,
    Videos,
}

impl Tab {
    fn of(kind: MediaKind) -> Self {
        match kind {
            MediaKind::Episode => Self::Series,
            MediaKind::Movie => Self::Movies,
            MediaKind::Video => Self::Videos,
        }
    }
}

/// Episódios de uma série, na ordem da biblioteca (mais recente primeiro).
#[derive(Clone)]
struct SeriesGroup {
    id: String,
    title: String,
    episodes: Vec<VideoSummary>,
}

fn group_series(videos: &[VideoSummary]) -> Vec<SeriesGroup> {
    let mut groups: Vec<SeriesGroup> = Vec::new();
    for video in videos {
        let Some(info) = &video.episode else { continue };
        match groups.iter_mut().find(|g| g.id == info.series_id) {
            Some(group) => group.episodes.push(video.clone()),
            None => groups.push(SeriesGroup {
                id: info.series_id.clone(),
                title: info.series_title.clone(),
                episodes: vec![video.clone()],
            }),
        }
    }
    groups
}

/// Rótulo do episódio dentro da temporada: "E02 · título" (sem repetir "Episódio 2").
fn episode_label(video: &VideoSummary) -> String {
    match &video.episode {
        Some(info) if video.title == format!("Episódio {}", info.episode) => {
            format!("Episódio {}", info.episode)
        }
        Some(info) => format!("E{:02} · {}", info.episode, video.title),
        None => video.title.clone(),
    }
}

#[component]
pub fn LibraryPage(screen: RwSignal<Screen>) -> impl IntoView {
    let videos = RwSignal::new(None::<Vec<VideoSummary>>);
    let message = RwSignal::new(None::<String>);
    let confirm_delete = RwSignal::new(None::<String>);
    // (id, caminho) escolhido para reapontar que não parece o mesmo arquivo.
    let relink_conflict = RwSignal::new(None::<(String, String)>);
    // Aba inicial: a do vídeo aberto mais recentemente (até o usuário trocar).
    let tab = RwSignal::new(None::<Tab>);
    let open_series = RwSignal::new(None::<String>);

    let reload = move || {
        spawn_local(async move {
            // `try_`: a resposta pode chegar depois de a biblioteca sair da tela.
            match api::list_videos().await {
                Ok(list) => {
                    if tab.try_get_untracked() == Some(None) {
                        tab.try_set(Some(list.first().map_or(Tab::Series, |v| Tab::of(v.kind))));
                    }
                    videos.try_set(Some(list));
                }
                Err(e) => {
                    message.try_set(Some(e));
                }
            }
        })
    };
    reload();
    // Miniaturas de vídeos antigos são geradas em segundo plano: recarrega uma vez para mostrá-las.
    if let Ok(handle) = set_timeout_with_handle(reload, std::time::Duration::from_secs(3)) {
        on_cleanup(move || handle.clear());
    }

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

    let thumb = |url: Option<String>| match url {
        Some(url) => view! { <img src=url alt="" /> }.into_any(),
        None => view! { <span></span> }.into_any(),
    };

    // Cartão de um vídeo (filme, vídeo ou episódio).
    let toggle_seen = move |id: String, completed: bool| {
        spawn_local(async move {
            if let Err(e) = api::set_completed(&id, completed).await {
                message.set(Some(e));
            }
            reload();
        })
    };

    // `highlight`: é o episódio que "continuar" abriria.
    let video_card = move |video: VideoSummary, label: String, highlight: bool| {
        let watched = video
            .duration_ms
            .map_or(0.0, |d| video.position_ms as f64 * 100.0 / d.max(1) as f64);
        let mut meta = Vec::new();
        if let Some(d) = video.duration_ms {
            meta.push(minutes(d));
        }
        meta.push(if video.attempts > 0 {
            format!("{} de {} trechos entendidos", video.understood, video.attempts)
        } else {
            "ainda não estudado".into()
        });
        let found = video.file_found;
        let video_completed = video.completed;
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
        let action_label = if video.position_ms > 0 {
            "Continuar"
        } else {
            "Estudar"
        };
        let main_action = move || {
            if found {
                let id = open_id.clone();
                view! {
                    <button class="primary" on:click=move |_| open_video(id.clone(), screen, message)>{action_label}</button>
                }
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
                    {thumb(video.thumbnail_url.clone())}
                    {found.then(|| view! { <div class="play-hint">{crate::study_player::play_icon()}</div> })}
                    <div class="progress">
                        <div style:width=format!("{watched:.1}%")></div>
                    </div>
                </div>
                <div class="card-body">
                    <div class="card-title">{label}</div>
                    <div class="card-meta">{meta.join(" · ")}</div>
                    <div class="tags">
                        {highlight.then(|| view! { <span class="tag next">"continuar aqui"</span> })}
                        {video.completed.then(|| view! { <span class="tag done">"visto"</span> })}
                    </div>
                    {(!found).then(|| view! { <span class="badge">"arquivo não encontrado"</span> })}
                    <div class="card-actions">
                        <Show
                            when=is_confirming
                            fallback=move || {
                                let id = delete_id.clone();
                                let seen_id = id.clone();
                                let completed = video_completed;
                                view! {
                                    {main_action()}
                                    <span class="spacer"></span>
                                    <button class="link" on:click=move |_| toggle_seen(seen_id.clone(), !completed)>
                                        {if completed { "Desmarcar visto" } else { "Marcar visto" }}
                                    </button>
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

    // Cartão de uma série: miniatura do episódio mais recente e resumo.
    let series_card = move |group: SeriesGroup| {
        let latest = &group.episodes[0];
        let mut seasons: Vec<u32> = group
            .episodes
            .iter()
            .filter_map(|e| e.episode.as_ref().map(|i| i.season))
            .collect();
        seasons.sort_unstable();
        seasons.dedup();
        let (understood, attempts) = group
            .episodes
            .iter()
            .fold((0, 0), |(u, a), e| (u + e.understood, a + e.attempts));
        let n = group.episodes.len();
        let mut meta = vec![
            format!("{n} episódio{}", if n == 1 { "" } else { "s" }),
            format!(
                "{} temporada{}",
                seasons.len(),
                if seasons.len() == 1 { "" } else { "s" }
            ),
        ];
        if attempts > 0 {
            meta.push(format!("{understood} de {attempts} trechos entendidos"));
        }
        let last_seen = latest
            .last_opened_at
            .and(latest.episode.as_ref())
            .map(|i| format!("Último visto: T{}E{:02}", i.season, i.episode));
        // Clicar na miniatura retoma a série; sem nada para retomar, abre a lista de episódios.
        let resume = continue_action(&group.episodes);
        if resume.is_none() {
            meta.push("série concluída".into());
        }
        let (thumb_resume, thumb_series) = (resume.clone(), group.id.clone());
        let open_thumb = move |_| match &thumb_resume {
            Some((id, _)) => open_video(id.clone(), screen, message),
            None => open_series.set(Some(thumb_series.clone())),
        };
        view! {
            <div class="card">
                <div class="thumb" on:click=open_thumb>
                    {thumb(latest.thumbnail_url.clone())}
                    {resume.is_some().then(|| view! { <div class="play-hint">{crate::study_player::play_icon()}</div> })}
                </div>
                <div class="card-body">
                    <div class="card-title">{group.title.clone()}</div>
                    <div class="card-meta">{meta.join(" · ")}</div>
                    {last_seen.map(|s| view! { <div class="card-meta">{s}</div> })}
                    <div class="card-actions">
                        {resume.map(|(id, label)| {
                            view! {
                                <button class="primary" on:click=move |_| open_video(id.clone(), screen, message)>
                                    {label}
                                </button>
                            }
                        })}
                        {
                            let id = group.id.clone();
                            view! { <button on:click=move |_| open_series.set(Some(id.clone()))>"Episódios"</button> }
                        }
                    </div>
                </div>
            </div>
        }
    };

    // Uma série aberta: temporadas em ordem, episódios em ordem.
    let series_detail = move |group: SeriesGroup| {
        let resume = continue_action(&group.episodes);
        let resume_id = resume.as_ref().map(|(id, _)| id.clone());
        let mut episodes = group.episodes.clone();
        episodes.sort_by_key(|e| e.episode.as_ref().map(|i| (i.season, i.episode)));
        let mut seasons: Vec<u32> = episodes
            .iter()
            .filter_map(|e| e.episode.as_ref().map(|i| i.season))
            .collect();
        seasons.dedup();
        view! {
            <div class="series-header">
                <button class="ghost" on:click=move |_| open_series.set(None)>"Todas as séries"</button>
                <h2 class="series-title">{group.title.clone()}</h2>
                <span class="spacer"></span>
                {resume.map(|(id, label)| {
                    view! {
                        <button class="primary" on:click=move |_| open_video(id.clone(), screen, message)>{label}</button>
                    }
                })}
            </div>
            {seasons
                .into_iter()
                .map(|season| {
                    let cards = episodes
                        .iter()
                        .filter(|e| e.episode.as_ref().is_some_and(|i| i.season == season))
                        .map(|e| video_card(e.clone(), episode_label(e), resume_id.as_deref() == Some(e.id.as_str())))
                        .collect_view();
                    view! {
                        <section class="season">
                            <h3>{format!("Temporada {season}")}</h3>
                            <div class="cards">{cards}</div>
                        </section>
                    }
                })
                .collect_view()}
        }
    };

    let empty = move |what: &'static str| {
        view! {
            <div class="empty">
                <h2>{format!("Nenhum{what} ainda")}</h2>
                <span>"Importe um vídeo com a legenda em inglês (e, se tiver, a em português)."</span>
                <button class="primary" on:click=move |_| screen.set(Screen::Import)>"Importar"</button>
            </div>
        }
    };

    let content = move || {
        let Some(list) = videos.get() else {
            return view! { <p class="muted">"Carregando…"</p> }.into_any();
        };
        match tab.get().unwrap_or(Tab::Series) {
            Tab::Series => {
                let groups = group_series(&list);
                if let Some(group) = open_series
                    .get()
                    .and_then(|id| groups.iter().find(|g| g.id == id).cloned())
                {
                    return series_detail(group).into_any();
                }
                if groups.is_empty() {
                    return empty("a série").into_any();
                }
                view! { <div class="cards">{groups.into_iter().map(series_card).collect_view()}</div> }
                    .into_any()
            }
            current => {
                let kind = if current == Tab::Movies {
                    MediaKind::Movie
                } else {
                    MediaKind::Video
                };
                let items: Vec<VideoSummary> = list.into_iter().filter(|v| v.kind == kind).collect();
                if items.is_empty() {
                    return empty(if kind == MediaKind::Movie {
                        " filme"
                    } else {
                        " vídeo"
                    })
                    .into_any();
                }
                view! {
                    <div class="cards">
                        {items
                            .into_iter()
                            .map(|v| {
                                let label = v.title.clone();
                                video_card(v, label, false)
                            })
                            .collect_view()}
                    </div>
                }
                .into_any()
            }
        }
    };

    let count = move |t: Tab| {
        videos.with(|list| match list {
            Some(list) if t == Tab::Series => group_series(list).len(),
            Some(list) => list.iter().filter(|v| Tab::of(v.kind) == t).count(),
            None => 0,
        })
    };
    let tab_button = move |t: Tab, label: &'static str| {
        view! {
            <button
                class:active=move || tab.get() == Some(t)
                on:click=move |_| {
                    tab.set(Some(t));
                    open_series.set(None);
                }
            >
                {label}
                <span class="count">{move || count(t)}</span>
            </button>
        }
    };

    view! {
        <div class="page">
            <div class="page-header">
                <div class="brand">
                    <span class="logo"></span>
                    <h1>"Slash Aura"</h1>
                </div>
                <span class="spacer"></span>
                <button class="primary" on:click=move |_| screen.set(Screen::Import)>"Importar"</button>
            </div>
            <nav class="tabs">
                {tab_button(Tab::Series, "Séries")}
                {tab_button(Tab::Movies, "Filmes")}
                {tab_button(Tab::Videos, "Vídeos")}
                <button disabled title="Em breve">"Músicas" <span class="count">"em breve"</span></button>
            </nav>
            {move || {
                message
                    .get()
                    .map(|m| {
                        view! {
                            <div class="notice">
                                {m} <span class="spacer"></span>
                                <button class="link" on:click=move |_| message.set(None)>"Fechar"</button>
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
            {content}
        </div>
    }
}

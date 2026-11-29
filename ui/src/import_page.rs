//! Importar: vídeo (registrado pelo caminho) + legenda EN (obrigatória) + PT (opcional), classificado
//! como episódio de série, filme ou vídeo.

use aura_core::library::{ImportKind, MediaKind, SeriesChoice, parse_episode_name};
use leptos::{prelude::*, task::spawn_local};

use crate::{Screen, api, library_page::open_video};

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn raw_stem(path: &str) -> &str {
    let name = file_name(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn pretty_stem(path: &str) -> String {
    raw_stem(path).replace(['_', '.'], " ")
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

/// Valor do `<select>` de série que significa "criar uma nova".
const NEW_SERIES: &str = "";

#[component]
pub fn ImportPage(screen: RwSignal<Screen>) -> impl IntoView {
    let video = RwSignal::new(None::<String>);
    let en = RwSignal::new(None::<String>);
    let pt = RwSignal::new(None::<String>);
    let title = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let kind = RwSignal::new(MediaKind::Video);
    // Séries já existentes (id, nome), para escolher ou reconhecer pelo nome do arquivo.
    let known_series = RwSignal::new(Vec::<(String, String)>::new());
    let series_choice = RwSignal::new(NEW_SERIES.to_owned());
    let new_series = RwSignal::new(String::new());
    let season = RwSignal::new(String::from("1"));
    let episode = RwSignal::new(String::from("1"));

    spawn_local(async move {
        if let Ok(videos) = api::list_videos().await {
            let mut series: Vec<(String, String)> = videos
                .into_iter()
                .filter_map(|v| v.episode.map(|e| (e.series_id, e.series_title)))
                .collect();
            series.sort_by_key(|(_, title)| title.to_lowercase());
            series.dedup_by(|a, b| a.0 == b.0);
            known_series.set(series);
        }
    });

    // Ao escolher o vídeo: "Show.S01E02" vira episódio da série "Show"; senão, título pelo nome.
    let video_chosen = move |path: &str| match parse_episode_name(raw_stem(path)) {
        Some((name, s, e)) => {
            kind.set(MediaKind::Episode);
            season.set(s.to_string());
            episode.set(e.to_string());
            let existing = known_series.with_untracked(|list| {
                list.iter()
                    .find(|(_, title)| title.eq_ignore_ascii_case(name.trim()))
                    .map(|(id, _)| id.clone())
            });
            match existing {
                Some(id) => series_choice.set(id),
                None => {
                    series_choice.set(NEW_SERIES.to_owned());
                    new_series.set(name);
                }
            }
        }
        None => {
            if title.get_untracked().trim().is_empty() {
                title.set(pretty_stem(path));
            }
        }
    };

    let pick = move |target: RwSignal<Option<String>>, slot: Slot| {
        spawn_local(async move {
            match api::pick_file(slot.kind, slot.extensions).await {
                Ok(Some(path)) => {
                    if target == video {
                        video_chosen(&path);
                    }
                    target.set(Some(path));
                }
                Ok(None) => {}
                Err(e) => error.set(Some(e)),
            }
        })
    };

    let import_kind = move || -> Result<ImportKind, String> {
        Ok(match kind.get_untracked() {
            MediaKind::Movie => ImportKind::Movie,
            MediaKind::Video => ImportKind::Video,
            MediaKind::Episode => {
                let number = |s: RwSignal<String>, what: &str| {
                    s.get_untracked()
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|&n| n > 0)
                        .ok_or(format!("{what} precisa ser um número a partir de 1."))
                };
                let series = match series_choice.get_untracked() {
                    id if id == NEW_SERIES => {
                        let name = new_series.get_untracked();
                        if name.trim().is_empty() {
                            return Err("Informe o nome da série.".into());
                        }
                        SeriesChoice::New(name.trim().to_owned())
                    }
                    id => SeriesChoice::Existing(id),
                };
                ImportKind::Episode {
                    series,
                    season: number(season, "Temporada")?,
                    episode: number(episode, "Episódio")?,
                }
            }
        })
    };

    let submit = move |_| {
        let (Some(video_path), Some(en_path)) = (video.get_untracked(), en.get_untracked()) else {
            return;
        };
        let import_kind = match import_kind() {
            Ok(k) => k,
            Err(e) => return error.set(Some(e)),
        };
        let (pt_path, title) = (pt.get_untracked(), title.get_untracked());
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match api::import_video(
                &video_path,
                &en_path,
                pt_path.as_deref(),
                Some(&title),
                &import_kind,
            )
            .await
            {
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

    let kind_button = move |value: MediaKind, label: &'static str| {
        view! { <button class:active=move || kind.get() == value on:click=move |_| kind.set(value)>{label}</button> }
    };

    let srt: &'static [&'static str] = &["srt"];
    view! {
        <div class="page">
            <div class="page-header">
                <button class="ghost" on:click=move |_| screen.set(Screen::Library)>"← Biblioteca"</button>
                <h1>"Importar"</h1>
            </div>
            <div class="import">
                <div class="segmented kinds">
                    {kind_button(MediaKind::Episode, "📺 Episódio de série")}
                    {kind_button(MediaKind::Movie, "🎞 Filme")}
                    {kind_button(MediaKind::Video, "▶ Vídeo")}
                    <button disabled title="Em breve">"♪ Música"</button>
                </div>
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
                <Show when=move || kind.get() == MediaKind::Episode>
                    <div class="series-fields">
                        <label class="field-title">
                            <strong>"Série"</strong>
                            <select
                                prop:value=move || series_choice.get()
                                on:change=move |e| series_choice.set(event_target_value(&e))
                            >
                                <option value=NEW_SERIES>"+ Nova série"</option>
                                {move || {
                                    known_series
                                        .get()
                                        .into_iter()
                                        .map(|(id, name)| view! { <option value=id>{name}</option> })
                                        .collect_view()
                                }}
                            </select>
                        </label>
                        <Show when=move || series_choice.with(|c| c == NEW_SERIES)>
                            <label class="field-title">
                                <strong>"Nome da nova série"</strong>
                                <input type="text" bind:value=new_series placeholder="ex.: Friends" />
                            </label>
                        </Show>
                        <div class="numbers">
                            <label class="field-title">
                                <strong>"Temporada"</strong>
                                <input type="number" min="1" bind:value=season />
                            </label>
                            <label class="field-title">
                                <strong>"Episódio"</strong>
                                <input type="number" min="1" bind:value=episode />
                            </label>
                        </div>
                    </div>
                </Show>
                <label class="field-title">
                    <strong>
                        {move || if kind.get() == MediaKind::Episode { "Título do episódio (opcional)" } else { "Título" }}
                    </strong>
                    <input type="text" bind:value=title placeholder=move || {
                        if kind.get() == MediaKind::Episode { "ex.: The One Where It All Began" } else { "nome do vídeo" }
                    } />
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

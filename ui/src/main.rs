mod api;
mod import_page;
mod library_page;
mod study_player;

use std::sync::Arc;

use aura_core::library::OpenedVideo;
use leptos::prelude::*;

/// Tela atual do app.
#[derive(Clone)]
pub enum Screen {
    Library,
    Import,
    Watch(Arc<OpenedVideo>),
}

#[component]
fn App() -> impl IntoView {
    let screen = RwSignal::new(Screen::Library);
    move || match screen.get() {
        Screen::Library => view! { <library_page::LibraryPage screen /> }.into_any(),
        Screen::Import => view! { <import_page::ImportPage screen /> }.into_any(),
        Screen::Watch(video) => {
            let on_back = Callback::new(move |()| screen.set(Screen::Library));
            let on_switch = Callback::new(move |next| screen.set(Screen::Watch(next)));
            view! { <study_player::StudyPlayer video on_back on_switch /> }.into_any()
        }
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        console_error_panic_hook::hook(info);
        api::report_panic(&info.to_string());
    }));
    leptos::mount::mount_to_body(App);
}

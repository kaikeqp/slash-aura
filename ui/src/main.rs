mod api;
mod study_player;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(study_player::StudyPlayer);
}

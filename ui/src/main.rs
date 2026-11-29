mod api;
mod test_player;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(test_player::TestPlayer);
}

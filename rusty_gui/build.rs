include!("../assets/icon_res.rs");

fn main() {
    embed_app_icon("../assets/rusty-wallpaper.ico");
    slint_build::compile(".").unwrap();
}

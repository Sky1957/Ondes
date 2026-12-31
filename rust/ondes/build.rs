fn main() {
    slint_build::compile("ui/app.slint").expect("interface Slint");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Icône de l'exe
    embed_resource::compile("ondes.rc", embed_resource::NONE).manifest_optional().expect("ressources");
}

fn main() {
    println!("cargo:rerun-if-changed=assets/windows/app.rc");
    println!("cargo:rerun-if-changed=assets/windows/app.ico");

    embed_resource::compile_for(
        "assets/windows/app.rc",
        [env!("CARGO_PKG_NAME")],
        embed_resource::NONE,
    )
    .manifest_required()
    .expect("failed to embed the Windows app icon");
}

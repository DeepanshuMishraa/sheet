fn main() {
    println!("cargo:rerun-if-changed=icons/sheet.rc");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile_for(
            "icons/sheet.rc",
            ["sheet"],
            embed_resource::ParamsIncludeDirs(["icons"]),
        )
        .manifest_required()
        .expect("could not embed Sheet's Windows app icon");
    }
}

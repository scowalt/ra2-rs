fn main() {
    println!("cargo::rerun-if-changed=assets/icons/windows.rc");
    println!("cargo::rerun-if-changed=assets/icons/ra2-rs.ico");
    println!("cargo::rustc-check-cfg=cfg(mobile)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if matches!(os.as_str(), "android" | "ios") {
        println!("cargo::rustc-cfg=mobile");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    embed_resource::compile_for(
        "assets/icons/windows.rc",
        [env!("CARGO_PKG_NAME")],
        embed_resource::ParamsIncludeDirs(["assets/icons"]),
    )
    .manifest_required()
    .expect("failed to embed the Windows application icon");
}

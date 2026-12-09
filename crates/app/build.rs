//! Embeds the application icon in yarumi.exe on Windows (Explorer, taskbar, Start menu).
fn main() {
    let rc = "../../assets/icons/yarumi.rc";
    println!("cargo:rerun-if-changed={rc}");
    println!("cargo:rerun-if-changed=../../assets/icons/yarumi.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile(rc, embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}

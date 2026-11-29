use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=backend-defaults.json");
    let defaults: serde_json::Value =
        serde_json::from_str(include_str!("backend-defaults.json")).expect("后端端口配置无效");
    let port = defaults["port"].as_u64().expect("port 必须是整数");
    let tries = defaults["maxPortTries"]
        .as_u64()
        .expect("maxPortTries 必须是整数");
    let last_port = u16::MAX as u64;
    assert!(
        (1..=last_port).contains(&port) && (1..=last_port - port + 1).contains(&tries),
        "默认回环端口范围无效"
    );
    let generated = PathBuf::from(std::env::var_os("OUT_DIR").expect("缺少 Cargo OUT_DIR"))
        .join("backend_defaults.rs");
    std::fs::write(
        generated,
        format!("pub const BASE_PORT: u16 = {port};\nconst PORT_TRIES: u16 = {tries};\n"),
    )
    .expect("无法生成后端端口常量");

    // tauri-build 默认不对图标文件声明 rerun-if-changed，换 ico 不会重嵌进 exe。
    // 这里显式声明，图标一改就触发构建脚本重跑（Windows exe/安装包/窗口/托盘图标）。
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/32x32.png");
    println!("cargo:rerun-if-changed=icons/64x64.png");
    println!("cargo:rerun-if-changed=icons/128x128.png");
    println!("cargo:rerun-if-changed=icons/128x128@2x.png");
    println!("cargo:rerun-if-changed=icons/icon.png");
    tauri_build::build()
}

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=backend-defaults.json");
    let defaults: serde_json::Value =
        serde_json::from_str(include_str!("backend-defaults.json")).expect("后端默认配置无效");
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
    let mut constants =
        format!("pub const BASE_PORT: u16 = {port};\nconst PORT_TRIES: u16 = {tries};\n");
    for (key, name) in [
        ("ucConnections", "UC_CONNECTIONS"),
        ("httpConnections", "HTTP_CONNECTIONS"),
        ("maxRunning", "MAX_RUNNING"),
    ] {
        let setting = &defaults["download"][key];
        let read = |field: &str| {
            setting[field]
                .as_i64()
                .unwrap_or_else(|| panic!("download.{key}.{field} 必须是整数"))
        };
        let (default, min, max) = (read("default"), read("min"), read("max"));
        assert!(
            (min..=max).contains(&default),
            "download.{key} 默认值必须在范围内"
        );
        constants.push_str(&format!(
            "const {name}_LIMITS: (i64, i64, i64) = ({default}, {min}, {max});\n"
        ));
    }
    std::fs::write(generated, constants).expect("无法生成后端默认常量");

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

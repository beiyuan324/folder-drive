pub mod backend;
mod updater;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use backend::config::{resolve_data_dir, storage_dir_override};
use backend::winutil::{
    force_exit, reveal_in_folder as win_reveal_in_folder, strip_verbatim, terminate_process_tree,
};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, RunEvent, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

const MAIN_LABEL: &str = "main";

#[derive(Clone)]
enum BackendStatus {
    Starting,
    Ready(u16),
    Failed(String),
}

/// 读取当前 Tauri 进程启动的后端端口，避免旧端口文件指向其他进程。
#[tauri::command]
async fn get_server_port(child: tauri::State<'_, BackendChild>) -> Result<u16, String> {
    for _ in 0..400 {
        let status = child.status.lock().unwrap().clone();
        match status {
            BackendStatus::Ready(port) => return Ok(port),
            BackendStatus::Failed(error) => return Err(error),
            BackendStatus::Starting => {}
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err("后端启动超时".into())
}

/// 在资源管理器中显示本地文件/目录：文件用 explorer /select 定位，目录直接打开。
#[tauri::command]
fn reveal_in_folder(path: String) -> Result<(), String> {
    win_reveal_in_folder(&path)
}

/// Tauri 退出时需要清理的 gopeed pid。Rust 后端与 UI 是同一进程。
struct BackendChild {
    gopeed_pid: Arc<Mutex<Option<u32>>>,
    status: Arc<Mutex<BackendStatus>>,
}

fn kill_backend(pid_sink: &Arc<Mutex<Option<u32>>>) {
    if let Some(pid) = *pid_sink.lock().unwrap() {
        terminate_process_tree(pid);
    }
}

fn setup_tray(app: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let show = MenuItem::with_id(app, "show", "显示窗口", true, None::<&str>)?;
    let downloads = MenuItem::with_id(app, "downloads", "下载管理", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &downloads, &quit])?;

    TrayIconBuilder::with_id("main-tray")
        .icon(
            app.default_window_icon()
                .cloned()
                .ok_or("no default icon")?,
        )
        .tooltip("folder-drive 个人文件空间")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main_window(app),
            "downloads" => {
                show_main_window(app);
                if let Some(window) = app.get_webview_window(MAIN_LABEL) {
                    let _ = window.eval("location.hash = '#/downloads'");
                }
            }
            "quit" => {
                if let Some(child) = app.try_state::<BackendChild>() {
                    kill_backend(&child.gopeed_pid);
                }
                force_exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_LABEL) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn start_backend(
    app: &tauri::AppHandle,
    pid_sink: Arc<Mutex<Option<u32>>>,
    status: Arc<Mutex<BackendStatus>>,
) {
    let resource_dir = app.path().resource_dir().ok();
    let gopeed_exe = strip_verbatim(&backend::resolve_gopeed_path(resource_dir.as_deref()));
    let data_dir = resolve_data_dir();
    let storage_dir = storage_dir_override();
    let mut options = backend::StartOptions::new(data_dir, storage_dir, gopeed_exe);
    options.pid_sink = Some(pid_sink);

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match backend::start(options).await {
            Ok(handle) => {
                app.manage(handle.state.clone());
                *status.lock().unwrap() = BackendStatus::Ready(handle.port);
                let message = match handle.wait().await {
                    Ok(()) => "Rust 后端已停止".to_string(),
                    Err(err) => format!("Rust 后端已停止: {err}"),
                };
                eprintln!("[tauri] {message}");
                *status.lock().unwrap() = BackendStatus::Failed(message);
            }
            Err(err) => {
                let message = format!("Rust 后端启动失败: {err}");
                eprintln!("[tauri] {message}");
                *status.lock().unwrap() = BackendStatus::Failed(message);
                if err.kind.as_deref() == Some(backend::DATA_DIRECTORY_IN_USE) {
                    if let Some(window) = app.get_webview_window(MAIN_LABEL) {
                        let _ = window.hide();
                    }
                    let exit_app = app.clone();
                    app.dialog()
                        .message(err.message)
                        .title("folder-drive")
                        .kind(MessageDialogKind::Warning)
                        .show(move |_| exit_app.exit(1));
                }
            }
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::AppUpdater::default())
        .setup(|app| {
            let pid_sink = Arc::new(Mutex::new(None));
            let status = Arc::new(Mutex::new(BackendStatus::Starting));
            app.manage(BackendChild {
                gopeed_pid: pid_sink.clone(),
                status: status.clone(),
            });
            start_backend(app.handle(), pid_sink, status);
            if let Err(err) = setup_tray(app.handle()) {
                eprintln!("[tauri] 托盘创建失败: {err}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_server_port,
            reveal_in_folder,
            updater::check_app_update,
            updater::download_app_update,
            updater::install_app_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| match event {
            // 关闭窗口 → 最小化到托盘（后台运行）；托盘「退出」才真正退出。
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } if label == MAIN_LABEL => {
                api.prevent_close();
                if let Some(window) = app_handle.get_webview_window(MAIN_LABEL) {
                    let _ = window.hide();
                }
            }
            RunEvent::Exit => {
                if let Some(child) = app_handle.try_state::<BackendChild>() {
                    kill_backend(&child.gopeed_pid);
                }
            }
            _ => {}
        });
}

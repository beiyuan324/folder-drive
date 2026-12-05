//! Windows 系统原语唯一收敛模块：
//! 进程终止、强制退出、verbatim 路径清理、重解析点检查、资源管理器定位与回收站删除。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut std::ffi::c_void;
    fn OpenProcess(
        desired_access: u32,
        inherit_handle: i32,
        process_id: u32,
    ) -> *mut std::ffi::c_void;
    fn TerminateProcess(process: *mut std::ffi::c_void, exit_code: u32) -> i32;
    fn CloseHandle(object: *mut std::ffi::c_void) -> i32;
    fn CreateJobObjectW(
        attributes: *const std::ffi::c_void,
        name: *const u16,
    ) -> *mut std::ffi::c_void;
    fn SetInformationJobObject(
        job: *mut std::ffi::c_void,
        class: i32,
        info: *const std::ffi::c_void,
        size: u32,
    ) -> i32;
    fn AssignProcessToJobObject(job: *mut std::ffi::c_void, process: *mut std::ffi::c_void) -> i32;
}

#[cfg(windows)]
const PROCESS_TERMINATE: u32 = 0x0001;

/// CREATE_NO_WINDOW：子进程不闪控制台窗口
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct BasicJobLimits {
    per_process_user_time: i64,
    per_job_user_time: i64,
    flags: u32,
    minimum_working_set: usize,
    maximum_working_set: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct ExtendedJobLimits {
    basic: BasicJobLimits,
    io_counters: [u64; 6],
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}

/// 主进程退出时由 Windows 关闭句柄并终止归属的下载引擎。
#[cfg(windows)]
pub struct ChildJob(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl ChildJob {
    pub fn new() -> std::io::Result<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        let mut limits = ExtendedJobLimits::default();
        limits.basic.flags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        let result = unsafe {
            SetInformationJobObject(
                handle.as_raw_handle(),
                9, // JobObjectExtendedLimitInformation
                (&limits as *const ExtendedJobLimits).cast(),
                std::mem::size_of::<ExtendedJobLimits>() as u32,
            )
        };
        if result == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    pub fn assign(&self, pid: u32) -> std::io::Result<()> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        const PROCESS_SET_QUOTA: u32 = 0x0100;
        let process = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SET_QUOTA, 0, pid) };
        if process.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let process = unsafe { OwnedHandle::from_raw_handle(process) };
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process.as_raw_handle()) } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

/// 直接强杀指定 pid（尽力而为：进程不存在/权限不足时静默失败）
#[cfg(windows)]
pub fn terminate_pid(pid: u32) {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

#[cfg(not(windows))]
pub fn terminate_pid(_pid: u32) {}

/// 强杀指定 pid 及其子进程树（异步 taskkill 兜底，不阻塞托盘退出）。
pub fn terminate_process_tree(pid: u32) {
    terminate_pid(pid);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

/// 强杀当前进程：避免 WebView2/CRT 清理阶段的退出卡顿。
#[cfg(windows)]
pub fn force_exit(code: u32) -> ! {
    unsafe {
        TerminateProcess(GetCurrentProcess(), code);
    }
    std::process::exit(code as i32)
}

#[cfg(not(windows))]
pub fn force_exit(code: u32) -> ! {
    std::process::exit(code as i32)
}

/// 去掉 Windows 资源路径的 `\\?\` 与 `\\?\UNC\` 前缀，保持数据库路径与外部命令兼容。
pub fn strip_verbatim(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(local) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(local);
        }
    }
    path.to_path_buf()
}

/// 检测路径是否为符号链接或 Windows 重解析点。
pub fn is_symlink_or_reparse(metadata: &std::fs::Metadata) -> bool {
    let mut linked = metadata.file_type().is_symlink();
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        linked |= metadata.file_attributes() & 0x400 != 0;
    }
    linked
}

/// 在系统文件管理器中显示本地文件/目录：文件用 `explorer /select,` 定位，目录直接打开。
pub fn reveal_in_folder(path: &str) -> Result<(), String> {
    let win_path = path.replace('/', "\\");
    let p = PathBuf::from(&win_path);
    let mut cmd = Command::new("explorer.exe");
    if p.is_dir() {
        cmd.arg(&win_path);
    } else {
        cmd.arg("/select,").arg(&win_path);
    }
    cmd.spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// 优先移入 Windows 回收站。
pub async fn move_to_recycle_bin(target: &Path) -> std::io::Result<()> {
    let escaped = target
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName Microsoft.VisualBasic; $p = '{}'; if (Test-Path -LiteralPath $p) {{ $item = Get-Item -LiteralPath $p; if ($item.PSIsContainer) {{ [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory($p, 'OnlyErrorDialogs', 'SendToRecycleBin') }} else {{ [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($p, 'OnlyErrorDialogs', 'SendToRecycleBin') }} }}",
        escaped
    );
    let mut command = tokio::process::Command::new("powershell.exe");
    command.args(["-NoProfile", "-STA", "-Command", &script]);
    #[cfg(windows)]
    {
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = tokio::time::timeout(Duration::from_secs(60), command.output())
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "回收站操作超时"))??;
    if output.status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::strip_verbatim;
    use std::path::Path;

    #[test]
    fn strip_verbatim_removes_local_and_unc_prefixes() {
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\C:\Users\demo\file.txt")),
            Path::new(r"C:\Users\demo\file.txt")
        );
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\UNC\server\share\file.txt")),
            Path::new(r"\\server\share\file.txt")
        );
        assert_eq!(
            strip_verbatim(Path::new(r"D:\normal\path")),
            Path::new(r"D:\normal\path")
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn recycle_bin_moves_file_with_apostrophe_in_name() {
        let path = std::env::temp_dir().join(format!(
            "folder-drive-recycle-'{}-{}.txt",
            std::process::id(),
            crate::backend::util::random_u64()
        ));
        std::fs::write(&path, b"recycle-test").unwrap();
        super::move_to_recycle_bin(&path).await.unwrap();
        assert!(!path.exists(), "回收站操作报告成功但文件仍在原位置");
    }
}

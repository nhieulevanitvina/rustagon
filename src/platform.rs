//! Các thao tác phụ thuộc hệ điều hành (chủ yếu Windows).

use anyhow::{Result, bail};
use std::path::Path;
use std::process::Command;

/// Không bật cửa sổ console đen khi chạy tiến trình con (Windows).
pub fn hide_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Mở URL / thư mục / file bằng chương trình mặc định.
pub fn open(target: &str) {
    #[cfg(windows)]
    let r = {
        use std::os::windows::process::CommandExt;
        // raw_arg để tránh cmd.exe hiểu sai dấu & trong URL
        Command::new("cmd")
            .raw_arg(format!("/C start \"\" \"{target}\""))
            .creation_flags(0x0800_0000)
            .spawn()
    };
    #[cfg(not(windows))]
    let r = Command::new("xdg-open").arg(target).spawn();
    if let Err(e) = r {
        crate::error!("Không mở được {target}: {e}");
    }
}

/// Mở terminal với PATH đã có php/composer/node/mysql... (giống nút Terminal của Laragon).
pub fn open_terminal(cwd: &Path, path_prepend: &[std::path::PathBuf]) -> Result<()> {
    let mut paths: Vec<std::path::PathBuf> = path_prepend.to_vec();
    if let Some(old) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&old));
    }
    let new_path = std::env::join_paths(paths)?;
    #[cfg(windows)]
    {
        // Ưu tiên Windows Terminal nếu có
        let cwd_s = cwd.display().to_string();
        let wt = Command::new("wt.exe")
            .args(["-d", cwd_s.as_str(), "cmd.exe", "/K", "title Rustagon Terminal"])
            .env("PATH", &new_path)
            .spawn();
        if wt.is_err() {
            Command::new("cmd.exe")
                .args(["/C", "start", "Rustagon Terminal", "cmd.exe", "/K"])
                .current_dir(cwd)
                .env("PATH", &new_path)
                .spawn()?;
        }
    }
    #[cfg(not(windows))]
    {
        Command::new("x-terminal-emulator").current_dir(cwd).env("PATH", &new_path).spawn()?;
    }
    Ok(())
}

/// Chạy chính `rgn.exe <args>` với quyền Administrator (hiện hộp thoại UAC) và chờ xong.
pub fn run_elevated(exe: &Path, args: &[String]) -> Result<()> {
    #[cfg(windows)]
    {
        let quoted: Vec<String> = args.iter().map(|a| format!("'\"{}\"'", a.replace('\'', "''"))).collect();
        let ps = format!(
            "Start-Process -FilePath '{}' -ArgumentList {} -Verb RunAs -Wait -WindowStyle Hidden",
            exe.display(),
            quoted.join(",")
        );
        let st = hide_window(Command::new("powershell.exe").args(["-NoProfile", "-Command", &ps])).status()?;
        if !st.success() {
            bail!("Thao tác cần quyền Administrator đã bị huỷ");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let st = Command::new("sudo").arg(exe).args(args).status()?;
        if !st.success() {
            bail!("sudo thất bại");
        }
        Ok(())
    }
}

pub fn hosts_file() -> std::path::PathBuf {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        Path::new(&root).join(r"System32\drivers\etc\hosts")
    } else {
        "/etc/hosts".into()
    }
}

/// Thêm thư mục vào PATH của user (vĩnh viễn). PowerShell tự phát WM_SETTINGCHANGE.
pub fn add_to_user_path(dir: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let d = dir.display().to_string().replace('\'', "''");
        let ps = format!(
            "$d='{d}'; $p=[Environment]::GetEnvironmentVariable('Path','User'); if(-not $p){{$p=''}}; \
             if((($p -split ';') | ForEach-Object {{ $_.TrimEnd('\\') }}) -notcontains $d.TrimEnd('\\')) \
             {{ [Environment]::SetEnvironmentVariable('Path', ($p.TrimEnd(';') + ';' + $d).TrimStart(';'), 'User') }}"
        );
        let st = hide_window(Command::new("powershell.exe").args(["-NoProfile", "-Command", &ps])).status()?;
        if !st.success() {
            bail!("Không cập nhật được PATH");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        bail!("Hãy tự thêm {} vào PATH (~/.profile)", dir.display())
    }
}

/// Bật/tắt khởi động cùng Windows.
pub fn set_autostart(enable: bool, exe: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let mut c = Command::new("reg.exe");
        if enable {
            let val = format!("\"{}\" --minimized", exe.display());
            c.args(["add", key, "/v", "Rustagon", "/t", "REG_SZ", "/f", "/d", val.as_str()]);
        } else {
            c.args(["delete", key, "/v", "Rustagon", "/f"]);
        }
        hide_window(&mut c).status()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (enable, exe);
        bail!("Chỉ hỗ trợ trên Windows")
    }
}

pub fn autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        hide_window(Command::new("reg.exe").args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "Rustagon",
        ]))
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Cài Root CA vào kho "Trusted Root" của user hiện tại (Windows hiện hộp thoại xác nhận).
pub fn trust_ca(cert: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let cert_s = cert.display().to_string();
        let st = hide_window(Command::new("certutil.exe").args(["-user", "-addstore", "Root", cert_s.as_str()]))
            .status()?;
        if !st.success() {
            bail!("certutil thất bại (bạn đã bấm No?)");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        bail!("Hãy tự import {} vào trình duyệt/hệ thống", cert.display())
    }
}

/// Kiểm tra port còn trống trên 127.0.0.1
pub fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
        && std::net::TcpListener::bind(("0.0.0.0", port)).is_ok()
}

// ───────────────────────── Job Object (Windows) ─────────────────────────
// Mỗi dịch vụ chạy trong 1 Job Object: dừng dịch vụ = kill cả cây tiến trình
// (nginx/apache có worker con). KILL_ON_JOB_CLOSE ⇒ Rustagon thoát/crash thì
// không để lại tiến trình mồ côi chiếm port.

#[cfg(windows)]
pub struct Job(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
unsafe impl Send for Job {}

#[cfg(windows)]
impl Job {
    pub fn new() -> Result<Self> {
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                bail!("CreateJobObjectW thất bại");
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            Ok(Job(h))
        }
    }

    pub fn assign(&self, child: &std::process::Child) {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(self.0, child.as_raw_handle() as _);
        }
    }

    pub fn kill(&self) {
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0, 1);
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

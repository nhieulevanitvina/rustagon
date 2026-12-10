//! OS-specific helpers (mostly Windows).

use anyhow::{Result, bail};
use std::path::Path;
use std::process::Command;

/// Do not pop up a console window for child processes (Windows).
pub fn hide_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Open a URL / folder / file with the default program.
pub fn open(target: &str) {
    #[cfg(windows)]
    let r = {
        use std::os::windows::process::CommandExt;
        // raw_arg so cmd.exe does not misinterpret & in URLs
        Command::new("cmd")
            .raw_arg(format!("/C start \"\" \"{target}\""))
            .creation_flags(0x0800_0000)
            .spawn()
    };
    #[cfg(not(windows))]
    let r = Command::new("xdg-open").arg(target).spawn();
    if let Err(e) = r {
        crate::error!("Cannot open {target}: {e}");
    }
}

/// Open a terminal whose PATH has php/composer/node/mysql... (like Laragon's Terminal button).
pub fn open_terminal(cwd: &Path, path_prepend: &[std::path::PathBuf], env: &[(String, String)]) -> Result<()> {
    let mut paths: Vec<std::path::PathBuf> = path_prepend.to_vec();
    if let Some(old) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&old));
    }
    let new_path = std::env::join_paths(paths)?;
    #[cfg(windows)]
    {
        // Prefer Windows Terminal when available
        let cwd_s = cwd.display().to_string();
        let wt = Command::new("wt.exe")
            .args(["-d", cwd_s.as_str(), "cmd.exe", "/K", "title Rustagon Terminal"])
            .envs(env.iter().map(|(k, v)| (k, v)))
            .env("PATH", &new_path)
            .spawn();
        if wt.is_err() {
            Command::new("cmd.exe")
                .args(["/C", "start", "Rustagon Terminal", "cmd.exe", "/K"])
                .current_dir(cwd)
                .envs(env.iter().map(|(k, v)| (k, v)))
                .env("PATH", &new_path)
                .spawn()?;
        }
    }
    #[cfg(not(windows))]
    {
        Command::new("x-terminal-emulator")
            .current_dir(cwd)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .env("PATH", &new_path)
            .spawn()?;
    }
    Ok(())
}

/// Run `rgn.exe <args>` as Administrator (UAC prompt) and wait for it.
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
            bail!("The Administrator (UAC) request was cancelled");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let st = Command::new("sudo").arg(exe).args(args).status()?;
        if !st.success() {
            bail!("sudo failed");
        }
        Ok(())
    }
}

/// One-time: give the current Windows user Modify rights on the hosts file, so Rustagon can
/// update its block without a UAC prompt every time. Asks for UAC once.
pub fn grant_hosts_write() -> Result<()> {
    let hosts = hosts_file();
    if std::fs::OpenOptions::new().append(true).open(&hosts).is_ok() {
        return Ok(()); // already writable
    }
    #[cfg(windows)]
    {
        // whoami /user /fo csv /nh -> "laptop\\develop","S-1-5-21-..."
        let out = hide_window(Command::new("whoami").args(["/user", "/fo", "csv", "/nh"])).output()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let sid = text
            .split(',')
            .map(|s| s.trim().trim_matches('"'))
            .find(|s| s.starts_with("S-1-"))
            .ok_or_else(|| anyhow::anyhow!("could not read the current user's SID"))?
            .to_string();
        let icacls = Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join(r"System32\icacls.exe");
        run_elevated(&icacls, &[hosts.display().to_string(), "/grant".into(), format!("*{sid}:(M)")])?;
    }
    #[cfg(not(windows))]
    {
        bail!("only needed on Windows");
    }
    #[allow(unreachable_code)]
    if std::fs::OpenOptions::new().append(true).open(&hosts).is_err() {
        bail!("the hosts file is still read-only for this user");
    }
    Ok(())
}

pub fn hosts_file() -> std::path::PathBuf {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        Path::new(&root).join(r"System32\drivers\etc\hosts")
    } else {
        "/etc/hosts".into()
    }
}

/// Permanently add a folder to the user PATH. PowerShell broadcasts WM_SETTINGCHANGE.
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
            bail!("Could not update PATH");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        bail!("Please add {} to your PATH (~/.profile)", dir.display())
    }
}

/// Enable/disable starting with Windows.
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
        bail!("Only supported on Windows")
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

/// Install the Root CA into the current user's "Trusted Root" store (Windows asks to confirm).
pub fn trust_ca(cert: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let cert_s = cert.display().to_string();
        let st = hide_window(Command::new("certutil.exe").args(["-user", "-addstore", "Root", cert_s.as_str()]))
            .status()?;
        if !st.success() {
            bail!("certutil failed (did you click No?)");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        bail!("Please import {} into your browser/system manually", cert.display())
    }
}

/// Check whether a port is free
/// Check that nothing listens on a port. Only touches 127.0.0.1 (binding 0.0.0.0 would make
/// Windows Firewall pop up a dialog for rustagon.exe).
pub fn port_free(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(150)).is_ok() {
        return false; // something answers
    }
    std::net::TcpListener::bind(addr).is_ok()
}

// ------------------------- Job Object (Windows) -------------------------
// Each service runs in its own Job Object: stopping a service kills the whole
// process tree (nginx/apache spawn workers). KILL_ON_JOB_CLOSE => if Rustagon
// exits or crashes, no orphan process keeps a port busy.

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
                bail!("CreateJobObjectW failed");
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

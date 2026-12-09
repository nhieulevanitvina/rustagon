//! Service process supervisor: start, graceful stop, auto-restart on crash.

use anyhow::{Result, bail};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ServiceSpec {
    /// Process id: "web", "php-cgi-0", "mysql", ...
    pub id: String,
    /// GUI group: "web", "mariadb", "mysql", "postgres", "redis", "mailpit", "apps", "procs"
    pub group: String,
    pub exe: PathBuf,
    pub args: Vec<String>,
    /// Windows only: command line passed verbatim (cmd.exe /C needs this; Rust's
    /// argument quoting would turn inner quotes into \" which cmd.exe does not understand)
    pub raw_args: Option<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub port: Option<u16>,
    /// Restart automatically when the process exits (php-cgi)
    pub restart: bool,
    /// Graceful stop command (e.g. mysqladmin shutdown, pg_ctl stop, nginx -s quit)
    pub stop_cmd: Option<(PathBuf, Vec<String>)>,
    /// Started by a launcher that returns once the server runs in the background
    /// (PostgreSQL's `pg_ctl start -w`): `exe args` is run to completion, the server is
    /// considered running while `port` accepts connections, `stop_cmd` stops it.
    pub external: bool,
}

struct Running {
    spec: ServiceSpec,
    /// None for `external` services
    child: Option<Child>,
    #[cfg(windows)]
    job: Option<crate::platform::Job>,
    started: Instant,
    restarts: u32,
}

#[derive(Clone, Default)]
pub struct Supervisor {
    inner: Arc<Mutex<BTreeMap<String, Running>>>,
    logs_dir: Arc<Mutex<Option<PathBuf>>>,
    /// group -> why it stopped unexpectedly (shown on the Dashboard until the next start)
    crashed: Arc<Mutex<BTreeMap<String, String>>>,
}

impl Supervisor {
    pub fn new(logs_dir: PathBuf) -> Self {
        let s = Self::default();
        *s.logs_dir.lock().unwrap() = Some(logs_dir);
        s
    }

    fn launch(&self, spec: &ServiceSpec) -> Result<Running> {
        if !spec.exe.is_file() {
            bail!("Not found: {}", spec.exe.display());
        }
        let log_path = self
            .logs_dir
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("{}.log", spec.id));
        let out = std::fs::OpenOptions::new().create(true).append(true).open(&log_path)?;
        let err = out.try_clone()?;
        let mut cmd = Command::new(&spec.exe);
        cmd.args(&spec.args).stdin(Stdio::null()).stdout(out).stderr(err);
        #[cfg(windows)]
        if let Some(raw) = &spec.raw_args {
            use std::os::windows::process::CommandExt;
            cmd.raw_arg(raw);
        }
        if let Some(c) = &spec.cwd {
            cmd.current_dir(c);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        crate::platform::hide_window(&mut cmd);
        #[cfg(unix)]
        {
            // own process group, so stopping kills children too (e.g. the binary built by `go run`)
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let child = cmd.spawn().map_err(|e| anyhow::anyhow!("Cannot start {}: {e}", spec.exe.display()))?;
        #[cfg(windows)]
        let job = {
            let j = crate::platform::Job::new()?;
            j.assign(&child);
            Some(j)
        };
        Ok(Running {
            spec: spec.clone(),
            child: Some(child),
            #[cfg(windows)]
            job,
            started: Instant::now(),
            restarts: 0,
        })
    }

    pub fn start(&self, spec: ServiceSpec) -> Result<()> {
        if self.is_running(&spec.id) {
            return Ok(());
        }
        if let Some(p) = spec.port {
            if !crate::platform::port_free(p) {
                bail!(
                    "Port {p} is already in use by another program (Laragon/XAMPP/IIS/Skype?). Close it or change the port in Settings."
                );
            }
        }
        let r = if spec.external { self.launch_external(&spec)? } else { self.launch(&spec)? };
        self.crashed.lock().unwrap().remove(&spec.group);
        crate::info!("started {}{}", spec.id, r.child.as_ref().map(|c| format!(" (pid {})", c.id())).unwrap_or_default());
        self.inner.lock().unwrap().insert(spec.id.clone(), r);
        Ok(())
    }

    /// Run the launcher of an external service (`pg_ctl start -w`) and wait for it - and only
    /// for it. Its output goes to logs/<id>-ctl.log, NOT to pipes: on Windows the server it
    /// starts inherits the launcher's handles and keeps them open forever, so waiting for the
    /// pipes to close (Command::output) would hang. Hard limit of 90 s on top.
    fn launch_external(&self, spec: &ServiceSpec) -> Result<Running> {
        let log_path = self
            .logs_dir
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("{}-ctl.log", spec.id));
        let out = std::fs::File::create(&log_path)?;
        let err = out.try_clone()?;
        let mut cmd = Command::new(&spec.exe);
        cmd.args(&spec.args).stdin(Stdio::null()).stdout(out).stderr(err);
        if let Some(c) = &spec.cwd {
            cmd.current_dir(c);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        crate::platform::hide_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| anyhow::anyhow!("Cannot start {}: {e}", spec.exe.display()))?;
        let t = Instant::now();
        let status = loop {
            if let Some(st) = child.try_wait()? {
                break st;
            }
            if t.elapsed() > Duration::from_secs(90) {
                let _ = child.kill();
                bail!("{} did not finish starting within 90 s - see {}", spec.id, log_path.display());
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        if !status.success() {
            let text = std::fs::read_to_string(&log_path).unwrap_or_default();
            bail!("{} failed to start:\n{}", spec.id, text.trim());
        }
        Ok(Running {
            spec: spec.clone(),
            child: None,
            #[cfg(windows)]
            job: None,
            started: Instant::now(),
            restarts: 0,
        })
    }

    fn alive(r: &mut Running) -> bool {
        match r.child.as_mut() {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => r.spec.port.map(|p| !crate::platform::port_free(p)).unwrap_or(false),
        }
    }

    pub fn is_running(&self, id: &str) -> bool {
        let mut m = self.inner.lock().unwrap();
        match m.get_mut(id) {
            Some(r) => Self::alive(r),
            None => false,
        }
    }

    pub fn group_running(&self, group: &str) -> bool {
        let ids: Vec<String> = self
            .inner
            .lock()
            .unwrap()
            .values()
            .filter(|r| r.spec.group == group)
            .map(|r| r.spec.id.clone())
            .collect();
        ids.iter().any(|id| self.is_running(id))
    }

    pub fn stop(&self, id: &str) {
        let r = self.inner.lock().unwrap().remove(id);
        let Some(mut r) = r else { return };
        if let Some((exe, args)) = &r.spec.stop_cmd {
            let mut c = Command::new(exe);
            // never let a stop command hold our stdout/stderr (same pipe issue as above)
            c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            crate::platform::hide_window(&mut c);
            let _ = c.status();
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(15) {
                if !Self::alive(&mut r) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        #[cfg(windows)]
        if let Some(j) = &r.job {
            j.kill();
        }
        if let Some(child) = r.child.as_mut() {
            #[cfg(unix)]
            {
                let _ = Command::new("kill").args(["-KILL", "--", &format!("-{}", child.id())]).status();
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        crate::info!("stopped {id}");
    }

    pub fn stop_group(&self, group: &str) {
        let ids: Vec<String> = self
            .inner
            .lock()
            .unwrap()
            .values()
            .filter(|r| r.spec.group == group)
            .map(|r| r.spec.id.clone())
            .collect();
        // Stop the web server before php-cgi
        for id in ids.iter().filter(|i| !i.starts_with("php-cgi")) {
            self.stop(id);
        }
        for id in ids.iter().filter(|i| i.starts_with("php-cgi")) {
            self.stop(id);
        }
    }

    pub fn stop_all(&self) {
        let groups: Vec<String> = self.inner.lock().unwrap().values().map(|r| r.spec.group.clone()).collect();
        for g in groups {
            self.stop_group(&g);
        }
    }

    /// Call periodically (~1s): restart exited `restart=true` processes and
    /// report unexpected exits of the others.
    pub fn tick(&self) {
        let mut m = self.inner.lock().unwrap();
        let mut dead = vec![];
        for (id, r) in m.iter_mut() {
            if let Some(c) = r.child.as_mut() {
                if let Ok(Some(status)) = c.try_wait() {
                    dead.push((id.clone(), status.code()));
                }
            } else if r.started.elapsed() > Duration::from_secs(5) && !Self::alive(r) {
                // external: judged by its port, after giving it time to come up
                dead.push((id.clone(), None));
            }
        }
        for (id, code) in dead {
            let r = m.remove(&id).unwrap();
            if r.spec.restart && r.restarts < 1000 {
                // php-cgi exiting after N requests is normal -> restart right away
                match self.launch(&r.spec) {
                    Ok(mut nr) => {
                        nr.restarts = r.restarts + 1;
                        m.insert(id, nr);
                    }
                    Err(e) => crate::error!("Could not restart {id}: {e}"),
                }
            } else {
                let lived = r.started.elapsed().as_secs();
                let msg = format!("{id} stopped (exit {:?}) after {lived}s - see logs/{id}.log", code);
                crate::error!("{msg}");
                let tail = self.log_tail(&id, 6);
                self.crashed.lock().unwrap().insert(r.spec.group.clone(), format!("{msg}\n{tail}"));
            }
        }
    }

    /// Last lines of logs/<id>.log
    pub fn log_tail(&self, id: &str, lines: usize) -> String {
        let Some(dir) = self.logs_dir.lock().unwrap().clone() else { return String::new() };
        let text = std::fs::read_to_string(dir.join(format!("{id}.log"))).unwrap_or_default();
        let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        all[all.len().saturating_sub(lines)..].join("\n")
    }

    /// Whether this supervisor started (and still tracks) a process of the group.
    pub fn knows(&self, group: &str) -> bool {
        self.inner.lock().unwrap().values().any(|r| r.spec.group == group)
    }

    pub fn crash_of(&self, group: &str) -> Option<String> {
        self.crashed.lock().unwrap().get(group).cloned()
    }

    pub fn clear_crash(&self, group: &str) {
        self.crashed.lock().unwrap().remove(group);
    }

    /// Ids of a group's processes that are not running any more.
    pub fn dead_in_group(&self, group: &str) -> Vec<String> {
        let ids: Vec<String> = self
            .inner
            .lock()
            .unwrap()
            .values()
            .filter(|r| r.spec.group == group && !r.spec.restart)
            .map(|r| r.spec.id.clone())
            .collect();
        ids.into_iter().filter(|id| !self.is_running(id)).collect()
    }

    pub fn running_ids(&self) -> Vec<String> {
        self.inner.lock().unwrap().keys().cloned().collect()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A launcher that leaves a background child holding stdout (what pg_ctl does on
    /// Windows) must not block the start.
    #[test]
    fn external_launcher_with_lingering_child_returns() {
        let dir = std::env::temp_dir().join(format!("rgn-sup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sup = Supervisor::new(dir.clone());
        let spec = ServiceSpec {
            id: "fake".into(),
            group: "fake".into(),
            exe: "/bin/sh".into(),
            args: vec!["-c".into(), "sleep 20 & echo server started".into()],
            raw_args: None,
            cwd: None,
            env: vec![],
            port: None,
            restart: false,
            stop_cmd: None,
            external: true,
        };
        let t = Instant::now();
        sup.start(spec).unwrap();
        assert!(t.elapsed() < Duration::from_secs(5), "start blocked on the child's pipes");
        assert!(std::fs::read_to_string(dir.join("fake-ctl.log")).unwrap().contains("server started"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

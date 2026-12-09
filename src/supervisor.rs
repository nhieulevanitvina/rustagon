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
    /// GUI group: "web", "database", "postgres", "redis", "mailpit"
    pub group: String,
    pub exe: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub port: Option<u16>,
    /// Restart automatically when the process exits (php-cgi)
    pub restart: bool,
    /// Graceful stop command (e.g. mysqladmin shutdown, pg_ctl stop, nginx -s quit)
    pub stop_cmd: Option<(PathBuf, Vec<String>)>,
}

struct Running {
    spec: ServiceSpec,
    child: Child,
    #[cfg(windows)]
    job: crate::platform::Job,
    started: Instant,
    restarts: u32,
}

#[derive(Clone, Default)]
pub struct Supervisor {
    inner: Arc<Mutex<BTreeMap<String, Running>>>,
    logs_dir: Arc<Mutex<Option<PathBuf>>>,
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
            j
        };
        Ok(Running {
            spec: spec.clone(),
            child,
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
        let r = self.launch(&spec)?;
        crate::info!("started {} (pid {})", spec.id, r.child.id());
        self.inner.lock().unwrap().insert(spec.id.clone(), r);
        Ok(())
    }

    pub fn is_running(&self, id: &str) -> bool {
        let mut m = self.inner.lock().unwrap();
        match m.get_mut(id) {
            Some(r) => matches!(r.child.try_wait(), Ok(None)),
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
            c.args(args);
            crate::platform::hide_window(&mut c);
            let _ = c.status();
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(15) {
                if !matches!(r.child.try_wait(), Ok(None)) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        #[cfg(windows)]
        r.job.kill();
        #[cfg(unix)]
        {
            let _ = Command::new("kill").args(["-KILL", "--", &format!("-{}", r.child.id())]).status();
        }
        let _ = r.child.kill();
        let _ = r.child.wait();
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
            if let Ok(Some(status)) = r.child.try_wait() {
                dead.push((id.clone(), status.code()));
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
                crate::error!(
                    "{id} stopped (exit {:?}) after {lived}s - see logs/{id}.log",
                    code
                );
            }
        }
    }

    pub fn running_ids(&self) -> Vec<String> {
        self.inner.lock().unwrap().keys().cloned().collect()
    }
}

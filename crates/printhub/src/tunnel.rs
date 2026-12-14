//! Reaching the model server: directly, or through an SSH port forward over a server that can
//! reach it. The forward is the system `ssh`, with PrintHub's own key and known_hosts under
//! `DATA_DIR/ssh`, so nothing depends on the (read-only) home directory.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use thiserror::Error;
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    sync::Mutex,
};

use crate::integrations::Settings;

/// How long ssh gets to log in and open the forward.
const READY_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Error)]
pub enum TunnelError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("ssh failed: {0}")]
    Ssh(String),
    #[error("ssh did not open the forward within {0:?}")]
    Timeout(Duration),
}

/// One key per installation; serialised so two first uses do not both generate one.
static KEYGEN: Mutex<()> = Mutex::const_new(());

pub fn ssh_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("ssh")
}

fn key_path(dir: &Path) -> PathBuf {
    dir.join("id_ed25519")
}

fn known_hosts(dir: &Path) -> PathBuf {
    dir.join("known_hosts")
}

/// The public key Server A must accept, generating the pair on first use.
pub async fn public_key(dir: &Path) -> Result<String, TunnelError> {
    let _one = KEYGEN.lock().await;
    let key = key_path(dir);
    if !key.exists() {
        tokio::fs::create_dir_all(dir).await?;
        let out = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "printhub", "-f"])
            .arg(&key)
            .output()
            .await?;
        if !out.status.success() {
            return Err(TunnelError::Ssh(
                String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            ));
        }
    }
    let public = tokio::fs::read_to_string(key.with_extension("pub")).await?;
    Ok(public.trim().to_owned())
}

/// The fingerprints of the host keys trusted so far, one line each; empty before the first
/// connection.
pub async fn host_fingerprints(dir: &Path) -> String {
    let file = known_hosts(dir);
    if !file.exists() {
        return String::new();
    }
    match Command::new("ssh-keygen")
        .arg("-l")
        .arg("-f")
        .arg(&file)
        .output()
        .await
    {
        Ok(out) => String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        Err(err) => err.to_string(),
    }
}

/// Trust whatever key the server presents next, after it was reinstalled.
pub async fn forget_hosts(dir: &Path) -> std::io::Result<()> {
    match tokio::fs::remove_file(known_hosts(dir)).await {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// An open way to the model; the forward closes when this is dropped.
pub struct Tunnel {
    pub base_url: String,
    _ssh: Option<Child>,
}

/// A host as it goes into a URL or `host:port`, with an IPv6 address in brackets.
pub fn url_host(host: &str) -> String {
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    }
}

// shortcut: one ssh process per check, about a second of login each time; keep a persistent
// tunnel if checks ever run more often than every few seconds.
pub async fn open(dir: &Path, s: &Settings) -> Result<Tunnel, TunnelError> {
    let target = format!("{}:{}", url_host(&s.model_host), s.model_port);
    if s.ssh_host.is_empty() {
        return Ok(Tunnel {
            base_url: format!("http://{target}"),
            _ssh: None,
        });
    }
    public_key(dir).await?;
    // Freed again before ssh binds it; another process taking it meanwhile only fails this check.
    let port = TcpListener::bind("127.0.0.1:0").await?.local_addr()?.port();
    let mut ssh = Command::new("ssh")
        .args(["-N", "-F", "/dev/null", "-i"])
        .arg(key_path(dir))
        .args([
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=accept-new",
            "-o",
        ])
        .arg(format!("UserKnownHostsFile={}", known_hosts(dir).display()))
        .args([
            "-o",
            "ExitOnForwardFailure=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-p",
            &s.ssh_port.to_string(),
            "-L",
            &format!("127.0.0.1:{port}:{target}"),
            "--",
            &format!("{}@{}", s.ssh_user, s.ssh_host),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let started = Instant::now();
    loop {
        if let Some(status) = ssh.try_wait()? {
            let mut stderr = String::new();
            if let Some(mut pipe) = ssh.stderr.take() {
                pipe.read_to_string(&mut stderr).await?;
            }
            let last = stderr.lines().last().unwrap_or_default().trim();
            return Err(TunnelError::Ssh(if last.is_empty() {
                status.to_string()
            } else {
                last.to_owned()
            }));
        }
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return Ok(Tunnel {
                base_url: format!("http://127.0.0.1:{port}"),
                _ssh: Some(ssh),
            });
        }
        if started.elapsed() > READY_TIMEOUT {
            return Err(TunnelError::Timeout(READY_TIMEOUT));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

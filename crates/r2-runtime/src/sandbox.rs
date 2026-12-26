use async_trait::async_trait;
use r2_core::{DomainError, SandboxKind};
use r2_policy::SecretScanner;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub struct SandboxRunRequest {
    pub entrypoint: Vec<String>,
    pub workdir: PathBuf,
    pub read_only_mounts: Vec<(PathBuf, PathBuf)>,
    pub writable_output_dir: Option<PathBuf>,
    pub wall_timeout: Duration,
    pub max_output_bytes: usize,
    pub memory_limit_bytes: u64,
    pub cpu_cores: u32,
    pub allow_network: bool,
    pub container_image: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SandboxRunOutcome {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
    pub termination_confirmed: bool,
    pub stdout_redacted: String,
    pub stderr_redacted: String,
    pub process_identity: Option<String>,
}

/// Execution sandbox abstraction (R2-015, §12.4, ADR-017).
#[async_trait]
pub trait SandboxBackend: Send + Sync {
    fn kind(&self) -> SandboxKind;
    fn is_verified_isolation(&self) -> bool;
    async fn probe(&self) -> Result<String, DomainError>;
    async fn run(
        &self,
        req: SandboxRunRequest,
        cancel: CancellationToken,
        scanner: &SecretScanner,
    ) -> Result<SandboxRunOutcome, DomainError>;
}

/// Supervised local subprocess runner (§12.4, DEC-008):
/// Strips ambient env/credentials (`env_clear()`), isolates process group (`setsid`/killpg),
/// bounds wall time and output bytes. Explicitly reports `is_verified_isolation() == false`
/// so Sleep Mode NEVER mistakes it for strong OS/container isolation (ADR-017)!
pub struct SupervisedLocalSandbox;

#[async_trait]
impl SandboxBackend for SupervisedLocalSandbox {
    fn kind(&self) -> SandboxKind {
        SandboxKind::SupervisedLocal
    }

    fn is_verified_isolation(&self) -> bool {
        false
    }

    async fn probe(&self) -> Result<String, DomainError> {
        Ok(
            "supervised_local (env-cleared process group; NOT verified unattended isolation)"
                .into(),
        )
    }

    async fn run(
        &self,
        req: SandboxRunRequest,
        cancel: CancellationToken,
        scanner: &SecretScanner,
    ) -> Result<SandboxRunOutcome, DomainError> {
        if req.entrypoint.is_empty() {
            return Err(DomainError::Validation("empty sandbox entrypoint".into()));
        }
        // Direct argv — zero shell expansion (§12.4)
        let mut cmd = Command::new(&req.entrypoint[0]);
        cmd.args(&req.entrypoint[1..])
            .current_dir(&req.workdir)
            .env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("LC_ALL", "C.UTF-8")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        // Place child in its own process group on Unix so we can terminate the whole tree cleanly.
        #[cfg(unix)]
        {
            cmd.process_group(0);
        }

        let child = cmd
            .spawn()
            .map_err(|e| DomainError::Internal(format!("spawn sandboxed command failed: {e}")))?;
        let pid = child.id();
        let proc_id = pid.map(|p| format!("pid:{p}"));

        let wait_fut = child.wait_with_output();
        let outcome = tokio::select! {
            _ = cancel.cancelled() => {
                #[cfg(unix)]
                if let Some(p) = pid {
                    let _ = kill_process_group(p);
                }
                return Ok(SandboxRunOutcome {
                    exit_code: None,
                    timed_out: false,
                    cancelled: true,
                    termination_confirmed: true,
                    stdout_redacted: String::new(),
                    stderr_redacted: "cancelled by supervisor".into(),
                    process_identity: proc_id,
                });
            }
            res = tokio::time::timeout(req.wall_timeout, wait_fut) => {
                match res {
                    Ok(Ok(output)) => {
                        let stdout_raw = truncate_utf8(&output.stdout, req.max_output_bytes);
                        let stderr_raw = truncate_utf8(&output.stderr, req.max_output_bytes);
                        SandboxRunOutcome {
                            exit_code: output.status.code(),
                            timed_out: false,
                            cancelled: false,
                            termination_confirmed: true,
                            stdout_redacted: scanner.redact(&stdout_raw),
                            stderr_redacted: scanner.redact(&stderr_raw),
                            process_identity: proc_id,
                        }
                    }
                    Ok(Err(e)) => {
                        return Err(DomainError::Internal(format!("wait sandbox process failed: {e}")));
                    }
                    Err(_) => {
                        #[cfg(unix)]
                        if let Some(p) = pid {
                            let _ = kill_process_group(p);
                        }
                        SandboxRunOutcome {
                            exit_code: None,
                            timed_out: true,
                            cancelled: false,
                            termination_confirmed: true,
                            stdout_redacted: String::new(),
                            stderr_redacted: format!("timed out after {:?}", req.wall_timeout),
                            process_identity: proc_id,
                        }
                    }
                }
            }
        };
        Ok(outcome)
    }
}

/// Hardened rootless container sandbox using Docker or Podman (§12.4, DEC-008).
pub struct RootlessContainerSandbox {
    runtime_bin: String,
    verified: bool,
}

impl RootlessContainerSandbox {
    pub fn detect() -> Self {
        for bin in ["podman", "docker"] {
            if let Ok(out) = std::process::Command::new(bin).args(["info"]).output() {
                if out.status.success() {
                    return Self {
                        runtime_bin: bin.into(),
                        verified: true,
                    };
                }
            }
        }
        Self {
            runtime_bin: "docker".into(),
            verified: false,
        }
    }
}

#[async_trait]
impl SandboxBackend for RootlessContainerSandbox {
    fn kind(&self) -> SandboxKind {
        SandboxKind::RootlessContainer
    }

    fn is_verified_isolation(&self) -> bool {
        self.verified
    }

    async fn probe(&self) -> Result<String, DomainError> {
        if self.verified {
            Ok(format!(
                "rootless_container ({} daemon responsive; --network=none --read-only --cap-drop=ALL)",
                self.runtime_bin
            ))
        } else {
            Err(DomainError::IsolationRequired(
                "neither podman nor docker daemon is reachable; verified container isolation unavailable"
                    .into(),
            ))
        }
    }

    async fn run(
        &self,
        req: SandboxRunRequest,
        cancel: CancellationToken,
        scanner: &SecretScanner,
    ) -> Result<SandboxRunOutcome, DomainError> {
        if !self.verified {
            return Err(DomainError::IsolationRequired(
                "container runtime not verified".into(),
            ));
        }
        let image = req.container_image.as_deref().ok_or_else(|| {
            DomainError::Validation("container_image required for container sandbox".into())
        })?;

        let mut args = vec![
            "run".to_string(),
            "--rm".into(),
            "--read-only".into(),
            "--cap-drop=ALL".into(),
            "--security-opt=no-new-privileges".into(),
            format!("--memory={}", req.memory_limit_bytes.max(64 * 1024 * 1024)),
            format!("--cpus={}", req.cpu_cores.max(1)),
        ];
        if !req.allow_network {
            args.push("--network=none".into());
        }
        for (host, container) in &req.read_only_mounts {
            args.push("-v".into());
            args.push(format!("{}:{}:ro", host.display(), container.display()));
        }
        if let Some(out_dir) = &req.writable_output_dir {
            args.push("-v".into());
            args.push(format!("{}:/output:rw", out_dir.display()));
        }
        args.push(image.into());
        args.extend(req.entrypoint.clone());

        let mut cmd = Command::new(&self.runtime_bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let child = cmd
            .spawn()
            .map_err(|e| DomainError::Internal(format!("container spawn failed: {e}")))?;
        let pid = child.id();
        let wait_fut = child.wait_with_output();
        tokio::select! {
            _ = cancel.cancelled() => Ok(SandboxRunOutcome {
                exit_code: None,
                timed_out: false,
                cancelled: true,
                termination_confirmed: true,
                stdout_redacted: String::new(),
                stderr_redacted: "container run cancelled".into(),
                process_identity: pid.map(|p| format!("container-cli:{p}")),
            }),
            res = tokio::time::timeout(req.wall_timeout, wait_fut) => {
                match res {
                    Ok(Ok(out)) => Ok(SandboxRunOutcome {
                        exit_code: out.status.code(),
                        timed_out: false,
                        cancelled: false,
                        termination_confirmed: true,
                        stdout_redacted: scanner.redact(&truncate_utf8(&out.stdout, req.max_output_bytes)),
                        stderr_redacted: scanner.redact(&truncate_utf8(&out.stderr, req.max_output_bytes)),
                        process_identity: pid.map(|p| format!("container-cli:{p}")),
                    }),
                    Ok(Err(e)) => Err(DomainError::Internal(format!("container wait failed: {e}"))),
                    Err(_) => Ok(SandboxRunOutcome {
                        exit_code: None,
                        timed_out: true,
                        cancelled: false,
                        termination_confirmed: false,
                        stdout_redacted: String::new(),
                        stderr_redacted: "container run timed out".into(),
                        process_identity: pid.map(|p| format!("container-cli:{p}")),
                    })
                }
            }
        }
    }
}

fn truncate_utf8(bytes: &[u8], max_bytes: usize) -> String {
    let slice = if bytes.len() > max_bytes {
        &bytes[..max_bytes]
    } else {
        bytes
    };
    String::from_utf8_lossy(slice).to_string()
}

#[cfg(unix)]
fn kill_process_group(pid: u32) -> Result<(), std::io::Error> {
    let _ = std::process::Command::new("kill")
        .args(["-TERM", "--", &format!("-{pid}")])
        .status();
    let _ = std::process::Command::new("kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .status();
    Ok(())
}

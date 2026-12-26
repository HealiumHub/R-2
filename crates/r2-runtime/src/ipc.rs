use crate::coordinator::Coordinator;
use r2_core::{DomainError, ErrorCode};
use r2_protocol::*;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio_util::sync::CancellationToken;

/// Local R-2 Daemon Unix-domain socket server (`0600` owner-only permissions, DEC-005, §3.5).
pub struct LocalIpcServer {
    socket_path: PathBuf,
    coordinator: Coordinator,
}

impl LocalIpcServer {
    pub fn new(socket_path: impl AsRef<Path>, coordinator: Coordinator) -> Self {
        Self {
            socket_path: socket_path.as_ref().to_path_buf(),
            coordinator,
        }
    }

    pub async fn serve(self, shutdown: CancellationToken) -> Result<(), DomainError> {
        if let Some(parent) = self.socket_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| DomainError::Internal(format!("create socket dir failed: {e}")))?;
        }
        if self.socket_path.exists() {
            let _ = std::fs::remove_file(&self.socket_path);
        }

        let listener = UnixListener::bind(&self.socket_path)
            .map_err(|e| DomainError::Internal(format!("bind unix socket failed: {e}")))?;

        // Restrict socket to owner read/write only (`0600`, §3.5)
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(&self.socket_path, perms)
                .map_err(|e| DomainError::Internal(format!("chmod 0600 socket failed: {e}")))?;
        }

        loop {
            tokio::select! {
                _ = shutdown.cancelled() => {
                    let _ = std::fs::remove_file(&self.socket_path);
                    break;
                }
                accept_res = listener.accept() => {
                    let (stream, _) = match accept_res {
                        Ok(s) => s,
                        Err(_) => continue,
                    };
                    let coord = self.coordinator.clone();
                    let stop = shutdown.clone();
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, coord, stop).await;
                    });
                }
            }
        }
        Ok(())
    }
}

async fn handle_connection(
    stream: UnixStream,
    coord: Coordinator,
    shutdown: CancellationToken,
) -> Result<(), DomainError> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
        if n == 0 {
            break;
        }
        if buf.len() > MAX_FRAME_BYTES {
            let err_resp = IpcResponse::Error {
                code: ErrorCode::ValidationFailed,
                message: "IPC frame exceeded max size".into(),
            };
            let frame = encode_ndjson_frame(&err_resp)?;
            let _ = write_half.write_all(&frame).await;
            break;
        }
        let req: IpcRequest = match decode_ndjson_frame(&buf) {
            Ok(r) => r,
            Err(e) => {
                let err_resp = IpcResponse::Error {
                    code: e.code(),
                    message: e.to_string(),
                };
                let frame = encode_ndjson_frame(&err_resp)?;
                let _ = write_half.write_all(&frame).await;
                continue;
            }
        };

        let resp = match req {
            IpcRequest::Ping => IpcResponse::Pong {
                protocol_version: PROTOCOL_VERSION,
            },
            IpcRequest::ListProjects => match coord.store.list_projects() {
                Ok(list) => IpcResponse::Projects(list),
                Err(e) => IpcResponse::Error {
                    code: e.code(),
                    message: e.to_string(),
                },
            },
            IpcRequest::GetSnapshot { project_id } => match coord.get_snapshot(&project_id) {
                Ok(snap) => IpcResponse::Snapshot(Box::new(snap)),
                Err(e) => IpcResponse::Error {
                    code: e.code(),
                    message: e.to_string(),
                },
            },
            IpcRequest::SubmitCommand { actor, envelope } => {
                IpcResponse::Command(coord.handle_command(&actor, *envelope))
            }
            IpcRequest::PollEvents {
                project_id,
                after_sequence,
                limit,
            } => match (
                coord
                    .store
                    .list_events_after(&project_id, after_sequence, limit.min(200)),
                coord.store.latest_event_sequence(&project_id),
            ) {
                (Ok(events), Ok(latest_cursor)) => IpcResponse::Events {
                    events,
                    latest_cursor,
                },
                (Err(e), _) | (_, Err(e)) => IpcResponse::Error {
                    code: e.code(),
                    message: e.to_string(),
                },
            },
            IpcRequest::Shutdown => {
                shutdown.cancel();
                IpcResponse::ShuttingDown
            }
        };

        let frame = encode_ndjson_frame(&resp)?;
        write_half
            .write_all(&frame)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
        write_half
            .flush()
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
    }
    Ok(())
}

/// Async IPC client used by `r2` CLI and `r2-tui` to communicate with `r2d`.
#[derive(Clone)]
pub struct LocalIpcClient {
    socket_path: PathBuf,
}

impl LocalIpcClient {
    pub fn new(socket_path: impl AsRef<Path>) -> Self {
        Self {
            socket_path: socket_path.as_ref().to_path_buf(),
        }
    }

    pub async fn send(&self, req: &IpcRequest) -> Result<IpcResponse, DomainError> {
        let stream = UnixStream::connect(&self.socket_path).await.map_err(|e| {
            DomainError::NotFound(format!(
                "failed to connect to local r2d socket {}: {e}",
                self.socket_path.display()
            ))
        })?;
        let (read_half, mut write_half) = stream.into_split();
        let frame = encode_ndjson_frame(req)?;
        write_half
            .write_all(&frame)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
        write_half
            .flush()
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;

        let mut reader = BufReader::new(read_half);
        let mut line = Vec::new();
        reader
            .read_until(b'\n', &mut line)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
        decode_ndjson_frame(&line)
    }
}

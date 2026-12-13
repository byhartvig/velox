use dispatch2::DispatchQueue;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::sync::mpsc;
use std::time::Duration;
use velox_core::ipc::{IpcRequest, IpcResponse};

/// Starts the local Unix domain socket IPC server (`0600` permissions) on a background thread.
/// Every incoming `IpcRequest` is dispatched onto the macOS AppKit main queue so WebKit & AppKit
/// calls run safely on the main thread, and the `IpcResponse` is returned over the socket.
pub fn start_ipc_server(handler: fn(IpcRequest, mpsc::Sender<IpcResponse>)) {
    let sock_path = velox_core::ipc_socket_path();
    let _ = std::fs::remove_file(&sock_path);
    if let Some(parent) = sock_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    std::thread::Builder::new()
        .name("velox-ipc".to_string())
        .spawn(move || {
            let listener = match UnixListener::bind(&sock_path) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("[velox-ipc] failed to bind {:?}: {}", sock_path, e);
                    return;
                }
            };
            let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));

            for stream_res in listener.incoming() {
                let Ok(mut stream) = stream_res else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));

                let cloned = match stream.try_clone() {
                    Ok(s) => s,
                    Err(_) => continue,
                };
                let mut reader = BufReader::new(cloned);
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                    continue;
                }

                let response = match serde_json::from_str::<IpcRequest>(&line) {
                    Ok(req) => {
                        let (tx, rx) = mpsc::channel::<IpcResponse>();
                        DispatchQueue::main().exec_async(move || {
                            handler(req, tx);
                        });
                        match rx.recv_timeout(Duration::from_secs(120)) {
                            Ok(resp) => resp,
                            Err(_) => IpcResponse::err("Timed out waiting for browser main thread"),
                        }
                    }
                    Err(e) => IpcResponse::err(format!("Invalid IPC request JSON: {}", e)),
                };

                if let Ok(mut json) = serde_json::to_string(&response) {
                    json.push('\n');
                    let _ = stream.write_all(json.as_bytes());
                    let _ = stream.flush();
                }
            }
        })
        .ok();
}

use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use velox_core::ipc::{
    AGENT_TIMEOUT, AgentRequest, MAX_AGENT_REQUEST_BYTES, MAX_AGENT_RESPONSE_BYTES,
    agent_socket_path, read_agent_frame, write_agent_frame,
};
use velox_core::review::{effective_uid, encode_json, verify_peer};

#[derive(Clone)]
pub(crate) struct AgentReply {
    sender: mpsc::Sender<IpcResponse>,
    pub(crate) deadline: Instant,
}

impl AgentReply {
    pub(crate) fn send(&self, response: IpcResponse) {
        if Instant::now() < self.deadline {
            let _ = self.sender.send(response);
        }
    }
}

pub(crate) fn start_agent_server(handler: fn(AgentRequest, AgentReply)) {
    let path = agent_socket_path();
    std::thread::spawn(move || {
        let (listener, _lock) = match bind_agent_socket(&path) {
            Ok(bound) => bound,
            Err(error) => {
                eprintln!("[velox-agent] Could not bind browser MCP socket: {error}");
                return;
            }
        };
        let open = Arc::new(AtomicUsize::new(0));
        for connection in listener.incoming() {
            let Ok(stream) = connection else {
                continue;
            };
            let slot = AgentConnection(open.clone());
            if open.fetch_add(1, Ordering::Relaxed) < 8 {
                std::thread::spawn(move || {
                    let _slot = slot;
                    serve_agent(stream, handler);
                });
            }
        }
    });
}

struct AgentConnection(Arc<AtomicUsize>);

impl Drop for AgentConnection {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn bind_agent_socket(path: &std::path::Path) -> io::Result<(UnixListener, std::fs::File)> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let dir = std::fs::metadata(parent)?;
    if !dir.is_dir() || dir.uid() != effective_uid() || dir.mode() & 0o022 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(0x100) // Darwin O_NOFOLLOW.
        .open(path.with_file_name("agent.lock"))?;
    lock.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => io::Error::from(io::ErrorKind::AddrInUse),
        std::fs::TryLockError::Error(error) => error,
    })?;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() && meta.uid() == effective_uid() => {
            match UnixStream::connect(path) {
                Ok(_) => return Err(io::ErrorKind::AddrInUse.into()),
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                    std::fs::remove_file(path)?;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(_) => return Err(io::ErrorKind::PermissionDenied.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok((listener, lock))
}

fn serve_agent(stream: UnixStream, handler: fn(AgentRequest, AgentReply)) {
    if verify_peer(&stream).is_err() {
        return;
    }
    let response = match read_agent_frame(&stream, MAX_AGENT_REQUEST_BYTES, Duration::from_secs(2))
    {
        Ok(None) => return,
        Ok(Some(frame)) => match serde_json::from_slice::<AgentRequest>(&frame) {
            Ok(request) => {
                let (sender, receiver) = mpsc::channel();
                let deadline = Instant::now() + AGENT_TIMEOUT;
                DispatchQueue::main().exec_async(move || {
                    if Instant::now() < deadline {
                        handler(request, AgentReply { sender, deadline });
                    }
                });
                receiver
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap_or_else(|_| IpcResponse::err("Browser action did not finish in time."))
            }
            Err(_) => IpcResponse::err("Invalid browser MCP request."),
        },
        Err(_) => IpcResponse::err("Invalid browser MCP frame."),
    };
    let frame = encode_json(&response, MAX_AGENT_RESPONSE_BYTES).unwrap_or_else(|_| {
        b"{\"ok\":false,\"error\":\"Browser result exceeds the size limit.\"}".to_vec()
    });
    let _ = write_agent_frame(&stream, &frame, Duration::from_secs(3));
}

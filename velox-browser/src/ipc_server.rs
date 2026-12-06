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

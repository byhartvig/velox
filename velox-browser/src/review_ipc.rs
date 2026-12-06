use dispatch2::DispatchQueue;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use velox_core::review::{
    MAX_REVIEW_REQUEST_BYTES, MAX_REVIEW_RESPONSE_BYTES, REVIEW_UNAVAILABLE, ReviewRequest,
    ReviewResponse, effective_uid, encode_json, read_socket_frame, review_socket_path, verify_peer,
    write_socket_frame,
};

const MAX_CONNECTIONS: usize = 4;
const RELAUNCH_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const HANDLER_TIMEOUT: Duration = Duration::from_secs(10);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(3);

pub(crate) const REVIEW_HANDLER_EXPIRED: &str = "The browser review request expired.";

#[derive(Clone)]
pub(crate) struct ReviewReply {
    tx: mpsc::Sender<ReviewResponse>,
    lease: Arc<HandlerLease>,
}

struct HandlerLease {
    deadline: Instant,
    finished: Mutex<bool>,
}

impl HandlerLease {
    fn receive(&self, rx: mpsc::Receiver<ReviewResponse>) -> ReviewResponse {
        let response = rx.recv_timeout(self.deadline.saturating_duration_since(Instant::now()));
        let mut finished = self.finished.lock().unwrap();
        // A commit admitted before the deadline can race recv_timeout. The same lock
        // lets it finish before we write its reply or cancel the request.
        match response.or_else(|_| rx.try_recv()) {
            Ok(response) => response,
            Err(_) => {
                *finished = true;
                ReviewResponse::err(if Instant::now() >= self.deadline {
                    REVIEW_HANDLER_EXPIRED
                } else {
                    "The browser did not complete the review request."
                })
            }
        }
    }
}

impl ReviewReply {
    pub(crate) fn channel(deadline: Instant) -> (Self, mpsc::Receiver<ReviewResponse>) {
        let (tx, rx) = mpsc::channel();
        let lease = Arc::new(HandlerLease {
            deadline,
            finished: Mutex::new(false),
        });
        (Self { tx, lease }, rx)
    }

    pub(crate) fn deadline(&self) -> Instant {
        self.lease.deadline
    }

    pub(crate) fn is_active(&self) -> bool {
        let finished = self.lease.finished.lock().unwrap();
        !*finished && Instant::now() < self.deadline()
    }

    pub(crate) fn send(&self, response: ReviewResponse) {
        self.complete(response, || {});
    }

    pub(crate) fn complete(&self, response: ReviewResponse, commit: impl FnOnce()) -> bool {
        let mut finished = self.lease.finished.lock().unwrap();
        if *finished || Instant::now() >= self.deadline() || self.tx.send(response).is_err() {
            return false;
        }
        *finished = true;
        // Only prepared, in-memory state changes belong in this callback.
        commit();
        true
    }
}

pub(crate) fn start(handler: fn(ReviewRequest, ReviewReply)) {
    let path = review_socket_path();
    if let Err(error) = std::thread::Builder::new()
        .name("velox-review-listener".into())
        .spawn(move || {
            let listener = match ReviewListener::bind_after_relaunch(path, RELAUNCH_TIMEOUT) {
                Ok(listener) => listener,
                Err(error) => {
                    eprintln!("[velox-review] Could not start review IPC: {error}");
                    return;
                }
            };
            let connections = Arc::new(AtomicUsize::new(0));
            for connection in listener.socket.incoming() {
                match connection {
                    Ok(stream) => {
                        let Some(slot) = ConnectionSlot::acquire(connections.clone()) else {
                            continue;
                        };
                        let _ = std::thread::Builder::new()
                            .name("velox-review-connection".into())
                            .spawn(move || {
                                let _slot = slot;
                                serve_connection(stream, HANDLER_TIMEOUT, |request, reply| {
                                    DispatchQueue::main().exec_async(move || {
                                        if reply.is_active() {
                                            handler(request, reply);
                                        }
                                    });
                                });
                            });
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => {
                        eprintln!("[velox-review] Listener stopped: {error}");
                        break;
                    }
                }
            }
        })
    {
        eprintln!("[velox-review] Could not start listener thread: {error}");
    }
}

fn serve_connection(
    stream: UnixStream,
    handler_timeout: Duration,
    dispatch: impl FnOnce(ReviewRequest, ReviewReply),
) {
    if verify_peer(&stream).is_err() {
        return;
    }
    let frame = match read_socket_frame(&stream, MAX_REVIEW_REQUEST_BYTES, REQUEST_TIMEOUT) {
        Ok(Some(frame)) => frame,
        Ok(None) => return,
        Err(_) => {
            send_response(
                &stream,
                ReviewResponse::err("Invalid review request frame."),
                false,
            );
            return;
        }
    };
    let Ok(mut request) = serde_json::from_slice::<ReviewRequest>(&frame) else {
        send_response(
            &stream,
            ReviewResponse::err("Invalid review request."),
            false,
        );
        return;
    };
    if !request.normalize_id() {
        send_response(&stream, ReviewResponse::err(REVIEW_UNAVAILABLE), false);
        return;
    }
    let capture = request.is_capture();
    let (reply, rx) = ReviewReply::channel(Instant::now() + handler_timeout);
    let lease = reply.lease.clone();
    dispatch(request, reply);
    send_response(&stream, lease.receive(rx), capture);
}

fn send_response(stream: &UnixStream, response: ReviewResponse, capture: bool) {
    let bytes = response
        .validate(capture)
        .and_then(|_| encode_json(&response, MAX_REVIEW_RESPONSE_BYTES))
        .unwrap_or_else(|_| {
            encode_json(
                &ReviewResponse::err("Review evidence was invalid or exceeded the size limit."),
                MAX_REVIEW_RESPONSE_BYTES,
            )
            .expect("static review error fits in one frame")
        });
    // Delivery has a separate write budget. A write failure does not undo a native commit.
    let _ = write_socket_frame(stream, &bytes, RESPONSE_TIMEOUT);
}

struct ConnectionSlot(Arc<AtomicUsize>);

impl ConnectionSlot {
    fn acquire(connections: Arc<AtomicUsize>) -> Option<Self> {
        let slot = Self(connections);
        let open = slot.0.fetch_add(1, Ordering::Relaxed);
        if open < MAX_CONNECTIONS {
            Some(slot)
        } else {
            None
        }
    }
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct ReviewListener {
    socket: UnixListener,
    path: PathBuf,
    identity: Metadata,
    _lock: File,
}

impl ReviewListener {
    fn bind_after_relaunch(path: PathBuf, timeout: Duration) -> io::Result<Self> {
        let deadline = Instant::now() + timeout;
        loop {
            match Self::bind(path.clone()) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(io::ErrorKind::AddrInUse.into());
                    }
                    std::thread::sleep(remaining.min(Duration::from_millis(100)));
                }
                result => return result,
            }
        }
    }

    fn bind(path: PathBuf) -> io::Result<Self> {
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let metadata = fs::metadata(parent)?;
        if !metadata.is_dir() || metadata.uid() != effective_uid() || metadata.mode() & 0o022 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let lock = listener_lock(&path.with_file_name("review.lock"))?;
        if owned_socket(&path)?.is_some() {
            match UnixStream::connect(&path) {
                Ok(_) => return Err(io::ErrorKind::AddrInUse.into()),
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                    fs::remove_file(&path)?;
                }
                Err(error) => return Err(error),
            }
        }

        // Set the final mode in a private directory before publishing the socket.
        let stage = path.with_file_name(".review");
        match DirBuilder::new().mode(0o700).create(&stage) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let metadata = fs::symlink_metadata(&stage)?;
                if !metadata.is_dir()
                    || metadata.uid() != effective_uid()
                    || metadata.mode() & 0o777 != 0o700
                {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
            }
            Err(error) => return Err(error),
        }
        let staged_socket = stage.join("s");
        if owned_socket(&staged_socket)?.is_some() {
            fs::remove_file(&staged_socket)?;
        }
        let published = (|| {
            let socket = UnixListener::bind(&staged_socket)?;
            fs::set_permissions(&staged_socket, fs::Permissions::from_mode(0o600))?;
            let identity = fs::symlink_metadata(&staged_socket)?;
            fs::hard_link(&staged_socket, &path)?;
            Ok(Self {
                socket,
                path,
                identity,
                _lock: lock,
            })
        })();
        let _ = fs::remove_file(&staged_socket);
        let _ = fs::remove_dir(&stage);
        published
    }
}

impl Drop for ReviewListener {
    fn drop(&mut self) {
        if let Ok(Some(current)) = owned_socket(&self.path)
            && current.dev() == self.identity.dev()
            && current.ino() == self.identity.ino()
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn listener_lock(path: &Path) -> io::Result<File> {
    let lock = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(path)?;
            if !metadata.is_file() || metadata.uid() != effective_uid() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            OpenOptions::new().write(true).open(path)?
        }
        Err(error) => return Err(error),
    };
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(TryLockError::WouldBlock) => Err(io::ErrorKind::WouldBlock.into()),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn owned_socket(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_socket() && metadata.uid() == effective_uid() => {
            Ok(Some(metadata))
        }
        Ok(_) => Err(io::ErrorKind::PermissionDenied.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::symlink;
    use uuid::Uuid;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let dir = Path::new("/tmp").join(format!("velox-review-{}", Uuid::new_v4()));
            DirBuilder::new().mode(0o700).create(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn publishes_private_socket_and_reclaims_stale_socket_without_stealing_live_socket() {
        let dir = TempDir::new();
        let path = dir.0.join("review.sock");
        drop(UnixListener::bind(&path).unwrap());
        let listener = ReviewListener::bind(path.clone()).unwrap();
        assert_eq!(fs::symlink_metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert!(
            matches!(ReviewListener::bind(path.clone()), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
        );
        let _client = UnixStream::connect(&path).unwrap();
        let _server = listener.socket.accept().unwrap();
        drop(listener);
        assert!(!path.exists());
        assert!(ReviewListener::bind(path).is_ok());
    }

    #[test]
    fn replacement_listener_waits_for_the_previous_instance() {
        let dir = TempDir::new();
        let path = dir.0.join("review.sock");
        let previous = ReviewListener::bind(path.clone()).unwrap();
        let replacement_path = path.clone();
        let replacement = std::thread::spawn(move || {
            ReviewListener::bind_after_relaunch(replacement_path, Duration::from_secs(1)).unwrap()
        });
        std::thread::sleep(Duration::from_millis(150));
        assert!(!replacement.is_finished());
        drop(previous);
        let replacement = replacement.join().unwrap();
        let _client = UnixStream::connect(&path).unwrap();
        let _server = replacement.socket.accept().unwrap();
    }

    #[test]
    fn preserves_non_socket_paths_and_unlocked_live_listeners() {
        let dir = TempDir::new();
        let path = dir.0.join("review.sock");
        let target = dir.0.join("keep");
        fs::write(&target, b"keep").unwrap();
        symlink(&target, &path).unwrap();
        assert!(ReviewListener::bind(path.clone()).is_err());
        assert!(
            fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        fs::remove_file(&path).unwrap();
        let active = UnixListener::bind(&path).unwrap();
        assert!(
            matches!(ReviewListener::bind(path), Err(e) if e.kind() == io::ErrorKind::AddrInUse)
        );
        let _server = active.accept().unwrap();
    }

    #[test]
    fn rejects_out_of_contract_requests_before_dispatch() {
        for request in [
            format!("{}\n", "x".repeat(MAX_REVIEW_REQUEST_BYTES + 1)),
            "{\"cmd\":\"status\",\"review_id\":\"../x\"}\n".into(),
            format!(
                "{{\"cmd\":\"capture\",\"review_id\":\"{}\",\"output_path\":\"/tmp/test\"}}\n",
                Uuid::new_v4()
            ),
        ] {
            let (mut client, server) = UnixStream::pair().unwrap();
            let worker = std::thread::spawn(|| {
                serve_connection(server, HANDLER_TIMEOUT, |_, _| {
                    panic!("unauthorized dispatch")
                });
            });
            client.write_all(request.as_bytes()).unwrap();
            let frame = read_socket_frame(&client, MAX_REVIEW_RESPONSE_BYTES, REQUEST_TIMEOUT)
                .unwrap()
                .unwrap();
            assert!(!serde_json::from_slice::<ReviewResponse>(&frame).unwrap().ok);
            worker.join().unwrap();
        }
    }

    #[test]
    fn dispatch_and_commit_share_the_handler_deadline() {
        let (mut client, server) = UnixStream::pair().unwrap();
        // Keep the peer open until we have read its reply. macOS can reject a
        // socket timeout update on a disconnected socket pair.
        let _server_open = server.try_clone().unwrap();
        let (dispatch, queued) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            serve_connection(server, Duration::ZERO, |_, reply| {
                dispatch.send(reply).unwrap();
            });
        });
        writeln!(
            client,
            r#"{{"cmd":"status","review_id":"{}"}}"#,
            Uuid::new_v4()
        )
        .unwrap();
        let reply = queued.recv_timeout(REQUEST_TIMEOUT).unwrap();
        let frame = read_socket_frame(&client, MAX_REVIEW_RESPONSE_BYTES, REQUEST_TIMEOUT)
            .unwrap()
            .unwrap();
        let response = serde_json::from_slice::<ReviewResponse>(&frame).unwrap();
        assert_eq!(response.error.as_deref(), Some(REVIEW_HANDLER_EXPIRED));
        assert!(!reply.is_active());
        assert!(!reply.complete(ReviewResponse::success(true), || panic!("late commit")));
        worker.join().unwrap();
    }

    #[test]
    fn native_commit_requires_an_open_reply_and_can_only_complete_once() {
        let (reply, rx) = ReviewReply::channel(Instant::now() + HANDLER_TIMEOUT);
        let mut committed = false;
        assert!(reply.complete(ReviewResponse::success(true), || committed = true));
        assert!(committed);
        assert!(reply.lease.receive(rx).ok);
        assert!(!reply.complete(ReviewResponse::success(true), || panic!("duplicate commit")));

        let (reply, rx) = ReviewReply::channel(Instant::now() + HANDLER_TIMEOUT);
        drop(rx);
        assert!(!reply.complete(ReviewResponse::success(true), || panic!("abandoned commit")));
    }

    #[test]
    fn replaces_oversized_native_evidence_with_a_bounded_error() {
        let (client, server) = UnixStream::pair().unwrap();
        let worker = std::thread::spawn(move || {
            send_response(
                &server,
                ReviewResponse::success("x".repeat(velox_core::review::MAX_REVIEW_EVIDENCE_BYTES)),
                false,
            );
        });
        let frame = read_socket_frame(&client, 512, REQUEST_TIMEOUT)
            .unwrap()
            .unwrap();
        assert!(!serde_json::from_slice::<ReviewResponse>(&frame).unwrap().ok);
        worker.join().unwrap();
    }
}

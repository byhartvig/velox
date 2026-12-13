//! One worker owns each PTY, including all I/O and child reaping.
use std::collections::{BTreeMap, VecDeque};
use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const OUTPUT_LIMIT: usize = 1024 * 1024;
const PENDING_INPUT_LIMIT: usize = 256 * 1024;

#[derive(Default)]
pub struct Output {
    bytes: VecDeque<u8>,
    start: u64,
    pub exited: Option<i32>,
}

impl Output {
    pub fn chunk(&self, offset: u64) -> (u64, Vec<u8>) {
        let offset = offset.max(self.start);
        let skip = offset.saturating_sub(self.start) as usize;
        (
            offset,
            self.bytes.iter().skip(skip).take(16_384).copied().collect(),
        )
    }

    fn append(&mut self, data: &[u8]) {
        let trimmed = (self.bytes.len() + data.len()).saturating_sub(OUTPUT_LIMIT);
        self.bytes.drain(..trimmed);
        self.start += trimmed as u64;
        self.bytes.extend(data);
    }
}

pub enum Input {
    Bytes(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Stop,
    Kill,
}

pub struct Pty {
    pid: libc::pid_t,
    input: mpsc::SyncSender<Input>,
    pub output: Arc<Mutex<Output>>,
    worker: std::thread::JoinHandle<()>,
}

impl Pty {
    pub fn pid(&self) -> libc::pid_t {
        self.pid
    }

    pub fn send(&self, input: Input) -> Result<(), &'static str> {
        self.input.try_send(input).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => "Terminal input queue is full",
            mpsc::TrySendError::Disconnected(_) => "Terminal has exited",
        })
    }

    pub fn shutdown(self) -> std::thread::JoinHandle<()> {
        drop(self.input);
        self.worker
    }

    pub fn spawn(cwd: &Path, task: Option<(&str, &[String], u16)>) -> io::Result<Self> {
        let shell = if task.is_some() {
            "/bin/sh".into()
        } else {
            std::env::var_os("SHELL")
                .filter(|value| Path::new(value).is_absolute())
                .unwrap_or_else(|| "/bin/zsh".into())
        };
        let shell = cstring(shell.as_bytes())?;
        let cwd = cstring(cwd.as_os_str().as_bytes())?;
        let mut argv = vec![shell.clone()];
        let mut env = BTreeMap::new();
        if let Some((command, names, port)) = task {
            for name in [
                "PATH", "HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "LANG", "LC_ALL",
            ] {
                if let Some(value) = std::env::var_os(name) {
                    env.insert(name.into(), value);
                }
            }
            for name in names {
                if let Some(value) = std::env::var_os(name) {
                    env.insert(name.into(), value);
                }
            }
            let path = env.remove(std::ffi::OsStr::new("PATH")).unwrap_or_default();
            if let Ok(path) = std::env::join_paths(
                std::env::split_paths(&path)
                    .filter(|path| path.is_absolute())
                    .chain(
                        [
                            "/opt/homebrew/bin",
                            "/usr/local/bin",
                            "/usr/bin",
                            "/bin",
                            "/usr/sbin",
                            "/sbin",
                        ]
                        .map(std::path::PathBuf::from),
                    ),
            ) {
                env.insert("PATH".into(), path);
            }
            env.insert("PORT".into(), port.to_string().into());
            // Use a non-interactive POSIX shell for explicitly run dev tasks.
            argv.extend([cstring(b"-c")?, cstring(command.as_bytes())?]);
        } else {
            env.extend(std::env::vars_os());
            argv.extend([cstring(b"-l")?, cstring(b"-i")?]);
        }
        env.insert("TERM".into(), "xterm-256color".into());
        env.insert("COLORTERM".into(), "truecolor".into());
        let env: Vec<_> = env
            .into_iter()
            .map(|(name, value)| {
                let mut entry = name.into_vec();
                entry.push(b'=');
                entry.extend(value.into_vec());
                cstring(&entry)
            })
            .collect::<io::Result<_>>()?;
        let argv = pointers(&argv);
        let env = pointers(&env);
        let mut master = -1;
        let mut size = window_size(80, 24);
        // Prepare all allocations before fork. The child calls only async-signal-safe functions.
        let pid = unsafe {
            libc::forkpty(
                &mut master,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if pid < 0 {
            return Err(io::Error::last_os_error());
        }
        if pid == 0 {
            unsafe {
                let error: &[u8] = if libc::chdir(cwd.as_ptr()) == 0 {
                    libc::execve(shell.as_ptr(), argv.as_ptr(), env.as_ptr());
                    b"Could not start login shell\r\n"
                } else {
                    b"Could not enter checkout\r\n"
                };
                libc::write(libc::STDERR_FILENO, error.as_ptr().cast(), error.len());
                libc::_exit(127);
            }
        }
        let master = unsafe { OwnedFd::from_raw_fd(master) };
        let fd = master.as_raw_fd();
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0
            || unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0
        {
            let error = io::Error::last_os_error();
            kill_and_reap(pid, fd);
            return Err(error);
        }
        let (input, receiver) = mpsc::sync_channel(64);
        let output = Arc::new(Mutex::new(Output::default()));
        let log = Arc::clone(&output);
        let worker = match std::thread::Builder::new()
            .name("velox-pty".into())
            .spawn(move || {
                run(master, pid, receiver, &log);
            }) {
            Ok(worker) => worker,
            Err(error) => {
                kill_and_reap(pid, -1);
                return Err(error);
            }
        };
        Ok(Self {
            pid,
            input,
            output,
            worker,
        })
    }
}

fn cstring(bytes: &[u8]) -> io::Result<CString> {
    CString::new(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))
}

fn pointers(strings: &[CString]) -> Vec<*const libc::c_char> {
    strings
        .iter()
        .map(|value| value.as_ptr())
        .chain([std::ptr::null()])
        .collect()
}

fn window_size(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

fn signal_session(pid: libc::pid_t, fd: libc::c_int, signal: libc::c_int) {
    unsafe {
        let foreground = libc::tcgetpgrp(fd);
        if foreground > 0 && foreground != pid && libc::getsid(foreground) == pid {
            libc::kill(-foreground, signal);
        }
        // A shell can run background jobs in additional process groups within
        // its session. Signals are limited to that session, including on quit.
        let count = libc::proc_listallpids(std::ptr::null_mut(), 0);
        if count > 0 {
            let mut pids = vec![0; count as usize + 64];
            let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
            let count = libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes);
            for &member in pids.iter().take(count.max(0) as usize) {
                if member > 0 && member != pid && libc::getsid(member) == pid {
                    libc::kill(member, signal);
                }
            }
        }
        // The forked child may still be setting up its session.
        if libc::kill(-pid, signal) != 0 {
            libc::kill(pid, signal);
        }
    }
}

fn kill_and_reap(pid: libc::pid_t, fd: libc::c_int) {
    signal_session(pid, fd, libc::SIGKILL);
    while unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) } < 0 {
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            break;
        }
    }
}

fn run(master: OwnedFd, pid: libc::pid_t, input: mpsc::Receiver<Input>, output: &Mutex<Output>) {
    let fd = master.as_raw_fd();
    let mut pending = VecDeque::new();
    let mut buffer = [0; 8192];
    loop {
        for _ in 0..64 {
            match input.try_recv() {
                Ok(Input::Bytes(bytes)) => {
                    if pending.len() + bytes.len() <= PENDING_INPUT_LIMIT {
                        pending.extend(bytes);
                    }
                }
                Ok(Input::Resize { cols, rows }) => unsafe {
                    libc::ioctl(fd, libc::TIOCSWINSZ, &window_size(cols, rows));
                },
                Ok(Input::Stop) => signal_session(pid, fd, libc::SIGHUP),
                Ok(Input::Kill) => signal_session(pid, fd, libc::SIGKILL),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    kill_and_reap(pid, fd);
                    return;
                }
            }
        }
        let events = libc::POLLIN | if pending.is_empty() { 0 } else { libc::POLLOUT };
        let mut descriptor = libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        let _ = unsafe { libc::poll(&mut descriptor, 1, 25) };
        if descriptor.revents & libc::POLLOUT != 0 {
            let chunk = pending.as_slices().0;
            let count = unsafe { libc::write(fd, chunk.as_ptr().cast(), chunk.len()) };
            if count > 0 {
                pending.drain(..count as usize);
            }
        }
        if descriptor.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            for _ in 0..32 {
                let count = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                if count <= 0 {
                    break;
                }
                output.lock().unwrap().append(&buffer[..count as usize]);
            }
        }
        let mut status = 0;
        let result = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if result == pid {
            // Flush output written after poll but just before the child exited.
            for _ in 0..32 {
                let count = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                if count <= 0 {
                    break;
                }
                output.lock().unwrap().append(&buffer[..count as usize]);
            }
            let code = if libc::WIFEXITED(status) {
                libc::WEXITSTATUS(status)
            } else {
                128 + libc::WTERMSIG(status)
            };
            output.lock().unwrap().exited = Some(code);
            return;
        }
        if result < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            output.lock().unwrap().exited = Some(1);
            return;
        }
        if descriptor.revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn pty_applies_checkout_environment_and_resize_before_delivering_input() {
        // forkpty briefly inherits open descriptors before execve. Run it in a
        // standalone test process so other tests' socket locks cannot leak in.
        const CHILD: &str = "VELOX_PTY_TEST_PROCESS";
        if std::env::var_os(CHILD).is_none() {
            let name = module_path!().split_once("::").unwrap().1;
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &format!("{name}::pty_applies_checkout_environment_and_resize_before_delivering_input")])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}"
            );
            return;
        }
        let cwd = std::env::temp_dir().canonicalize().unwrap();
        let command = r#"test -t 0 || exit 3; printf 'ready\n'; read line; pwd; stty size; printf '%s %s\n' "$PORT" "$line""#;
        let pty = Pty::spawn(&cwd, Some((command, &[], 4312))).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut sent = false;
        while Instant::now() < deadline {
            let (bytes, exited) = {
                let output = pty.output.lock().unwrap();
                (output.chunk(0).1, output.exited)
            };
            let output = String::from_utf8_lossy(&bytes);
            if let Some(code) = exited {
                assert_eq!(code, 0, "{output}");
                assert!(output.contains(cwd.to_str().unwrap()), "{output}");
                assert!(output.contains("38 120"), "{output}");
                assert!(output.contains("4312 fixture"), "{output}");
                pty.shutdown().join().unwrap();
                return;
            }
            if !sent && output.contains("ready") {
                pty.send(Input::Resize {
                    cols: 120,
                    rows: 38,
                })
                .unwrap();
                pty.send(Input::Bytes(b"fixture\n".to_vec())).unwrap();
                sent = true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        pty.shutdown().join().unwrap();
        panic!("PTY did not complete");
    }

    #[test]
    fn output_retention_advances_the_stream_offset() {
        let mut output = Output::default();
        for _ in 0..128 {
            output.append(&[b'a'; 8192]);
        }
        output.append(b"tail");
        assert_eq!(output.chunk(0).0, 4);
        assert_eq!(output.chunk(OUTPUT_LIMIT as u64).1, b"tail");
    }
}

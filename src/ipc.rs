//! Local Unix domain socket IPC between `rrgb-daemon` and `rrgb` CLI / GUI clients.
//!
//! Security & reliability invariants:
//! - Socket lives in `$XDG_RUNTIME_DIR/rrgb-daemon.sock` (fallback `/run/user/<uid>/rrgb-daemon.sock`, never `/tmp`).
//! - Parent directory must be owned by the current effective UID; socket permissions are `0o600`.
//! - All descriptors use `O_CLOEXEC`; line reads are bounded to `MAX_LINE_BYTES` (4096 bytes).
//! - Client operations enforce a `500ms` read/write timeout.
//! - `HOLD_PAUSE` state is bound strictly to the lifetime of the open client socket FD, so a
//!   crashing or exiting client automatically unpauses the daemon on EOF/close.

use std::fs::{self, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::settings::Settings;

pub const MAX_LINE_BYTES: usize = 4096;
pub const CLIENT_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_SERVER_CLIENTS: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum IpcCommand {
    Ping,
    Apply,
    ApplyForce,
    ApplyTransient(Box<Settings>),
    HoldPause,
    Rescan,
    GetStatus,
}

pub fn socket_path_in(dir: &Path) -> PathBuf {
    dir.join("rrgb-daemon.sock")
}

pub fn default_socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return socket_path_in(Path::new(&dir));
    }
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let uid = unsafe { libc::geteuid() };
    socket_path_in(Path::new(&format!("/run/user/{}", uid)))
}

fn set_cloexec(fd: RawFd) {
    // SAFETY: `fd` is an open file descriptor owned by caller.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags >= 0 {
            let _ = libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
        }
    }
}

fn ensure_secure_parent(parent: &Path) -> io::Result<()> {
    if !parent.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    let meta = fs::symlink_metadata(parent)?;
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "IPC socket parent is not a real directory",
        ));
    }
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let uid = unsafe { libc::geteuid() };
    if meta.uid() != uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "IPC socket parent directory is not owned by current user",
        ));
    }
    Ok(())
}

pub fn parse_command(raw_line: &str) -> Result<IpcCommand, String> {
    let line = raw_line.trim_end_matches(&['\r', '\n'][..]);
    if line.len() > MAX_LINE_BYTES {
        return Err("command exceeds 4096-byte limit".to_string());
    }
    if line == "PING" {
        Ok(IpcCommand::Ping)
    } else if line == "APPLY" {
        Ok(IpcCommand::Apply)
    } else if line == "APPLY_FORCE" {
        Ok(IpcCommand::ApplyForce)
    } else if line == "HOLD_PAUSE" {
        Ok(IpcCommand::HoldPause)
    } else if line == "RESCAN" {
        Ok(IpcCommand::Rescan)
    } else if line == "GET_STATUS" {
        Ok(IpcCommand::GetStatus)
    } else if let Some(json) = line.strip_prefix("APPLY_TRANSIENT ") {
        let mut settings: Settings = serde_json::from_str(json)
            .map_err(|e| format!("invalid APPLY_TRANSIENT JSON: {}", e))?;
        settings.sanitize();
        Ok(IpcCommand::ApplyTransient(Box::new(settings)))
    } else {
        Err("unknown IPC command".to_string())
    }
}

struct IpcClientConn {
    stream: UnixStream,
    buf: Vec<u8>,
    holding_pause: bool,
}

impl IpcClientConn {
    fn new(stream: UnixStream) -> io::Result<Self> {
        set_cloexec(stream.as_raw_fd());
        stream.set_nonblocking(true)?;
        let _ = stream.set_write_timeout(Some(CLIENT_TIMEOUT));
        Ok(Self {
            stream,
            buf: Vec::with_capacity(256),
            holding_pause: false,
        })
    }

    fn send_reply(&mut self, reply: &str) -> bool {
        let bytes = reply.as_bytes();
        let mut written = 0;
        while written < bytes.len() {
            match self.stream.write(&bytes[written..]) {
                Ok(0) => return false,
                Ok(n) => written += n,
                Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => return false,
                Err(_) => return false,
            }
        }
        true
    }
}

/// Non-blocking IPC server integrated into `run_daemon`'s single `poll()` loop.
///
/// Caller MUST acquire the daemon advisory lock (`try_acquire_daemon_lock()`) BEFORE
/// calling `IpcServer::bind` so a duplicate daemon cannot unlink an active socket.
pub struct IpcServer {
    listener: UnixListener,
    path: PathBuf,
    clients: Vec<IpcClientConn>,
}

impl IpcServer {
    pub fn bind_default() -> io::Result<Self> {
        Self::bind(default_socket_path())
    }

    pub fn bind(path: PathBuf) -> io::Result<Self> {
        let parent = path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "IPC socket path has no parent")
        })?;
        ensure_secure_parent(parent)?;

        if let Ok(meta) = fs::symlink_metadata(&path) {
            use std::os::unix::fs::FileTypeExt;
            if meta.file_type().is_socket() {
                let _ = fs::remove_file(&path);
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Refusing to remove non-socket file at IPC socket path",
                ));
            }
        }

        let listener = UnixListener::bind(&path)?;
        set_cloexec(listener.as_raw_fd());
        listener.set_nonblocking(true)?;
        fs::set_permissions(&path, Permissions::from_mode(0o600))?;

        Ok(Self {
            listener,
            path,
            clients: Vec::new(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn listener_fd(&self) -> RawFd {
        self.listener.as_raw_fd()
    }

    pub fn append_client_pollfds(&self, out: &mut Vec<libc::pollfd>) {
        for client in &self.clients {
            out.push(libc::pollfd {
                fd: client.stream.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
    }

    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    pub fn is_paused(&self) -> bool {
        self.clients.iter().any(|c| c.holding_pause)
    }

    pub fn accept_pending(&mut self) {
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if self.clients.len() >= MAX_SERVER_CLIENTS {
                        drop(stream);
                        continue;
                    }
                    if let Ok(conn) = IpcClientConn::new(stream) {
                        self.clients.push(conn);
                    }
                }
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }

    /// Process ready client FDs matching `client_pollfds` (same order as `append_client_pollfds`).
    pub fn process_clients<F>(&mut self, client_pollfds: &[libc::pollfd], mut on_command: F)
    where
        F: FnMut(IpcCommand) -> Result<Option<String>, String>,
    {
        let mut to_remove = Vec::new();
        let count = self.clients.len().min(client_pollfds.len());

        for (idx, pfd) in client_pollfds.iter().enumerate().take(count) {
            let revents = pfd.revents;
            if revents == 0 {
                continue;
            }
            if (revents & (libc::POLLERR | libc::POLLNVAL)) != 0 {
                to_remove.push(idx);
                continue;
            }

            let mut eof_or_err = false;
            let mut tmp = [0u8; 1024];

            if (revents & (libc::POLLIN | libc::POLLHUP)) != 0 {
                loop {
                    match self.clients[idx].stream.read(&mut tmp) {
                        Ok(0) => {
                            eof_or_err = true;
                            break;
                        }
                        Ok(n) => {
                            if self.clients[idx].buf.len() + n > MAX_LINE_BYTES + 1 {
                                let _ = self.clients[idx].send_reply("ERR line too long\n");
                                eof_or_err = true;
                                break;
                            }
                            self.clients[idx].buf.extend_from_slice(&tmp[..n]);
                        }
                        Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(_) => {
                            eof_or_err = true;
                            break;
                        }
                    }
                }
            }

            while let Some(nl_pos) = self.clients[idx].buf.iter().position(|&b| b == b'\n') {
                let raw_line: Vec<u8> = self.clients[idx].buf.drain(..=nl_pos).collect();
                let line_str = match std::str::from_utf8(&raw_line) {
                    Ok(s) => s,
                    Err(_) => {
                        if !self.clients[idx].send_reply("ERR invalid UTF-8\n") {
                            eof_or_err = true;
                            break;
                        }
                        continue;
                    }
                };

                match parse_command(line_str) {
                    Ok(IpcCommand::Ping) => {
                        if !self.clients[idx].send_reply("PONG\n") {
                            eof_or_err = true;
                            break;
                        }
                    }
                    Ok(IpcCommand::HoldPause) => {
                        self.clients[idx].holding_pause = true;
                        match on_command(IpcCommand::HoldPause) {
                            Ok(_) => {
                                if !self.clients[idx].send_reply("OK\n") {
                                    eof_or_err = true;
                                    break;
                                }
                            }
                            Err(msg) => {
                                self.clients[idx].holding_pause = false;
                                let _ = self.clients[idx].send_reply(&format!("ERR {}\n", msg));
                            }
                        }
                    }
                    Ok(cmd @ (IpcCommand::Apply | IpcCommand::ApplyForce)) => {
                        // Only release pause on the issuing client so unrelated PauseGuard holders stay active.
                        self.clients[idx].holding_pause = false;
                        let reply = match on_command(cmd) {
                            Ok(Some(body)) => format!("{}\n", body),
                            Ok(None) => "OK\n".to_string(),
                            Err(msg) => format!("ERR {}\n", msg),
                        };
                        if !self.clients[idx].send_reply(&reply) {
                            eof_or_err = true;
                            break;
                        }
                    }
                    Ok(
                        cmd @ (IpcCommand::ApplyTransient(_)
                        | IpcCommand::Rescan
                        | IpcCommand::GetStatus),
                    ) => {
                        let reply = match on_command(cmd) {
                            Ok(Some(body)) => format!("{}\n", body),
                            Ok(None) => "OK\n".to_string(),
                            Err(msg) => format!("ERR {}\n", msg),
                        };
                        if !self.clients[idx].send_reply(&reply) {
                            eof_or_err = true;
                            break;
                        }
                    }
                    Err(msg) => {
                        if !self.clients[idx].send_reply(&format!("ERR {}\n", msg)) {
                            eof_or_err = true;
                            break;
                        }
                    }
                }
            }

            if eof_or_err || (revents & libc::POLLHUP) != 0 {
                to_remove.push(idx);
            }
        }

        for idx in to_remove.into_iter().rev() {
            self.clients.swap_remove(idx);
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// RAII guard holding an open `HOLD_PAUSE` IPC connection to `rrgb-daemon`.
/// Dropping this guard closes the socket FD and immediately unpauses the daemon.
pub struct PauseGuard {
    _stream: UnixStream,
}

fn connect_client(path: &Path) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(path)?;
    set_cloexec(stream.as_raw_fd());
    stream.set_read_timeout(Some(CLIENT_TIMEOUT))?;
    stream.set_write_timeout(Some(CLIENT_TIMEOUT))?;
    Ok(stream)
}

fn read_bounded_line(stream: &mut UnixStream) -> io::Result<String> {
    let mut buf = [0u8; MAX_LINE_BYTES];
    let mut total = 0usize;
    loop {
        if total >= MAX_LINE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "IPC response exceeded 4096-byte limit",
            ));
        }
        match stream.read(&mut buf[total..]) {
            Ok(0) => {
                if total == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "IPC daemon closed connection",
                    ));
                }
                break;
            }
            Ok(n) => {
                total += n;
                if buf[..total].contains(&b'\n') {
                    break;
                }
            }
            Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    let end = buf[..total]
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(total);
    let s = std::str::from_utf8(&buf[..end])
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid UTF-8 from IPC daemon"))?;
    Ok(s.trim_end_matches('\r').to_string())
}

fn send_command_at(path: &Path, line: &str) -> io::Result<(UnixStream, String)> {
    if line.len() >= MAX_LINE_BYTES || line.contains('\n') || line.contains('\r') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid IPC command framing",
        ));
    }
    let mut stream = connect_client(path)?;
    let mut payload = Vec::with_capacity(line.len() + 1);
    payload.extend_from_slice(line.as_bytes());
    payload.push(b'\n');
    stream.write_all(&payload)?;
    let reply = read_bounded_line(&mut stream)?;
    Ok((stream, reply))
}

fn expect_ok(reply: &str) -> io::Result<()> {
    if reply == "OK" {
        Ok(())
    } else if let Some(msg) = reply.strip_prefix("ERR ") {
        Err(io::Error::other(msg.to_string()))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Unexpected IPC reply: {}", reply),
        ))
    }
}

pub fn is_daemon_unavailable_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::NotFound
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof
    )
}

pub fn is_daemon_active() -> bool {
    is_daemon_active_at(&default_socket_path())
}

pub fn is_daemon_active_at(path: &Path) -> bool {
    matches!(send_command_at(path, "PING"), Ok((_, ref r)) if r == "PONG")
}

/// Single-roundtrip `APPLY` without a separate `PING` pre-check.
/// Returns `Err` (`NotFound`/`ConnectionRefused`) when the daemon is not running.
pub fn try_notify_apply() -> io::Result<()> {
    try_notify_apply_at(&default_socket_path())
}

/// Single-roundtrip `APPLY` at `path` without a separate `PING` pre-check.
pub fn try_notify_apply_at(path: &Path) -> io::Result<()> {
    let (_, reply) = send_command_at(path, "APPLY")?;
    expect_ok(&reply)
}

pub fn notify_apply() -> io::Result<()> {
    try_notify_apply()
}

pub fn notify_apply_at(path: &Path) -> io::Result<()> {
    try_notify_apply_at(path)
}

/// Single-roundtrip `APPLY_FORCE` without a separate `PING` pre-check.
pub fn try_notify_apply_force() -> io::Result<()> {
    try_notify_apply_force_at(&default_socket_path())
}

/// Single-roundtrip `APPLY_FORCE` at `path` without a separate `PING` pre-check.
pub fn try_notify_apply_force_at(path: &Path) -> io::Result<()> {
    let (_, reply) = send_command_at(path, "APPLY_FORCE")?;
    expect_ok(&reply)
}

pub fn notify_apply_force() -> io::Result<()> {
    try_notify_apply_force()
}

pub fn notify_apply_force_at(path: &Path) -> io::Result<()> {
    try_notify_apply_force_at(path)
}

/// Single-roundtrip `APPLY_TRANSIENT` without a separate `PING` pre-check.
pub fn try_notify_apply_transient(settings: &Settings) -> io::Result<()> {
    try_notify_apply_transient_at(&default_socket_path(), settings)
}

/// Single-roundtrip `APPLY_TRANSIENT` at `path` without a separate `PING` pre-check.
pub fn try_notify_apply_transient_at(path: &Path, settings: &Settings) -> io::Result<()> {
    let mut clean = settings.clone();
    clean.sanitize();
    let json = serde_json::to_string(&clean)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let line = format!("APPLY_TRANSIENT {}", json);
    let (_, reply) = send_command_at(path, &line)?;
    expect_ok(&reply)
}

pub fn notify_apply_transient(settings: &Settings) -> io::Result<()> {
    try_notify_apply_transient(settings)
}

pub fn notify_apply_transient_at(path: &Path, settings: &Settings) -> io::Result<()> {
    try_notify_apply_transient_at(path, settings)
}

pub fn hold_pause() -> io::Result<PauseGuard> {
    hold_pause_at(&default_socket_path())
}

pub fn hold_pause_at(path: &Path) -> io::Result<PauseGuard> {
    let (stream, reply) = send_command_at(path, "HOLD_PAUSE")?;
    expect_ok(&reply)?;
    Ok(PauseGuard { _stream: stream })
}

pub fn notify_rescan() -> io::Result<()> {
    notify_rescan_at(&default_socket_path())
}

pub fn notify_rescan_at(path: &Path) -> io::Result<()> {
    let (_, reply) = send_command_at(path, "RESCAN")?;
    expect_ok(&reply)
}

pub fn get_status() -> io::Result<String> {
    get_status_at(&default_socket_path())
}

pub fn get_status_at(path: &Path) -> io::Result<String> {
    let (_, reply) = send_command_at(path, "GET_STATUS")?;
    if let Some(msg) = reply.strip_prefix("ERR ") {
        Err(io::Error::other(msg.to_string()))
    } else {
        Ok(reply)
    }
}

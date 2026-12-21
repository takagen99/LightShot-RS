//! Single instance: the resident tray app listens on a per-user local channel, and a second
//! launch (`lightshot --capture` from a shortcut, or a plain relaunch) sends it one command
//! and exits. Linux uses a Unix socket, Windows a named pipe.

use std::io::Write;

/// Sends `command` to a running instance. Returns false when none is listening.
pub fn send(command: &str) -> bool {
    imp::send(command)
}

/// Starts listening in a background thread; `on_command` gets each received command.
/// Fails when another instance already listens.
pub fn serve(on_command: impl Fn(String) + Send + 'static) -> Result<(), String> {
    imp::serve(Box::new(on_command))
}

#[cfg(unix)]
mod imp {
    use super::Write;
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    fn socket_path() -> PathBuf {
        match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir()) {
            Some(dir) => dir.join("lightshot.sock"),
            None => {
                let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
                std::env::temp_dir().join(format!("lightshot-{user}.sock"))
            }
        }
    }

    pub fn send(command: &str) -> bool {
        UnixStream::connect(socket_path())
            .and_then(|mut s| s.write_all(command.as_bytes()))
            .is_ok()
    }

    pub fn serve(on_command: Box<dyn Fn(String) + Send>) -> Result<(), String> {
        let path = socket_path();
        if UnixStream::connect(&path).is_ok() {
            return Err("Lightshot is already running".into());
        }
        // Nobody answers, so the file is left over from a crash.
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut text = String::new();
                if std::io::Read::by_ref(&mut stream).take(256).read_to_string(&mut text).is_ok() {
                    on_command(text.trim().to_string());
                }
            }
        });
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use super::Write;
    use std::time::Duration;
    // The listener's pipe handle is never closed: it lives until the process exits.
    use windows_sys::Win32::Foundation::{
        ERROR_PIPE_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, ReadFile,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    const ERROR_PIPE_BUSY: i32 = 231;

    fn pipe_name() -> String {
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
        let user: String = user.chars().filter(|c| c.is_alphanumeric()).collect();
        format!(r"\\.\pipe\lightshot-rs-{user}")
    }

    pub fn send(command: &str) -> bool {
        // The server serves one client at a time; a client that arrives mid-read sees "busy".
        for _ in 0..20 {
            match std::fs::OpenOptions::new().write(true).open(pipe_name()) {
                Ok(mut pipe) => return pipe.write_all(command.as_bytes()).is_ok(),
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => return false,
            }
        }
        false
    }

    /// A pipe handle moved to the listener thread.
    struct Pipe(HANDLE);
    // SAFETY: a pipe handle may be used from any thread; only the listener thread uses it.
    unsafe impl Send for Pipe {}

    pub fn serve(on_command: Box<dyn Fn(String) + Send>) -> Result<(), String> {
        let name: Vec<u16> = pipe_name().encode_utf16().chain(Some(0)).collect();
        // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the call; a null
        // security descriptor gives the default DACL (only this user may write).
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                512,
                0,
                std::ptr::null(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err("Lightshot is already running".into());
        }
        let pipe = Pipe(handle);
        std::thread::spawn(move || {
            let pipe = pipe;
            loop {
                let mut text = Vec::new();
                // SAFETY: the handle stays open for the thread's life; ReadFile writes at most
                // buf.len() bytes into `buf` and reports how many in `read`.
                unsafe {
                    let connected = ConnectNamedPipe(pipe.0, std::ptr::null_mut()) != 0
                        || GetLastError() == ERROR_PIPE_CONNECTED;
                    if connected {
                        let mut buf = [0u8; 256];
                        loop {
                            let mut read = 0u32;
                            let ok = ReadFile(
                                pipe.0,
                                buf.as_mut_ptr(),
                                buf.len() as u32,
                                &mut read,
                                std::ptr::null_mut(),
                            );
                            if ok == 0 || read == 0 || text.len() > 256 {
                                break;
                            }
                            text.extend_from_slice(&buf[..read as usize]);
                        }
                    }
                    DisconnectNamedPipe(pipe.0);
                }
                if !text.is_empty() {
                    on_command(String::from_utf8_lossy(&text).trim().to_string());
                }
            }
        });
        Ok(())
    }
}

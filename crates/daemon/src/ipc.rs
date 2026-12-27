use std::ffi::CString;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::Duration;

use nitro_fan_core::{Request, Response};

pub fn bind_socket(socket_path: &Path) -> io::Result<UnixListener> {
    if let Some(parent) = socket_path.parent() {
        fs::create_dir_all(parent)?;
    }
    if socket_path.exists() {
        let _ = fs::remove_file(socket_path);
    }

    let listener = UnixListener::bind(socket_path)?;
    listener.set_nonblocking(true)?;

    set_socket_permissions(socket_path);
    Ok(listener)
}

fn set_socket_permissions(socket_path: &Path) {
    let Ok(c_path) = CString::new(socket_path.as_os_str().as_bytes()) else {
        return;
    };

    unsafe {
        if libc::geteuid() == 0 {
            if let Ok(group_name) = CString::new("wheel") {
                let grp = libc::getgrnam(group_name.as_ptr());
                if !grp.is_null() {
                    let gid = (*grp).gr_gid;
                    let _ = libc::chown(c_path.as_ptr(), 0, gid);
                }
            }
        }
        let _ = libc::chmod(c_path.as_ptr(), 0o660);
    }
}

pub fn handle_client<F>(stream: UnixStream, mut handler: F)
where
    F: FnMut(Request) -> Response,
{
    let timeout = Duration::from_millis(500);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let _ = stream.set_nonblocking(false);

    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_stream);
    let mut writer = stream;
    let mut line = String::new();

    if reader.read_line(&mut line).ok().unwrap_or(0) == 0 {
        return;
    }

    let resp = match serde_json::from_str::<Request>(line.trim()) {
        Ok(req) => handler(req),
        Err(e) => Response::Error {
            message: format!("invalid request: {e}"),
        },
    };

    if let Ok(mut bytes) = serde_json::to_vec(&resp) {
        bytes.push(b'\n');
        let _ = writer.write_all(&bytes);
        let _ = writer.flush();
    }
}

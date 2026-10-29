//! C ABI for the iOS shell (`ios/main.m`). `app` runs the full client on a Metal layer; the
//! functions below are the step-1 console API (status ping, and a session whose log lines can
//! be polled), kept for debugging. Header: `ios/mcclient.h`.
//!
//! All strings crossing the boundary are NUL-terminated UTF-8. Every function is safe to call
//! from any thread; a session handle must be freed exactly once with `mcc_session_free`.

pub mod app;

use mc_client::{query_status, Account, Event, Session, SessionConfig};
use mc_platform::{Level, Platform};
use std::collections::VecDeque;
use std::ffi::{c_char, CStr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Collects log lines for the shell to poll.
struct QueuePlatform {
    lines: Mutex<VecDeque<String>>,
}

impl QueuePlatform {
    fn push(&self, s: String) {
        let mut q = self.lines.lock().unwrap();
        if q.len() >= 2000 {
            q.pop_front();
        }
        q.push_back(s);
    }
}

impl Platform for QueuePlatform {
    fn log(&self, level: Level, msg: &str) {
        if level <= Level::Info {
            self.push(format!("{level}: {msg}"));
        }
    }
}

pub struct McSession {
    session: Mutex<Session>,
    platform: Arc<QueuePlatform>,
    ended: Mutex<bool>,
}

unsafe fn cstr<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        None
    } else {
        CStr::from_ptr(p).to_str().ok()
    }
}

/// Copy `s` into `buf` (truncating on a char boundary), NUL-terminate, return bytes written.
unsafe fn write_out(s: &str, buf: *mut c_char, cap: usize) -> i32 {
    if buf.is_null() || cap == 0 {
        return 0;
    }
    let mut n = s.len().min(cap - 1);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf as *mut u8, n);
    *buf.add(n) = 0;
    n as i32
}

/// Server list ping. Writes a human-readable summary (or error) into `buf`.
/// Returns 0 on success, -1 on failure.
///
/// # Safety
/// `host` must be a valid C string; `buf` must point to `cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn mcc_status(
    host: *const c_char,
    port: u16,
    buf: *mut c_char,
    cap: usize,
) -> i32 {
    let Some(host) = cstr(host) else { return -1 };
    match query_status(host, port, Duration::from_secs(5)) {
        Ok(s) => {
            let txt = format!(
                "{} (protocol {}), {}/{} players, {:.0} ms\n{}",
                s.version_name,
                s.protocol,
                s.online,
                s.max,
                s.ping.as_secs_f64() * 1000.0,
                s.motd
            );
            write_out(&txt, buf, cap);
            0
        }
        Err(e) => {
            write_out(&e.to_string(), buf, cap);
            -1
        }
    }
}

/// Start an offline-mode session. Returns NULL if arguments are invalid.
///
/// # Safety
/// `host` and `name` must be valid C strings.
#[no_mangle]
pub unsafe extern "C" fn mcc_session_start(
    host: *const c_char,
    port: u16,
    name: *const c_char,
) -> *mut McSession {
    let (Some(host), Some(name)) = (cstr(host), cstr(name)) else {
        return std::ptr::null_mut();
    };
    let platform = Arc::new(QueuePlatform {
        lines: Mutex::new(VecDeque::new()),
    });
    if let Err(e) = mc_client::auth::validate_username(name) {
        platform.push(format!("ERROR: {e}"));
    }
    let cfg = SessionConfig::new(host, port, Account::offline(name));
    let session = Session::start(cfg, platform.clone());
    Box::into_raw(Box::new(McSession {
        session: Mutex::new(session),
        platform,
        ended: Mutex::new(false),
    }))
}

/// Pop the next log line into `buf`. Returns its length, 0 if none is pending,
/// or -1 if the session has ended and all lines were drained.
///
/// # Safety
/// `s` must come from `mcc_session_start`; `buf` must point to `cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn mcc_session_poll(s: *mut McSession, buf: *mut c_char, cap: usize) -> i32 {
    let Some(s) = s.as_ref() else { return -1 };
    // Turn session events into lines; most are already logged by the client core.
    {
        let session = s.session.lock().unwrap();
        while let Some(ev) = session.try_event() {
            match ev {
                Event::Disconnected { reason } => {
                    s.platform.push(format!("Disconnected: {reason}"));
                    *s.ended.lock().unwrap() = true;
                }
                Event::Health { health, .. } if health <= 0.0 => {
                    let _ = session.respawn();
                }
                _ => {}
            }
        }
    }
    let line = s.platform.lines.lock().unwrap().pop_front();
    match line {
        Some(l) => write_out(&l, buf, cap).max(1),
        None if *s.ended.lock().unwrap() => -1,
        None => 0,
    }
}

/// Disconnect (if still connected) and free the session.
///
/// # Safety
/// `s` must come from `mcc_session_start` and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn mcc_session_free(s: *mut McSession) {
    if !s.is_null() {
        let b = Box::from_raw(s);
        b.session.lock().unwrap().stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_to_closed_port_fails_cleanly() {
        let host = c"127.0.0.1";
        let mut buf = [0 as c_char; 256];
        // Port 1 is essentially never listening.
        assert_eq!(
            unsafe { mcc_status(host.as_ptr(), 1, buf.as_mut_ptr(), buf.len()) },
            -1
        );
        let msg = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap();
        assert!(!msg.is_empty());
    }

    #[test]
    fn write_out_truncates_on_char_boundary() {
        let mut buf = [0 as c_char; 4];
        let n = unsafe { write_out("aé€", buf.as_mut_ptr(), buf.len()) };
        assert_eq!(n, 3);
        assert_eq!(
            unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap(),
            "aé"
        );
    }
}

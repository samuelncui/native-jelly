//! Restarting the app IN PLACE: `execve` of this program's own image at the very end of a clean
//! shutdown (`tv::home::restart_if_requested`, the port's `exec_self`).
//!
//! **Why in place.** The application manager (SAM) tracks the app by its process. Launching our own
//! id while we run only brings us to the front, and a process that exits and asks to be launched
//! again races SAM's own bookkeeping (after a hard kill it keeps a stale "running" state, and the
//! next launch is a no-op until the app is closed). `execve` keeps the pid, so SAM never sees the
//! app leave: the same process simply boots again, with the new language read at its start.
//!
//! **What the new image starts with.** The argument vector the process was launched with
//! (`/proc/self/cmdline`, so SAM's launch parameters survive) and the environment it was launched
//! with (`/proc/self/environ`, the block the kernel handed the original image — not the live one,
//! which boot code has since changed with `setenv`), plus [`RESTARTED_ENV`] set to this pid so the
//! new boot can say it is a restart. Reading both from `/proc` keeps the C shim's `nj_run`
//! signature, which the simulator also calls, unchanged.
//!
//! **Descriptors.** Libraries below us (SDL, LS2, curl, the firmware) open descriptors without
//! `O_CLOEXEC`; an inherited bus or media socket would keep the old connection alive under the new
//! process. So every descriptor above 2 is marked close-on-exec first. The three standard ones are
//! kept open, stderr included although `main.c` marked it close-on-exec: a closed fd 2 would be
//! the lowest free number when the new `main` opens its event log, and its own `dup2` onto stderr
//! would then close that log under it.
//!
//! Threads end at `execve` as they do at `_exit`; signal handlers return to their defaults. The
//! calling thread's signal mask is inherited, so it is cleared first: a blocked SIGTERM would keep
//! SAM from closing the new process.
use std::ffi::{CStr, CString};
use std::io;

use crate::tv::home::RESTARTED_ENV;

/// The program to exec: the kernel's link to our own image, which stays valid even when the
/// installed file was replaced since launch.
const SELF_EXE: &CStr = c"/proc/self/exe";

/// The port's `exec_self`: replace the process. Returns only on failure, with the reason.
pub fn exec_self() -> String {
    exec_with(|path, argv, envp| {
        let argv = pointers(argv);
        let envp = pointers(envp);
        // SAFETY: `path`, and every element of the two NULL-terminated arrays, point at
        // NUL-terminated strings owned by the caller for the duration of the call.
        unsafe { libc::execve(path.as_ptr(), argv.as_ptr(), envp.as_ptr()) };
        io::Error::last_os_error()
    })
}

/// Everything [`exec_self`] does around the `execve` itself, which `exec` performs; a test passes
/// one that fails instead of replacing the test runner.
fn exec_with(exec: impl FnOnce(&CStr, &[CString], &[CString]) -> io::Error) -> String {
    let argv = match read_list("/proc/self/cmdline") {
        Ok(argv) if !argv.is_empty() => argv,
        Ok(_) => return "empty /proc/self/cmdline".into(),
        Err(e) => return format!("/proc/self/cmdline: {e}"),
    };
    let env = match read_list("/proc/self/environ") {
        Ok(env) => restarted_env(env, std::process::id()),
        Err(e) => return format!("/proc/self/environ: {e}"),
    };
    let shown = std::fs::read_link(SELF_EXE.to_str().unwrap_or_default())
        .map_or_else(|_| "/proc/self/exe".to_string(), |p| p.display().to_string());
    nj_base::eventlog::log(&format!("restart: exec {shown} pid={}", std::process::id()));
    nj_base::process::flush_outputs();
    if let Err(e) = cloexec_above_stdio() {
        return format!("marking descriptors close-on-exec: {e}");
    }
    clear_signal_mask();
    let err = exec(SELF_EXE, &argv, &env);
    format!("execve: {err}")
}

/// A `/proc` NUL-separated list (`cmdline`, `environ`), one C string per entry.
fn read_list(path: &str) -> io::Result<Vec<CString>> {
    Ok(split_nul(&std::fs::read(path)?))
}

/// Every entry, empty ones included (an empty argument still counts towards `argc`, which
/// `main.c` branches on); only the piece after the final NUL terminator is not an entry.
fn split_nul(bytes: &[u8]) -> Vec<CString> {
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    if bytes.is_empty() {
        return Vec::new();
    }
    bytes.split(|&b| b == 0).filter_map(|s| CString::new(s).ok()).collect()
}

/// `env` with [`RESTARTED_ENV`] set to `pid`, replacing an earlier restart's value.
fn restarted_env(mut env: Vec<CString>, pid: u32) -> Vec<CString> {
    let prefix = format!("{RESTARTED_ENV}=");
    env.retain(|e| !e.as_bytes().starts_with(prefix.as_bytes()));
    if let Ok(marker) = CString::new(format!("{prefix}{pid}")) {
        env.push(marker);
    }
    env
}

/// The NULL-terminated pointer array `execve` takes, borrowing `list`.
fn pointers(list: &[CString]) -> Vec<*const libc::c_char> {
    list.iter().map(|s| s.as_ptr()).chain(std::iter::once(std::ptr::null())).collect()
}

/// Mark every open descriptor above 2 close-on-exec, and clear the flag on 0..=2.
fn cloexec_above_stdio() -> io::Result<()> {
    // Collect first: the directory handle is itself one of the descriptors being listed.
    let fds: Vec<i32> = std::fs::read_dir("/proc/self/fd")?
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    for fd in fds {
        // SAFETY: F_GETFD/F_SETFD only read and set this descriptor's flags; a descriptor that
        // closed since the listing (the directory's own) answers EBADF and is skipped.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags < 0 {
                continue;
            }
            let want = if fd > 2 { flags | libc::FD_CLOEXEC } else { flags & !libc::FD_CLOEXEC };
            if want != flags && libc::fcntl(fd, libc::F_SETFD, want) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

fn clear_signal_mask() {
    // SAFETY: an empty set initialised by `sigemptyset`, applied to the calling thread only.
    unsafe {
        let mut none: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::os::fd::AsRawFd;

    #[cfg(target_os = "linux")]
    fn cloexec(fd: i32) -> bool {
        unsafe { libc::fcntl(fd, libc::F_GETFD) & libc::FD_CLOEXEC != 0 }
    }

    // `/proc` exists only on Linux; the macOS host suite skips the two tests that read it.
    #[cfg(target_os = "linux")]
    #[test]
    fn descriptors_above_stdio_close_on_exec_and_stdio_stays_open() {
        let file = std::fs::File::open("/proc/self/cmdline").unwrap();
        let fd = file.as_raw_fd();
        unsafe { libc::fcntl(fd, libc::F_SETFD, 0) };
        assert!(!cloexec(fd));
        cloexec_above_stdio().unwrap();
        assert!(cloexec(fd), "fd {fd} would leak into the new image");
        for std in 0..=2 {
            let flags = unsafe { libc::fcntl(std, libc::F_GETFD) };
            assert!(flags < 0 || flags & libc::FD_CLOEXEC == 0, "fd {std} would close at exec");
        }
    }

    #[test]
    fn an_empty_argument_survives_so_argc_is_unchanged() {
        let argv = split_nul(b"/bin/app\0\0{}\0");
        let argv: Vec<&[u8]> = argv.iter().map(|a| a.as_bytes()).collect();
        assert_eq!(argv, [&b"/bin/app"[..], b"", b"{}"]);
        assert!(split_nul(b"").is_empty());
    }

    #[test]
    fn the_new_environment_carries_one_restart_marker() {
        let env = split_nul(b"HOME=/a\0NJ_RESTARTED=7\0LANG=C\0");
        let env = restarted_env(env, 42);
        let env: Vec<&str> = env.iter().map(|e| e.to_str().unwrap()).collect();
        assert_eq!(env, ["HOME=/a", "LANG=C", "NJ_RESTARTED=42"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_exec_returns_its_reason_after_handing_over_argv_and_environment() {
        let mut seen = None;
        let reason = exec_with(|path, argv, envp| {
            seen = Some((path.to_owned(), argv.len(), envp.iter().any(|e| e.as_bytes().starts_with(b"NJ_RESTARTED="))));
            io::Error::from_raw_os_error(libc::EACCES)
        });
        assert!(reason.starts_with("execve: "), "{reason}");
        let (path, argc, marked) = seen.expect("exec was called");
        assert_eq!(path.as_c_str(), SELF_EXE);
        assert!(argc >= 1);
        assert!(marked);
    }
}

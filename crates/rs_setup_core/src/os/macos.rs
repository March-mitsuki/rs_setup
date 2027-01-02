//! macOS only.
//!
//! An `.app` is swapped for the new one in a single step where the disk can do
//! that, which APFS can.
//!
//! macOS may stop an installer from changing an app signed by another developer
//! and ask the user to allow it under "App Management". Until then, the
//! directory is reported as [`Blocked`](crate::Blocked).

use std::ffi::{OsStr, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use std::{io, process, thread};

use super::Installation;
use crate::system::SystemItem;
use crate::{Definition, Error, Locations, Result};

/// `/Applications`, or the user's own if that is not writable.
pub(crate) fn applications(home: &Path) -> PathBuf {
    let shared = c"/Applications";
    // SAFETY: a valid C string.
    if unsafe { libc::access(shared.as_ptr(), libc::W_OK) } == 0 {
        "/Applications".into()
    } else {
        home.join("Applications")
    }
}

/// Checks what the `.app` itself has to declare.
pub(crate) fn check(definition: &Definition, app: &Path) -> Result<()> {
    let Some(first) = definition.url_schemes.first() else {
        return Ok(());
    };
    let info = plist::Value::from_file(app.join("Contents/Info.plist"));
    let info = info.map_err(|_| Error::UndeclaredUrlScheme(first.clone()))?;
    let dictionary = info.as_dictionary();
    let types = dictionary.and_then(|d| d.get("CFBundleURLTypes")?.as_array());
    let declared = types.into_iter().flatten().filter_map(|declared| {
        let schemes = declared.as_dictionary()?.get("CFBundleURLSchemes")?;
        schemes.as_array()
    });
    let declared: Vec<_> = declared.flatten().filter_map(|s| s.as_string()).collect();
    for scheme in &definition.url_schemes {
        if !declared.iter().any(|d| d.eq_ignore_ascii_case(scheme)) {
            return Err(Error::UndeclaredUrlScheme(scheme.clone()));
        }
    }
    Ok(())
}

/// Everything macOS needs is inside the `.app`.
pub(crate) fn system_items(_: &Installation<'_>, _: &Locations) -> Result<Vec<SystemItem>> {
    Ok(Vec::new())
}

/// Makes the app's URL schemes and document types work without opening it first.
pub(crate) fn notify(app: &Path) {
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: *const c_void,
            path: *const u8,
            length: isize,
            is_directory: u8,
        ) -> *const c_void;
        fn CFRelease(object: *const c_void);
    }
    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSRegisterURL(url: *const c_void, update: u8) -> i32;
    }

    let path = app.as_os_str().as_bytes();
    // SAFETY: `path` is valid for its length. The URL is released once, after
    // its last use. Failing only means that the system finds the app later.
    unsafe {
        let length = path.len() as isize;
        let url =
            CFURLCreateFromFileSystemRepresentation(std::ptr::null(), path.as_ptr(), length, 1);
        if !url.is_null() {
            LSRegisterURL(url, 1);
            CFRelease(url);
        }
    }
}

/// The names of the programs that were started from `dir`.
pub(crate) fn running_in(dir: &Path) -> Vec<String> {
    let Ok(dir) = dir.canonicalize() else {
        return Vec::new();
    };
    // SAFETY: a null buffer only asks for the number of processes.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    // Some more, for those that start in between.
    let mut pids: Vec<c_int> = vec![0; usize::try_from(count).unwrap_or(0) + 64];
    let size = size_of_val(&*pids) as c_int;
    // SAFETY: the buffer is as large as `size` says.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    pids.truncate(usize::try_from(count).unwrap_or(0));

    let mut names = Vec::new();
    let mut buffer = vec![0; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    for pid in pids {
        if pid == process::id() as c_int {
            continue;
        }
        // SAFETY: the buffer is as large as its length says.
        let length = unsafe {
            let size = buffer.len() as u32;
            libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), size)
        };
        let length = usize::try_from(length).unwrap_or(0);
        let path = Path::new(OsStr::from_bytes(&buffer[..length]));
        if let (true, Some(name)) = (path.starts_with(&dir), path.file_name()) {
            names.push(name.to_string_lossy().into_owned());
        }
    }
    names.sort();
    names.dedup();
    names
}

/// Open files do not get in the way on macOS, only permissions do.
pub(crate) fn users_of(dir: &Path) -> Vec<String> {
    running_in(dir)
}

/// Returns `false` if the process is still running after `timeout`.
pub(crate) fn wait_for_exit(pid: u32, timeout: Duration) -> io::Result<bool> {
    // Zero and negative numbers would mean process groups.
    let pid = c_int::try_from(pid).ok().filter(|pid| *pid > 0);
    let pid = pid.ok_or(io::ErrorKind::InvalidInput)?;
    let start = Instant::now();
    loop {
        // SAFETY: signal 0 only checks whether the process exists.
        let exists = unsafe { libc::kill(pid, 0) } == 0;
        if !exists && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return Ok(true);
        }
        if start.elapsed() >= timeout {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub(crate) fn launch(definition: &Definition, app: &Path) -> io::Result<()> {
    if !definition.is_app_bundle() {
        return super::launch_executable(definition, app);
    }
    let status = Command::new("/usr/bin/open").arg(app).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("open: {status}")))
    }
}

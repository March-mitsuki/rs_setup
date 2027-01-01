//! Windows only.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command, ExitStatus};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use std::{env, fs, io};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{
    ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, ERROR_SUCCESS,
    HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, IPersistFile,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
    WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SEE_MASK_NOASYNC,
    SEE_MASK_NOCLOSEPROCESS, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHELLEXECUTEINFOW,
    SHGetKnownFolderPath, ShellExecuteExW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{GUID, HRESULT, HSTRING, Interface, Owned, PCWSTR, PWSTR, w};
use windows_registry::{CURRENT_USER, Type};

use super::Installation;
use crate::system::{Content, Key, Place, SystemItem};
use crate::{Definition, Error, Locations, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shortcut {
    StartMenu,
    Desktop,
}

#[derive(Debug, Default)]
pub(crate) struct Settings {
    pub(crate) shortcuts: Vec<Shortcut>,
}

pub trait DefinitionExt {
    /// Adds a shortcut to the app's executable. The user can decline it, see
    /// [`Options::shortcuts`](crate::Options::shortcuts).
    fn shortcut(self, shortcut: Shortcut) -> Self;
}

impl DefinitionExt for Definition {
    fn shortcut(mut self, shortcut: Shortcut) -> Self {
        self.windows.shortcuts.push(shortcut);
        self
    }
}

/// Where the engine writes outside the directories in [`Locations`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    pub start_menu: PathBuf,
    pub desktop: PathBuf,
    /// A key below `HKEY_CURRENT_USER` that stands for `Software`.
    pub registry: String,
}

impl Places {
    pub fn current_user() -> Result<Self> {
        Ok(Self {
            start_menu: known_folder(&FOLDERID_Programs)?,
            desktop: known_folder(&FOLDERID_Desktop)?,
            registry: "Software".into(),
        })
    }
}

fn known_folder(id: &GUID) -> Result<PathBuf> {
    // SAFETY: on success the path is a valid string, freed once after its last use.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None);
        let path = path.map_err(|_| Error::NoHomeDirectory)?;
        let folder = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.as_ptr().cast()));
        Ok(folder.into())
    }
}

/// Runs a program as administrator and waits for it. An [`Action`] can use this
/// for what the current user may not do.
///
/// Windows asks the user first. If they refuse, the error is
/// [`PermissionDenied`](io::ErrorKind::PermissionDenied). The program's window,
/// if it has one, starts hidden.
///
/// [`Action`]: crate::Action
pub fn run_elevated<S: AsRef<OsStr>>(
    program: impl AsRef<OsStr>,
    args: impl IntoIterator<Item = S>,
) -> io::Result<ExitStatus> {
    let program = HSTRING::from(program.as_ref());
    let args = HSTRING::from(&*command_line(args));
    let _com = Com::init();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call. The process handle is ours to close.
    let process = unsafe {
        ShellExecuteExW(&mut info).map_err(|error| {
            if error.code() == ERROR_CANCELLED.to_hresult() {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "the user did not allow it to run as administrator",
                )
            } else {
                error.into()
            }
        })?;
        Owned::new(info.hProcess)
    };
    let mut code = 0;
    // SAFETY: the handle is open.
    unsafe {
        if WaitForSingleObject(*process, INFINITE) != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        GetExitCodeProcess(*process, &mut code)?;
    }
    Ok(ExitStatus::from_raw(code))
}

/// Quotes arguments the way programs split them again. Like the standard
/// library, leaves alone what needs no quotes: `cmd` does not understand `"/c"`.
fn command_line<S: AsRef<OsStr>>(args: impl IntoIterator<Item = S>) -> OsString {
    let [quote, backslash] = [u16::from(b'"'), u16::from(b'\\')];
    let mut line = Vec::new();
    for arg in args {
        if !line.is_empty() {
            line.push(u16::from(b' '));
        }
        let arg = arg.as_ref();
        let quoted = arg.is_empty() || arg.encode_wide().any(|unit| unit == 0x20 || unit == 0x09);
        if quoted {
            line.push(quote);
        }
        let mut backslashes = 0;
        for unit in arg.encode_wide() {
            if unit == quote {
                // Backslashes before a quote count double, and it needs one itself.
                line.extend(std::iter::repeat_n(backslash, backslashes + 1));
            }
            backslashes = if unit == backslash {
                backslashes + 1
            } else {
                0
            };
            line.push(unit);
        }
        if quoted {
            line.extend(std::iter::repeat_n(backslash, backslashes));
            line.push(quote);
        }
    }
    OsString::from_wide(&line)
}

/// COM on the current thread, for as long as this lives.
struct Com(bool);

impl Com {
    fn init() -> Self {
        // SAFETY: undone in `drop`, but only if this call was the one that did it.
        // It fails if the thread already uses COM differently, which works too.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the call in `init`.
            unsafe { CoUninitialize() };
        }
    }
}

pub(crate) fn check(_: &Definition, _: &Path) -> Result<()> {
    Ok(())
}

/// The shortcuts that will be created, and those that will not be.
pub(crate) fn shortcuts(installation: &Installation<'_>) -> (Vec<Shortcut>, Vec<Shortcut>) {
    let declined = installation.previous.map(|p| &*p.declined_shortcuts);
    let wanted = |shortcut: &Shortcut| match &installation.options.shortcuts {
        Some(wanted) => wanted.contains(shortcut),
        None => !declined.unwrap_or_default().contains(shortcut),
    };
    let all = installation.definition.windows.shortcuts.iter().copied();
    all.partition(wanted)
}

pub(crate) fn system_items(
    installation: &Installation<'_>,
    locations: &Locations,
) -> Result<Vec<SystemItem>> {
    let Some(places) = &locations.places else {
        return Ok(Vec::new());
    };
    let definition = installation.definition;
    let executable = definition.executable.as_ref();
    let executable = executable.map(|path| path.under(installation.install_dir));
    let mut items = Vec::new();

    if let Some(executable) = &executable {
        for shortcut in shortcuts(installation).0 {
            let dir = match shortcut {
                Shortcut::StartMenu => &places.start_menu,
                Shortcut::Desktop => &places.desktop,
            };
            // Not `with_extension`, which would cut off part of "App 1.0".
            let path = dir.join(format!("{}.lnk", definition.name));
            let content = link_to(executable).map_err(Error::io(&path))?;
            items.push(SystemItem {
                place: Place::File(path),
                content: Content::File(content),
            });
        }
        for scheme in &definition.url_schemes {
            items.push(SystemItem {
                place: Place::RegistryKey(format!(r"{}\Classes\{scheme}", places.registry)),
                content: Content::RegistryKey(url_scheme(&definition.name, executable)),
            });
        }
    }
    // Without an uninstaller, the entry would offer something that cannot work.
    if let Some(uninstaller) = installation.uninstaller {
        let uninstall = r"Microsoft\Windows\CurrentVersion\Uninstall";
        let key = format!(r"{}\{uninstall}\{}", places.registry, definition.id);
        let entry = installed_apps_entry(installation, uninstaller, executable.as_deref());
        items.push(SystemItem {
            place: Place::RegistryKey(key),
            content: Content::RegistryKey(entry),
        });
    }
    Ok(items)
}

/// The contents of a shortcut file.
fn link_to(executable: &Path) -> io::Result<Vec<u8>> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let unique = (process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
    let name = format!("rs_setup_{}_{}.lnk", unique.0, unique.1);
    let temporary = env::temp_dir().join(name);
    let _com = Com::init();
    // SAFETY: COM is initialized and the strings outlive the calls.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(executable))?;
        if let Some(dir) = executable.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir))?;
        }
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(&*temporary), true)?;
    }
    let content = fs::read(&temporary);
    let _ = fs::remove_file(&temporary);
    content
}

fn url_scheme(name: &str, executable: &Path) -> Key {
    let mut key = Key::default();
    key.set("", format!("URL:{name}"));
    key.set("URL Protocol", "");
    let icon = key.keys.entry("DefaultIcon".into()).or_default();
    icon.set("", format!("\"{}\",0", executable.display()));
    let shell = key.keys.entry("shell".into()).or_default();
    let open = shell.keys.entry("open".into()).or_default();
    let command = open.keys.entry("command".into()).or_default();
    command.set("", format!("\"{}\" \"%1\"", executable.display()));
    key
}

fn installed_apps_entry(
    installation: &Installation<'_>,
    uninstaller: &Path,
    executable: Option<&Path>,
) -> Key {
    let Installation {
        definition,
        manifest,
        install_dir,
        size,
        ..
    } = installation;
    let uninstall = format!("\"{}\"", uninstaller.display());
    let mut key = Key::default();
    key.set("DisplayName", &definition.name);
    key.set("DisplayVersion", manifest.version.to_string());
    if let Some(publisher) = &definition.publisher {
        key.set("Publisher", publisher);
    }
    if let Some(executable) = executable {
        key.set("DisplayIcon", format!("\"{}\",0", executable.display()));
    }
    key.set("InstallLocation", install_dir);
    key.set("QuietUninstallString", format!("{uninstall} --silent"));
    key.set("UninstallString", uninstall);
    let kilobytes = size.div_ceil(1024);
    key.set_number("EstimatedSize", kilobytes.try_into().unwrap_or(u32::MAX));
    key.set_number("NoModify", 1);
    key.set_number("NoRepair", 1);
    key
}

impl Key {
    fn set(&mut self, name: &str, value: impl AsRef<OsStr>) {
        let units = value.as_ref().encode_wide().chain([0]);
        let bytes = units.flat_map(u16::to_le_bytes).collect();
        self.values
            .insert(name.into(), (Type::String.into(), bytes));
    }

    fn set_number(&mut self, name: &str, value: u32) {
        let bytes = value.to_le_bytes().into();
        self.values.insert(name.into(), (Type::U32.into(), bytes));
    }
}

/// Returns `None` if there is no such key below `HKEY_CURRENT_USER`.
pub(crate) fn read_key(path: &str) -> io::Result<Option<Key>> {
    fn read(key: &windows_registry::Key) -> windows::core::Result<Key> {
        let mut content = Key::default();
        for (name, value) in key.values()? {
            let value = (value.ty().into(), value.to_vec());
            content.values.insert(name, value);
        }
        for name in key.keys()? {
            let child = read(&key.open(&name)?)?;
            content.keys.insert(name, child);
        }
        Ok(content)
    }
    match CURRENT_USER.open(path) {
        Ok(key) => Ok(Some(read(&key)?)),
        Err(e) if e.code() == not_found() => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(crate) fn write_key(path: &str, content: &Key) -> io::Result<()> {
    fn write(key: &windows_registry::Key, content: &Key) -> windows::core::Result<()> {
        for (name, (ty, bytes)) in &content.values {
            key.set_bytes(name, Type::from(*ty), bytes)?;
        }
        for (name, child) in &content.keys {
            write(&key.create(name)?, child)?;
        }
        Ok(())
    }
    remove_key(path)?;
    Ok(write(&CURRENT_USER.create(path)?, content)?)
}

pub(crate) fn remove_key(path: &str) -> io::Result<()> {
    match CURRENT_USER.remove_tree(path) {
        Err(e) if e.code() != not_found() => Err(e.into()),
        _ => Ok(()),
    }
}

fn not_found() -> HRESULT {
    ERROR_FILE_NOT_FOUND.to_hresult()
}

/// Makes Explorer notice new shortcuts and URL schemes.
pub(crate) fn notify(_: &Path) {
    // SAFETY: this event takes no pointers.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// The names of the programs that were started from `dir`.
pub(crate) fn running_in(dir: &Path) -> Vec<String> {
    let Ok(dir) = dir.canonicalize() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for pid in process_ids().unwrap_or_default() {
        if pid == process::id() {
            continue;
        }
        let Some(path) = image_path(pid).and_then(|path| path.canonicalize().ok()) else {
            continue;
        };
        if let (true, Some(name)) = (path.starts_with(&dir), path.file_name()) {
            names.push(name.to_string_lossy().into_owned());
        }
    }
    names.sort();
    names.dedup();
    names
}

fn process_ids() -> windows::core::Result<Vec<u32>> {
    let mut pids = Vec::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: the snapshot is open and `entry` says how large it is.
    unsafe {
        let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut next = Process32FirstW(*snapshot, &mut entry);
        while next.is_ok() {
            pids.push(entry.th32ProcessID);
            next = Process32NextW(*snapshot, &mut entry);
        }
    }
    Ok(pids)
}

fn image_path(pid: u32) -> Option<PathBuf> {
    let mut buffer = vec![0; 32 * 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: the handle is open and the buffer is as large as `length` says.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let process: Owned<HANDLE> = Owned::new(process);
        let path = PWSTR(buffer.as_mut_ptr());
        QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, path, &mut length).ok()?;
    }
    Some(OsString::from_wide(&buffer[..length as usize]).into())
}

/// The names of the programs that have files in `dir` open. Programs that only
/// use a directory cannot be found this way.
pub(crate) fn users_of(dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    list_files(dir, &mut files);
    let mut names = restart_manager(&files).unwrap_or_default();
    names.extend(running_in(dir));
    names.sort();
    names.dedup();
    names
}

fn list_files(dir: &Path, files: &mut Vec<HSTRING>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => list_files(&entry.path(), files),
            Ok(_) => files.push(HSTRING::from(&*entry.path())),
            Err(_) => {}
        }
    }
}

fn restart_manager(files: &[HSTRING]) -> windows::core::Result<Vec<String>> {
    struct Session(u32);
    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY: the session is open until here.
            let _ = unsafe { RmEndSession(self.0) };
        }
    }

    let files: Vec<_> = files.iter().map(|file| PCWSTR(file.as_ptr())).collect();
    let mut key = [0; CCH_RM_SESSION_KEY as usize + 1];
    let mut session = 0;
    let mut programs: Vec<RM_PROCESS_INFO> = Vec::new();
    // SAFETY: `key` has the size the API asks for, the file names outlive the
    // call that reads them, and `count` never exceeds the length of `programs`.
    unsafe {
        RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())).ok()?;
        let session = Session(session);
        RmRegisterResources(session.0, Some(&files), None, None).ok()?;
        loop {
            let (mut needed, mut count, mut reasons) = (0, programs.len() as u32, 0);
            let list = Some(programs.as_mut_ptr());
            match RmGetList(session.0, &mut needed, &mut count, list, &mut reasons) {
                ERROR_SUCCESS => {
                    programs.truncate(count as usize);
                    break;
                }
                // More programs may have appeared since it counted them.
                ERROR_MORE_DATA => programs.resize_with(needed as usize + 4, Default::default),
                error => error.ok()?,
            }
        }
    }
    let name = |program: &RM_PROCESS_INFO| {
        let name = &program.strAppName;
        let end = name.iter().position(|unit| *unit == 0);
        String::from_utf16_lossy(&name[..end.unwrap_or(name.len())])
    };
    let others = programs
        .iter()
        .filter(|p| p.Process.dwProcessId != process::id());
    Ok(others.map(name).collect())
}

/// Returns `false` if the process is still running after `timeout`.
pub(crate) fn wait_for_exit(pid: u32, timeout: Duration) -> io::Result<bool> {
    let milliseconds = timeout.as_millis().try_into().unwrap_or(INFINITE - 1);
    // SAFETY: the handle is open while it is waited for.
    unsafe {
        let process = match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(process) => Owned::new(process),
            // There is no such process any more.
            Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(true),
            Err(e) => return Err(e.into()),
        };
        match WaitForSingleObject(*process, milliseconds) {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

pub(crate) fn launch(definition: &Definition, install_dir: &Path) -> io::Result<()> {
    let executable = definition.executable.as_ref();
    let executable = executable.ok_or(io::ErrorKind::Unsupported)?;
    let executable = executable.under(install_dir);
    // The same as in the shortcuts.
    let dir = executable.parent().unwrap_or(install_dir);
    Command::new(&executable).current_dir(dir).spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_survive_quoting() {
        let quoted = |args: &[&str]| command_line(args).into_string().unwrap();
        assert_eq!(quoted(&["a b", ""]), r#""a b" """#);
        assert_eq!(quoted(&["/c", r"C:\dir\"]), r"/c C:\dir\");
        assert_eq!(quoted(&[r"C:\a b\"]), r#""C:\a b\\""#);
        assert_eq!(quoted(&[r#"a\"b"#]), r#"a\\\"b"#);
    }
}

//! Makes sure that there is only one window, and brings links to it.
//!
//! On Windows a link starts the program again, with the link as its argument. That
//! second process hands the link to the first one and quits. macOS never starts an
//! app twice, and sends links to it as events.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};

use crate::Minor;

/// What the window should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// Only come to the front.
    Show,
    ShowVersion(Minor),
    /// There was a link, but not one that makes sense.
    ShowUnknown,
}

impl Request {
    /// `link` is what came with the start, which is nothing for a normal one.
    pub fn of(link: &str) -> Self {
        match Minor::from_link(link) {
            Some(minor) => Self::ShowVersion(minor),
            None if link.is_empty() => Self::Show,
            None => Self::ShowUnknown,
        }
    }
}

/// Sends requests to the window, even before it is there.
#[derive(Clone)]
pub struct Requests {
    sender: Sender<Request>,
    window: Arc<OnceLock<egui::Context>>,
}

impl Requests {
    pub fn new() -> (Self, Receiver<Request>) {
        let (sender, receiver) = channel();
        let window = Arc::default();
        (Self { sender, window }, receiver)
    }

    /// From now on, requests wake up this window.
    pub fn attach(&self, window: &egui::Context) {
        let _ = self.window.set(window.clone());
        window.request_repaint();
    }

    pub fn send(&self, request: Request) {
        let _ = self.sender.send(request);
        if let Some(window) = self.window.get() {
            use egui::ViewportCommand;
            window.send_viewport_cmd(ViewportCommand::Minimized(false));
            window.send_viewport_cmd(ViewportCommand::Focus);
            window.request_repaint();
        }
    }
}

/// Opens the window. Links that arrive while it is open go to `on_link`.
#[cfg(not(target_os = "macos"))]
pub fn run_window(
    title: &str,
    options: eframe::NativeOptions,
    on_link: impl Fn(&str) + 'static,
    create: eframe::AppCreator<'_>,
) -> eframe::Result {
    // `listen` does this.
    drop(on_link);
    eframe::run_native(title, options, create)
}

#[cfg(target_os = "macos")]
pub use macos::run_window;

#[cfg(windows)]
pub use windows::listen;

#[cfg(windows)]
mod windows {
    use std::fs::{File, OpenOptions};
    use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::path::Path;
    use std::thread;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
    use windows::core::HSTRING;

    /// Longer than any link that makes sense.
    const LONGEST: u64 = 1024;
    const PATIENCE: Duration = Duration::from_secs(5);

    /// Returns `true` if this is the first one for this directory. `on_link` then gets
    /// the links of all others, on another thread. Otherwise the first one has got
    /// `link`, and there is nothing left to do.
    pub fn listen(
        home: &Path,
        link: &str,
        on_link: impl Fn(&str) + Send + 'static,
    ) -> io::Result<bool> {
        let name = pipe_name(home);
        let start = Instant::now();
        loop {
            // The other one may be about to quit, so go on trying both.
            match create(&name) {
                Ok(pipe) => {
                    thread::spawn(move || serve(&pipe, &on_link));
                    return Ok(true);
                }
                Err(error) if error.kind() != ErrorKind::ResourceBusy => return Err(error),
                Err(_) => {}
            }
            match hand_over(&name, link) {
                Ok(()) => return Ok(false),
                Err(error) if start.elapsed() > PATIENCE => return Err(error),
                Err(_) => thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    /// Every user and every directory has its own.
    fn pipe_name(home: &Path) -> String {
        let home = home.to_string_lossy().to_lowercase().replace('\\', "/");
        let start = home.chars().count().saturating_sub(200);
        let home: String = home.chars().skip(start).collect();
        format!(r"\\.\pipe\rs_setup_python_manager/{home}")
    }

    /// Fails with `ResourceBusy` if there is one already. Only the same user and
    /// administrators can write to it.
    fn create(name: &str) -> io::Result<File> {
        // SAFETY: the name is a valid string, and there are no other pointers.
        let pipe = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(name),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                LONGEST as u32,
                LONGEST as u32,
                0,
                None,
            )
        };
        if pipe.is_invalid() {
            return Err(busy(io::Error::last_os_error()));
        }
        // SAFETY: it was just opened, and nothing else closes it.
        Ok(unsafe { File::from_raw_handle(pipe.0) })
    }

    /// Windows has several ways to say that somebody else has the pipe.
    fn busy(error: io::Error) -> io::Error {
        let code = error.raw_os_error().unwrap_or_default() as u32;
        match [ERROR_PIPE_BUSY.0, ERROR_ACCESS_DENIED.0].contains(&code) {
            true => ErrorKind::ResourceBusy.into(),
            false => error,
        }
    }

    fn serve(pipe: &File, on_link: &impl Fn(&str)) {
        let handle = HANDLE(pipe.as_raw_handle());
        loop {
            // SAFETY: `pipe` keeps the handle open.
            let connected = unsafe { ConnectNamedPipe(handle, None) };
            match connected {
                Ok(()) => {}
                Err(error) if error.code() == ERROR_PIPE_CONNECTED.to_hresult() => {}
                // Whoever it was is gone again.
                Err(_) => thread::sleep(Duration::from_millis(50)),
            }
            let mut link = String::new();
            let line = BufReader::new(pipe).take(LONGEST).read_line(&mut link);
            if line.is_ok() && link.ends_with('\n') {
                on_link(link.trim_end());
                // It waits for this, so that disconnecting loses nothing.
                let _ = (&*pipe).write_all(b"\n").and_then(|()| pipe.sync_all());
            }
            // SAFETY: as above.
            let _ = unsafe { DisconnectNamedPipe(handle) };
        }
    }

    fn hand_over(name: &str, link: &str) -> io::Result<()> {
        let mut pipe = OpenOptions::new()
            .read(true)
            .write(true)
            // Whoever is at the other end must not act as this user.
            .security_qos_flags(SECURITY_IDENTIFICATION.0)
            .open(name)
            .map_err(busy)?;
        let mut first = 0;
        // SAFETY: `pipe` keeps the handle open, and `first` is there for the call.
        unsafe {
            if GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut first).is_ok() {
                // Otherwise its window could only blink in the taskbar.
                let _ = AllowSetForegroundWindow(first);
            }
        }
        // Nothing after the first line, and nothing that is too long.
        let link: String = link.lines().next().unwrap_or_default().into();
        let link = if (link.len() as u64) < LONGEST - 1 {
            &*link
        } else {
            "?"
        };
        pipe.write_all(format!("{link}\n").as_bytes())?;
        pipe.read_exact(&mut [0])
    }

    #[cfg(test)]
    mod tests {
        use std::sync::mpsc::channel;

        use super::*;

        #[test]
        fn the_first_one_gets_the_links_of_the_others() {
            let home = tempfile::tempdir().unwrap();
            let (sender, links) = channel();
            let on_link = move |link: &str| sender.send(link.to_owned()).unwrap();
            assert!(listen(home.path(), "", on_link).unwrap());
            let long = "x".repeat(5000);
            let sent = ["rs-setup-python://version/3.14", "", "two\nlines", &long];
            for link in sent {
                let other = listen(home.path(), link, |_| panic!("not the first"));
                assert!(!other.unwrap());
            }
            let received: Vec<_> = links.try_iter().collect();
            assert_eq!(received, [sent[0], "", "two", "?"]);

            // Somebody who says nothing does not stop it.
            drop(File::open(pipe_name(home.path())));
            let others: Vec<_> = (0..8)
                .map(|n| {
                    let home = home.path().to_owned();
                    thread::spawn(move || listen(&home, &n.to_string(), |_| {}).unwrap())
                })
                .collect();
            for other in others {
                assert!(!other.join().unwrap());
            }
            let mut received: Vec<_> = links.try_iter().collect();
            received.sort();
            assert_eq!(received, ["0", "1", "2", "3", "4", "5", "6", "7"]);

            // Another directory has nothing to do with it.
            let other = tempfile::tempdir().unwrap();
            assert!(listen(other.path(), "", |_| {}).unwrap());
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_app_kit::{NSApplication, NSApplicationDelegate};
    use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSURL};
    use winit::event_loop::EventLoop;

    type OnLink = Box<dyn Fn(&str)>;

    define_class!(
        // SAFETY: NSObject can be subclassed freely, and this does not implement Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = OnLink]
        struct Delegate;

        // SAFETY: it has no conditions of its own.
        unsafe impl NSObjectProtocol for Delegate {}

        // SAFETY: the signature is the one of the protocol.
        unsafe impl NSApplicationDelegate for Delegate {
            #[unsafe(method(application:openURLs:))]
            fn open_urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
                for url in urls {
                    if let Some(link) = url.absoluteString() {
                        (self.ivars())(&link.to_string());
                    }
                }
            }
        }
    );

    /// eframe has no way to get links, but lets us own the event loop. winit leaves
    /// the delegate to the app.
    pub fn run_window(
        title: &str,
        options: eframe::NativeOptions,
        on_link: impl Fn(&str) + 'static,
        create: eframe::AppCreator<'_>,
    ) -> eframe::Result {
        let event_loop = EventLoop::<eframe::UserEvent>::with_user_event().build()?;
        let thread = MainThreadMarker::new().expect("windows are opened on the main thread");
        let delegate = Delegate::alloc(thread).set_ivars(Box::new(on_link) as OnLink);
        // SAFETY: this is how every NSObject is initialized.
        let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
        // The link the app was started with arrives as soon as the loop runs, so this
        // has to come first. It only keeps a weak reference.
        let app = NSApplication::sharedApplication(thread);
        app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let mut window = eframe::create_native(title, options, create, &event_loop);
        event_loop.run_app(&mut window)?;
        Ok(())
    }
}

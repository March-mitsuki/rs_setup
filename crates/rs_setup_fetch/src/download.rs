use std::collections::VecDeque;
use std::io::{self, Read};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rs_setup_core::{
    Blocked, Decision, Download, Error, Event, Fetch, Fetcher, Observer, Request, RequestSource,
    Result,
};

use crate::{BoxError, Client, Response};

const CONNECTIONS: usize = 4;
const BUFFER: usize = 64 * 1024;
/// How often to look whether the user cancelled.
const TICK: Duration = Duration::from_millis(50);

/// Downloads over several connections, and tries again when one breaks.
#[derive(Clone, Debug)]
pub struct Downloader {
    base: String,
    client: Arc<dyn Client>,
    connections: usize,
    retries: u32,
    first_wait: Duration,
    timeout: Duration,
}

/// Why a download failed. It is the source of [`Error::Download`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Problem {
    #[error("the server answered with status {0}")]
    Status(u16),
    #[error("the server does not support downloading parts of a file (HTTP Range)")]
    NoRange,
    #[error("the server sent another part of the file than the one asked for")]
    WrongRange,
    #[error("the server did not send anything for too long")]
    TimedOut,
    #[error("the connection broke: {0}")]
    Connection(#[source] BoxError),
}

/// What [`Downloader::start_of`] got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    /// Shorter than asked for only if this is the whole file.
    pub contents: Vec<u8>,
    /// Of the whole file, or `None` if the server did not say.
    pub size: Option<u64>,
}

/// A problem, and whether trying again could help.
struct Failure {
    error: Error,
    temporary: bool,
}

impl Downloader {
    /// `base` is the URL of the directory with the uploaded files.
    #[cfg(feature = "http")]
    pub fn new(base: impl Into<String>) -> Self {
        Self::with_client(base, crate::client::Http::new(CONNECTIONS))
    }

    pub fn with_client(base: impl Into<String>, client: impl Client + 'static) -> Self {
        Self {
            base: base.into(),
            client: Arc::new(client),
            connections: CONNECTIONS,
            retries: 5,
            first_wait: Duration::from_secs(1),
            timeout: Duration::from_secs(30),
        }
    }

    /// How many requests are sent at the same time. The default is 4.
    pub fn connections(mut self, connections: usize) -> Self {
        self.connections = connections.max(1);
        self
    }

    /// How often to try again before giving up, 5 times by default. It starts
    /// over whenever something has arrived.
    pub fn retries(mut self, retries: u32) -> Self {
        self.retries = retries;
        self
    }

    /// How long to wait before trying again, 1 second by default. It doubles
    /// every time.
    pub fn first_wait(mut self, wait: Duration) -> Self {
        self.first_wait = wait;
        self
    }

    /// How long a server may send nothing, 30 seconds by default.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Downloads files to places of your own. If it is stopped, the next call
    /// goes on where this one was.
    pub fn download(
        &self,
        files: impl IntoIterator<Item = (Download, PathBuf)>,
        observer: &mut dyn Observer,
    ) -> Result<()> {
        self.fetch(Fetch::files(files, observer)?, observer)
    }

    /// Reads up to `limit` bytes from the start of a file into memory. Nothing
    /// says whether they are right, so the contents have to be checked in another
    /// way, such as by their signature.
    pub fn start_of(&self, url: &str, limit: u64, observer: &mut dyn Observer) -> Result<Start> {
        let mut failures = 0;
        loop {
            let problem = match self.try_start_of(url, limit, observer) {
                Ok(start) => return Ok(start),
                Err(Stop::Cancelled) => return Err(Error::Cancelled),
                Err(Stop::Failed(problem)) => problem,
            };
            let temporary = match problem {
                Problem::Status(status) => is_temporary(status),
                Problem::TimedOut | Problem::Connection(_) => true,
                _ => false,
            };
            if !temporary || failures == self.retries {
                return Err(Error::Download {
                    url: url.into(),
                    source: Box::new(problem),
                });
            }
            let wait = self.first_wait.saturating_mul(1 << failures.min(5));
            failures += 1;
            let start = Instant::now();
            while start.elapsed() < wait {
                if observer.cancelled() {
                    return Err(Error::Cancelled);
                }
                thread::sleep(TICK.min(wait));
            }
        }
    }

    fn try_start_of(
        &self,
        url: &str,
        limit: u64,
        observer: &mut dyn Observer,
    ) -> std::result::Result<Start, Stop> {
        let started = Connection::start(self.client.clone(), url.into(), 0..limit);
        let mut connection = started.map_err(|e| Stop::Failed(Problem::Connection(e.into())))?;
        connection.timeout = self.timeout;
        let mut next = || connection.next(&mut || observer.cancelled());
        let wrong = || Stop::Failed(Problem::WrongRange);
        let (whole, mut size) = match next()? {
            Part::Head(200, _) => (true, None),
            Part::Head(206, range) => {
                let range = range.unwrap_or_default();
                if first_byte(&range) != Some(0) {
                    return Err(wrong());
                }
                (false, full_size(&range))
            }
            Part::Head(status, _) => return Err(Stop::Failed(Problem::Status(status))),
            Part::Body(_) => return Err(wrong()),
        };
        let mut contents = Vec::new();
        let ended = loop {
            let left = limit - contents.len() as u64;
            if left == 0 {
                break false;
            }
            let Part::Body(data) = next()? else {
                return Err(wrong());
            };
            if data.is_empty() {
                break true;
            }
            contents.extend(data.into_iter().take(left as usize));
        };
        let length = contents.len() as u64;
        if ended && whole {
            size = Some(length);
        } else if ended && size.is_some_and(|size| length < size.min(limit)) {
            let error = io::Error::from(io::ErrorKind::UnexpectedEof);
            return Err(Stop::Failed(Problem::Connection(error.into())));
        }
        Ok(Start { contents, size })
    }

    fn url(&self, source: &RequestSource) -> String {
        match source {
            RequestSource::Url(url) => url.clone(),
            RequestSource::Pack(pack) => {
                let mut url = self.base.trim_end_matches('/').to_owned();
                url.push('/');
                for byte in pack.as_str().bytes() {
                    match byte {
                        b'a'..=b'z'
                        | b'A'..=b'Z'
                        | b'0'..=b'9'
                        | b'-'
                        | b'.'
                        | b'_'
                        | b'~'
                        | b'/' => url.push(byte.into()),
                        _ => url.push_str(&format!("%{byte:02X}")),
                    }
                }
                url
            }
        }
    }

    /// Repeats a request until everything has arrived.
    fn complete(&self, request: &mut Request, worker: &mut Worker<'_>) -> Result<()> {
        let mut failures = 0;
        loop {
            worker.wait_while_paused()?;
            let offset = request.offset();
            let Err(Failure { error, temporary }) = self.attempt(request, worker) else {
                return Ok(());
            };
            if matches!(error, Error::Cancelled) && !worker.stopped() {
                // It was paused.
                continue;
            }
            if request.offset() > offset {
                failures = 0;
            }
            if !temporary || failures == self.retries {
                return Err(error);
            }
            let wait = self.first_wait.saturating_mul(1 << failures.min(5));
            failures += 1;
            worker.wait(wait)?;
        }
    }

    fn attempt(
        &self,
        request: &mut Request,
        worker: &mut Worker<'_>,
    ) -> std::result::Result<(), Failure> {
        let url = self.url(request.source());
        let failed = |problem, temporary| Failure {
            error: Error::Download {
                url: url.clone(),
                source: Box::new(problem),
            },
            temporary,
        };
        let range = request.offset()..request.offset() + request.size();
        let started = Connection::start(self.client.clone(), url.clone(), range);
        let mut connection = started.map_err(|e| failed(Problem::Connection(e.into()), true))?;
        connection.timeout = self.timeout;
        let (status, content_range) = match connection.next(&mut || worker.interrupted()) {
            Ok(Part::Head(status, content_range)) => (status, content_range),
            Ok(Part::Body(_)) => return Err(failed(Problem::WrongRange, false)),
            Err(Stop::Cancelled) => {
                return Err(Failure {
                    error: Error::Cancelled,
                    temporary: false,
                });
            }
            Err(Stop::Failed(problem)) => return Err(failed(problem, true)),
        };
        match status {
            206 => {
                let start = content_range.as_deref().and_then(first_byte);
                if start != Some(request.offset()) {
                    return Err(failed(Problem::WrongRange, false));
                }
            }
            // The whole file, which is fine if this is where the part starts.
            200 if request.restart() => {}
            200 => return Err(failed(Problem::NoRange, false)),
            _ => return Err(failed(Problem::Status(status), is_temporary(status))),
        }

        let mut body = Body {
            connection: &mut connection,
            worker: worker.clone(),
            data: VecDeque::new(),
            stop: None,
            ended: false,
        };
        let result = request.receive(&mut body, worker);
        let Body { stop, ended, .. } = body;
        let cancelled = || Failure {
            error: Error::Cancelled,
            temporary: false,
        };
        result.map_err(|error| match (error, stop) {
            (Error::Cancelled, _) | (_, Some(Stop::Cancelled)) => cancelled(),
            (_, Some(Stop::Failed(problem))) => failed(problem, true),
            (Error::Io { source, .. }, None) if ended => {
                failed(Problem::Connection(source.into()), true)
            }
            // For example, the disk is full.
            (error, None) => Failure {
                error,
                temporary: false,
            },
        })
    }
}

impl Fetcher for Downloader {
    fn fetch(&self, fetch: Fetch, observer: &mut dyn Observer) -> Result<()> {
        let requests = fetch.into_requests();
        let threads = self.connections.min(requests.len());
        let queue = Mutex::new(VecDeque::from(requests));
        let signals = Signals::default();
        let (messages, received) = channel();
        thread::scope(|scope| {
            for _ in 0..threads {
                let mut worker = Worker {
                    signals: &signals,
                    messages: messages.clone(),
                };
                let queue = &queue;
                scope.spawn(move || {
                    let next = || {
                        let mut queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
                        queue.pop_front()
                    };
                    while let Some(mut request) = next() {
                        if let Err(error) = self.complete(&mut request, &mut worker) {
                            // The first error is the one that counts.
                            let _ = worker.messages.send(Message::Failed(error));
                            worker.signals.stop.store(true, Ordering::Relaxed);
                            break;
                        }
                    }
                });
            }
            drop(messages);

            let mut result = Ok(());
            loop {
                if result.is_ok() && observer.cancelled() {
                    signals.stop.store(true, Ordering::Relaxed);
                    result = Err(Error::Cancelled);
                }
                signals.pause.store(observer.paused(), Ordering::Relaxed);
                match received.recv_timeout(TICK) {
                    Ok(Message::Event(event)) => observer.on_event(event),
                    Ok(Message::Failed(error)) if result.is_ok() => result = Err(error),
                    Ok(Message::Failed(_)) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return result,
                }
            }
        })
    }
}

enum Message {
    Event(Event),
    Failed(Error),
}

#[derive(Debug, Default)]
struct Signals {
    stop: AtomicBool,
    pause: AtomicBool,
}

/// What a thread that downloads has to do with the one that asked for it.
#[derive(Clone)]
struct Worker<'a> {
    signals: &'a Signals,
    messages: Sender<Message>,
}

impl Worker<'_> {
    fn stopped(&self) -> bool {
        self.signals.stop.load(Ordering::Relaxed)
    }

    /// Whether to let go of the connection.
    fn interrupted(&self) -> bool {
        self.stopped() || self.signals.pause.load(Ordering::Relaxed)
    }

    fn wait_while_paused(&self) -> Result<()> {
        while self.interrupted() {
            if self.stopped() {
                return Err(Error::Cancelled);
            }
            thread::sleep(TICK);
        }
        Ok(())
    }

    fn wait(&self, time: Duration) -> Result<()> {
        let end = Instant::now() + time;
        while !self.stopped() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            thread::sleep(left.min(TICK));
        }
        Err(Error::Cancelled)
    }
}

/// Requests report to this. It passes events on to the real observer.
impl Observer for Worker<'_> {
    fn on_event(&mut self, event: Event) {
        let _ = self.messages.send(Message::Event(event));
    }

    fn on_blocked(&mut self, _: &Blocked) -> Decision {
        Decision::Abort
    }

    fn cancelled(&mut self) -> bool {
        self.interrupted()
    }
}

enum Part {
    /// The status and the `Content-Range` header.
    Head(u16, Option<String>),
    Body(Vec<u8>),
}

enum Stop {
    Cancelled,
    Failed(Problem),
}

/// A request on a thread of its own, because a client may block for longer than
/// a user wants to wait after cancelling. The thread ends by itself.
struct Connection {
    parts: Receiver<std::result::Result<Part, BoxError>>,
    timeout: Duration,
}

impl Connection {
    fn start(client: Arc<dyn Client>, url: String, range: Range<u64>) -> io::Result<Self> {
        // Little, so that the server notices when writing to the disk is slow.
        let (sender, parts) = sync_channel(4);
        let run = move || {
            let result = client.get(&url, range);
            let result = result.and_then(|response| read(response, &sender));
            if let Err(error) = result {
                let _ = sender.send(Err(error));
            }
        };
        thread::Builder::new().name("download".into()).spawn(run)?;
        Ok(Self {
            parts,
            timeout: Duration::MAX,
        })
    }

    fn next(&self, interrupted: &mut dyn FnMut() -> bool) -> std::result::Result<Part, Stop> {
        let start = Instant::now();
        loop {
            if interrupted() {
                return Err(Stop::Cancelled);
            }
            match self.parts.recv_timeout(TICK) {
                Ok(Ok(part)) => return Ok(part),
                Ok(Err(error)) => return Err(Stop::Failed(Problem::Connection(error))),
                Err(RecvTimeoutError::Disconnected) => return Ok(Part::Body(Vec::new())),
                Err(RecvTimeoutError::Timeout) if start.elapsed() > self.timeout => {
                    return Err(Stop::Failed(Problem::TimedOut));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// Sends a response on, until nobody wants it any more.
fn read(
    response: Response,
    sender: &SyncSender<std::result::Result<Part, BoxError>>,
) -> std::result::Result<(), BoxError> {
    let Response {
        status,
        content_range,
        mut body,
    } = response;
    if sender.send(Ok(Part::Head(status, content_range))).is_err() {
        return Ok(());
    }
    loop {
        let mut data = vec![0; BUFFER];
        let read = match body.read(&mut data) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            read => read?,
        };
        data.truncate(read);
        if read == 0 || sender.send(Ok(Part::Body(data))).is_err() {
            return Ok(());
        }
    }
}

/// Lets a request read from a connection, and remembers what went wrong.
struct Body<'a> {
    connection: &'a mut Connection,
    worker: Worker<'a>,
    data: VecDeque<u8>,
    /// Why there is no more, unless the server was done.
    stop: Option<Stop>,
    ended: bool,
}

impl Read for Body<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.data.is_empty() {
            match self.connection.next(&mut || self.worker.interrupted()) {
                Ok(Part::Body(data)) => self.data = data.into(),
                Ok(Part::Head(..)) => {}
                Err(stop) => {
                    self.stop = Some(stop);
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
            }
        }
        let read = self.data.read(buffer)?;
        self.ended |= read == 0;
        Ok(read)
    }
}

/// Whether trying again could help.
fn is_temporary(status: u16) -> bool {
    matches!(status, 408 | 429 | 500..=599)
}

/// The size in `bytes <start>-<end>/<size>`.
fn full_size(content_range: &str) -> Option<u64> {
    content_range.rsplit_once('/')?.1.trim().parse().ok()
}

/// The start in `bytes <start>-<end>/<size>`.
fn first_byte(content_range: &str) -> Option<u64> {
    let range = content_range.trim().strip_prefix("bytes")?.trim_start();
    range.split_once('-')?.0.trim().parse().ok()
}

#[cfg(all(test, feature = "http"))]
mod tests {
    use rs_setup_core::RelPath;

    use super::*;

    #[test]
    fn names_of_packs_are_escaped() {
        let pack = RequestSource::Pack(RelPath::new("com.example.app_1.0 é.pack").unwrap());
        for base in ["https://example.com/a", "https://example.com/a/"] {
            let url = Downloader::new(base).url(&pack);
            assert_eq!(
                url,
                "https://example.com/a/com.example.app_1.0%20%C3%A9.pack"
            );
        }
    }

    #[test]
    fn reads_where_a_range_starts() {
        assert_eq!(first_byte("bytes 100-199/1000"), Some(100));
        assert_eq!(first_byte("bytes 0-0/*"), Some(0));
        assert_eq!(full_size("bytes 0-0/1000"), Some(1000));
        assert_eq!(full_size("bytes 0-0/*"), None);
        for bad in ["", "bytes */1000", "items 1-2/3", "bytes x-2/3"] {
            assert_eq!(first_byte(bad), None);
        }
    }
}

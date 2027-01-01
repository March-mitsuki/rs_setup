use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use rs_setup_core::cli::{Args, Log};
use rs_setup_core::{Blocked, Decision, Error, Event, Observer, Options, Setup};

/// How far installing or uninstalling is.
#[derive(Debug, Default)]
pub enum Run {
    #[default]
    NotStarted,
    Running {
        step: Step,
        /// Of this step, from 0 to 1, or `None` while it is not known.
        progress: Option<f32>,
        file: Option<PathBuf>,
        /// Set while the engine waits for `PageCx::answer`.
        blocked: Option<Blocked>,
    },
    Succeeded,
    /// Everything is as it was before.
    Cancelled,
    Failed(String),
}

/// What the engine is doing.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum Step {
    /// Everything that takes no time of its own.
    #[default]
    Other,
    /// Reading the installed files, to find out what to download.
    Checking,
    Downloading {
        /// In bytes, like `total`.
        done: u64,
        total: u64,
        /// Bytes per second, or `None` until that is known.
        speed: Option<f64>,
        paused: bool,
    },
    /// Installing the [`Runtime`](rs_setup_core::Runtime) with this id.
    Runtime(String),
    /// Unpacking the files.
    Unpacking,
}

impl Run {
    pub(crate) fn started() -> Self {
        Self::Running {
            step: Step::Other,
            progress: None,
            file: None,
            blocked: None,
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }
}

pub(crate) struct Job {
    pub(crate) setup: Arc<Setup>,
    pub(crate) args: Args,
    pub(crate) options: Options,
    pub(crate) uninstall: bool,
}

impl Job {
    fn run(&self, observer: &mut dyn Observer) -> Result<(), Error> {
        self.args.wait()?;
        self.setup.recover(observer)?;
        if self.uninstall {
            self.setup.uninstall(observer)
        } else {
            self.setup.install(&self.options, observer).map(drop)
        }
    }
}

enum Message {
    Event(Event),
    Blocked(Blocked),
    Finished(Run),
}

/// The UI's end of the thread the engine runs on.
pub(crate) struct Worker {
    messages: Receiver<Message>,
    answers: Sender<Decision>,
    signals: Arc<Signals>,
    speed: Speed,
    unpacked: Option<f32>,
}

/// What the engine asks the UI for without waiting.
#[derive(Default)]
struct Signals {
    cancelled: AtomicBool,
    paused: AtomicBool,
}

impl Worker {
    pub(crate) fn start(job: Job, ctx: egui::Context) -> Self {
        let (messages_tx, messages) = channel();
        let (answers, answers_rx) = channel();
        let signals = Arc::<Signals>::default();
        let mut observer = Reporter {
            messages: messages_tx,
            answers: answers_rx,
            signals: signals.clone(),
            log: job.args.log.as_deref().and_then(|p| Log::open(p).ok()),
            ctx,
        };
        thread::spawn(move || {
            if let Some(log) = &mut observer.log {
                log.start(&job.setup);
            }
            // A panic must not leave the window waiting forever.
            let result = catch_unwind(AssertUnwindSafe(|| job.run(&mut observer)));
            let run = match result {
                Ok(result) => {
                    if let Some(log) = &mut observer.log {
                        log.finish(&result);
                    }
                    match result {
                        Ok(()) => Run::Succeeded,
                        Err(Error::Cancelled) => Run::Cancelled,
                        Err(error) => Run::Failed(error.to_string()),
                    }
                }
                Err(_) => Run::Failed("the installer stopped unexpectedly".into()),
            };
            observer.send(Message::Finished(run));
        });
        Self {
            messages,
            answers,
            signals,
            speed: Speed::default(),
            unpacked: None,
        }
    }

    pub(crate) fn answer(&self, decision: Decision) {
        // Fails only if the thread is gone, which `Finished` reports.
        let _ = self.answers.send(decision);
    }

    /// Takes effect at the next point where the engine can stop.
    pub(crate) fn cancel(&self) {
        self.signals.cancelled.store(true, Ordering::Relaxed);
    }

    /// Only stops downloading.
    pub(crate) fn pause(&mut self, paused: bool) {
        self.signals.paused.store(paused, Ordering::Relaxed);
        // The time until it goes on does not count.
        self.speed = Speed::default();
    }

    pub(crate) fn update(&mut self, run: &mut Run, restart_needed: &mut bool) {
        while let Ok(message) = self.messages.try_recv() {
            match message {
                Message::Finished(result) => *run = result,
                Message::Blocked(by) => {
                    if let Run::Running { blocked, .. } = run {
                        *blocked = Some(by);
                    }
                }
                Message::Event(event) => {
                    if let Event::RestartNeeded(_) = event {
                        *restart_needed = true;
                    }
                    if let Run::Running {
                        step,
                        progress,
                        file,
                        ..
                    } = run
                        && let Some((new_step, done)) = self.step(&event)
                    {
                        *progress = done;
                        *file = match event {
                            Event::File(path) => Some(path),
                            Event::Progress { .. } => file.take(),
                            _ => None,
                        };
                        *step = new_step;
                    }
                }
            }
        }
        if let Run::Running {
            step: Step::Downloading { speed, paused, .. },
            ..
        } = run
        {
            *speed = self.speed.now(Instant::now());
            *paused = self.signals.paused.load(Ordering::Relaxed);
        }
    }

    /// The step an event belongs to, and how far that is.
    fn step(&mut self, event: &Event) -> Option<(Step, Option<f32>)> {
        let part = |done: u64, total: u64| (total > 0).then(|| (done as f64 / total as f64) as f32);
        Some(match *event {
            Event::Checking { done, total } => (Step::Checking, part(done, total)),
            Event::Fetching { done, total } => {
                self.speed.add(Instant::now(), done);
                let step = Step::Downloading {
                    done,
                    total,
                    speed: None,
                    paused: false,
                };
                (step, part(done, total))
            }
            Event::Runtime(ref id) => (Step::Runtime(id.clone()), None),
            Event::Progress { done, total } => {
                self.unpacked = part(done, total);
                (Step::Unpacking, self.unpacked)
            }
            Event::File(_) => (Step::Unpacking, self.unpacked),
            Event::Action(_) | Event::RollingBack => (Step::Other, None),
            _ => return None,
        })
    }
}

/// Measures how fast the download is, over the last seconds.
#[derive(Default)]
struct Speed {
    /// When how many bytes were there, oldest first.
    samples: VecDeque<(Instant, u64)>,
}

impl Speed {
    const WINDOW: Duration = Duration::from_secs(5);
    /// Before this, a number would jump around.
    const SHORTEST: Duration = Duration::from_millis(500);

    fn add(&mut self, now: Instant, done: u64) {
        self.samples.push_back((now, done));
        // One has to be older than the window, to measure all of it.
        while let Some((second, _)) = self.samples.get(1)
            && now.duration_since(*second) > Self::WINDOW
        {
            self.samples.pop_front();
        }
    }

    fn now(&self, now: Instant) -> Option<f64> {
        let (start, before) = self.samples.front()?;
        let (_, done) = self.samples.back()?;
        let time = now.duration_since(*start);
        // Goes down by itself while nothing arrives.
        (time >= Self::SHORTEST).then(|| done.saturating_sub(*before) as f64 / time.as_secs_f64())
    }
}

struct Reporter {
    messages: Sender<Message>,
    answers: Receiver<Decision>,
    signals: Arc<Signals>,
    log: Option<Log>,
    ctx: egui::Context,
}

impl Reporter {
    fn send(&self, message: Message) {
        let _ = self.messages.send(message);
        self.ctx.request_repaint();
    }
}

impl Observer for Reporter {
    fn on_event(&mut self, event: Event) {
        if let Some(log) = &mut self.log {
            log.event(&event);
        }
        self.send(Message::Event(event));
    }

    fn on_blocked(&mut self, blocked: &Blocked) -> Decision {
        if let Some(log) = &mut self.log {
            log.blocked(blocked);
        }
        self.send(Message::Blocked(blocked.clone()));
        // The window is gone: undo rather than wait for an answer.
        self.answers.recv().unwrap_or(Decision::Abort)
    }

    fn cancelled(&mut self) -> bool {
        self.signals.cancelled.load(Ordering::Relaxed)
    }

    fn paused(&mut self) -> bool {
        self.signals.paused.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_is_measured_over_the_last_seconds() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut speed = Speed::default();
        assert_eq!(speed.now(start), None);
        speed.add(at(0), 1000);
        speed.add(at(100), 2000);
        assert_eq!(speed.now(at(100)), None);
        speed.add(at(1000), 11_000);
        assert_eq!(speed.now(at(1000)), Some(10_000.0));
        // Nothing arrives any more.
        assert_eq!(speed.now(at(2000)), Some(5000.0));
        // What was before does not count for long.
        for second in 2..20 {
            speed.add(at(second * 1000), 11_000 + second * 100);
        }
        let now = speed.now(at(19_000)).unwrap();
        assert!((now - 100.0).abs() < 1.0, "{now}");
    }
}

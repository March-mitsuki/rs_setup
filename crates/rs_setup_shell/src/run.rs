use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use rs_setup_core::cli::{Args, Log};
use rs_setup_core::{Blocked, Decision, Error, Event, Observer, Options, Setup};

/// How far installing or uninstalling is.
#[derive(Debug, Default)]
pub enum Run {
    #[default]
    NotStarted,
    Running {
        /// From 0 to 1, or `None` while it is not known.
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

impl Run {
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
            let plan = self.setup.plan(&self.options)?;
            plan.execute(observer).map(drop)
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
    cancelled: Arc<AtomicBool>,
}

impl Worker {
    pub(crate) fn start(job: Job, ctx: egui::Context) -> Self {
        let (messages_tx, messages) = channel();
        let (answers, answers_rx) = channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut observer = Reporter {
            messages: messages_tx,
            answers: answers_rx,
            cancelled: cancelled.clone(),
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
            cancelled,
        }
    }

    pub(crate) fn answer(&self, decision: Decision) {
        // Fails only if the thread is gone, which `Finished` reports.
        let _ = self.answers.send(decision);
    }

    /// Takes effect at the next point where the engine can stop.
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub(crate) fn update(&self, run: &mut Run) {
        for message in self.messages.try_iter() {
            match message {
                Message::Finished(result) => *run = result,
                Message::Blocked(by) => {
                    if let Run::Running { blocked, .. } = run {
                        *blocked = Some(by);
                    }
                }
                Message::Event(event) => {
                    if let Run::Running { progress, file, .. } = run {
                        match event {
                            Event::Progress { done, total } if total > 0 => {
                                *progress = Some((done as f64 / total as f64) as f32);
                            }
                            Event::File(path) => *file = Some(path),
                            Event::RollingBack => {
                                *progress = None;
                                *file = None;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
}

struct Reporter {
    messages: Sender<Message>,
    answers: Receiver<Decision>,
    cancelled: Arc<AtomicBool>,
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
        self.cancelled.load(Ordering::Relaxed)
    }
}

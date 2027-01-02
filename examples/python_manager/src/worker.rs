//! Runs the engine on a thread of its own, and tells the window how far it is.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use rs_setup::{Blocked, Decision, Event, Observer};

use crate::{Problem, Result};

#[derive(Debug, Default)]
pub struct Progress {
    pub step: Step,
    /// Of this step, from 0 to 1, or `None` while it is not known.
    pub part: Option<f32>,
    /// What is in the way, until [`Worker::answer`].
    pub blocked: Option<Blocked>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Step {
    #[default]
    Preparing,
    Downloading {
        done: u64,
        total: u64,
        /// Bytes per second, once that is known.
        speed: Option<f64>,
        paused: bool,
    },
    Changing,
    Undoing,
}

enum Message {
    Event(Event),
    Blocked(Blocked),
    Done(Result<()>),
}

pub struct Worker {
    progress: Progress,
    messages: Receiver<Message>,
    answers: Sender<Decision>,
    signals: Arc<Signals>,
    /// When how many bytes were there, over the last seconds.
    samples: VecDeque<(Instant, u64)>,
}

#[derive(Default)]
struct Signals {
    cancelled: AtomicBool,
    paused: AtomicBool,
}

impl Worker {
    pub fn start(
        ctx: egui::Context,
        job: impl FnOnce(&mut dyn Observer) -> Result<()> + Send + 'static,
    ) -> Self {
        let (sender, messages) = channel();
        let (answers, receiver) = channel();
        let signals = Arc::<Signals>::default();
        let mut reporter = Reporter {
            messages: sender,
            answers: receiver,
            signals: signals.clone(),
            ctx,
        };
        thread::spawn(move || {
            // A panic must not leave the window waiting forever.
            let result = catch_unwind(AssertUnwindSafe(|| job(&mut reporter)));
            reporter.send(Message::Done(result.unwrap_or(Err(Problem::Panicked))));
        });
        Self {
            progress: Progress::default(),
            messages,
            answers,
            signals,
            samples: VecDeque::new(),
        }
    }

    pub fn progress(&self) -> &Progress {
        &self.progress
    }

    /// Call this in every frame. It returns the result once it is done.
    pub fn update(&mut self) -> Option<Result<()>> {
        while let Ok(message) = self.messages.try_recv() {
            match message {
                Message::Event(event) => self.event(&event),
                Message::Blocked(blocked) => self.progress.blocked = Some(blocked),
                Message::Done(result) => return Some(result),
            }
        }
        let now = Instant::now();
        let is_paused = self.signals.paused.load(Ordering::Relaxed);
        let measured = self.samples.front().zip(self.samples.back());
        if let Step::Downloading { speed, paused, .. } = &mut self.progress.step {
            *paused = is_paused;
            *speed = measured.and_then(|((start, before), (_, done))| {
                let time = now.duration_since(*start).as_secs_f64();
                // Before this, a number would jump around.
                (time > 0.5).then(|| done.saturating_sub(*before) as f64 / time)
            });
        }
        None
    }

    fn event(&mut self, event: &Event) {
        let part = |done: u64, total: u64| (total > 0).then(|| (done as f64 / total as f64) as f32);
        let (step, part) = match *event {
            Event::Checking { done, total } => (Step::Preparing, part(done, total)),
            Event::Fetching { done, total } => {
                let now = Instant::now();
                self.samples.push_back((now, done));
                while let Some((second, _)) = self.samples.get(1)
                    && now.duration_since(*second) > Duration::from_secs(5)
                {
                    self.samples.pop_front();
                }
                let step = Step::Downloading {
                    done,
                    total,
                    speed: None,
                    paused: false,
                };
                (step, part(done, total))
            }
            Event::Progress { done, total } => (Step::Changing, part(done, total)),
            Event::RollingBack => (Step::Undoing, None),
            _ => return,
        };
        self.progress.step = step;
        self.progress.part = part;
    }

    /// Only an open question can be answered, or the answer would go to the next.
    pub fn answer(&mut self, decision: Decision) {
        if self.progress.blocked.take().is_some() {
            let _ = self.answers.send(decision);
        }
    }

    /// Takes effect at the next point where the engine can stop, which undoes
    /// everything.
    pub fn cancel(&mut self) {
        self.signals.cancelled.store(true, Ordering::Relaxed);
        self.answer(Decision::Abort);
    }

    /// Only stops downloading.
    pub fn pause(&mut self, paused: bool) {
        self.signals.paused.store(paused, Ordering::Relaxed);
        self.samples.clear();
    }
}

struct Reporter {
    messages: Sender<Message>,
    answers: Receiver<Decision>,
    signals: Arc<Signals>,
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
        self.send(Message::Event(event));
    }

    fn on_blocked(&mut self, blocked: &Blocked) -> Decision {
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

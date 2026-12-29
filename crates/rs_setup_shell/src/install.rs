use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use rs_setup_core::{Blocked, Decision, Event, Observer, Options, Setup};

/// How far the installation is.
#[derive(Debug, Default)]
pub enum Install {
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
    Failed(String),
}

enum Message {
    Event(Event),
    Blocked(Blocked),
    Finished(Result<(), String>),
}

/// The UI's end of the thread the engine runs on.
pub(crate) struct Worker {
    messages: Receiver<Message>,
    answers: Sender<Decision>,
}

impl Worker {
    pub(crate) fn start(setup: Arc<Setup>, options: Options, ctx: egui::Context) -> Self {
        let (messages_tx, messages) = channel();
        let (answers, answers_rx) = channel();
        let mut observer = Reporter {
            messages: messages_tx,
            answers: answers_rx,
            ctx,
        };
        thread::spawn(move || {
            // A panic must not leave the window waiting forever.
            let result = catch_unwind(AssertUnwindSafe(|| {
                setup.recover(&mut observer)?;
                setup.plan(&options)?.execute(&mut observer)
            }));
            let result = match result {
                Ok(result) => result.map(drop).map_err(|e| e.to_string()),
                Err(_) => Err("the installer stopped unexpectedly".into()),
            };
            observer.send(Message::Finished(result));
        });
        Self { messages, answers }
    }

    pub(crate) fn answer(&self, decision: Decision) {
        // Fails only if the thread is gone, which `Finished` reports.
        let _ = self.answers.send(decision);
    }

    pub(crate) fn update(&self, install: &mut Install) {
        for message in self.messages.try_iter() {
            match message {
                Message::Finished(Ok(())) => *install = Install::Succeeded,
                Message::Finished(Err(error)) => *install = Install::Failed(error),
                Message::Blocked(by) => {
                    if let Install::Running { blocked, .. } = install {
                        *blocked = Some(by);
                    }
                }
                Message::Event(event) => {
                    if let Install::Running { progress, file, .. } = install {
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
}

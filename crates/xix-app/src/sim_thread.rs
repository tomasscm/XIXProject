//! Runs the simulation on its own thread so the window stays responsive.
//!
//! The UI and the simulation never share state. They talk through two
//! channels (`std::sync::mpsc`, "multiple producer, single consumer"):
//! - UI → simulation: [`Command`]s (play, pause, step, speed);
//! - simulation → UI: [`Update`]s (date, new time-series rows, map layers).
//!
//! The simulation thread *owns* the `Sim`; ownership moved into the thread's
//! closure, so no locks are needed.

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui;
use xix_core::{CellLayer, Date, Model, Sim};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Speed {
    DaysPerSecond(f64),
    /// As fast as the machine allows.
    Max,
}

impl Speed {
    pub const CHOICES: [Speed; 6] = [
        Speed::DaysPerSecond(1.0),
        Speed::DaysPerSecond(7.0),
        Speed::DaysPerSecond(30.0),
        Speed::DaysPerSecond(120.0),
        Speed::DaysPerSecond(365.0),
        Speed::Max,
    ];

    pub fn label(self) -> String {
        match self {
            Speed::DaysPerSecond(1.0) => "1 day/s".to_owned(),
            Speed::DaysPerSecond(7.0) => "1 week/s".to_owned(),
            Speed::DaysPerSecond(30.0) => "1 month/s".to_owned(),
            Speed::DaysPerSecond(365.0) => "1 year/s".to_owned(),
            Speed::DaysPerSecond(r) => format!("{r:.0} days/s"),
            Speed::Max => "Max".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Play,
    Pause,
    /// Simulate this many days now, playing or not.
    Step(u32),
    SetSpeed(Speed),
    Shutdown,
}

/// What the simulation thread reports, at most ~30 times a second.
pub struct Update {
    /// The next day to simulate.
    pub date: Date,
    pub playing: bool,
    pub days_run: u64,
    /// Column names, sent once with the first rows.
    pub columns: Option<Vec<&'static str>>,
    /// Recorder rows added since the last update: (year as a fraction, values).
    pub rows: Vec<(f64, Vec<f64>)>,
    pub layers: Vec<CellLayer>,
    /// Measured simulation speed since the last update.
    pub days_per_second: f64,
    pub next_event: Option<String>,
    /// Set if a step failed; the simulation stops.
    pub error: Option<String>,
}

pub struct SimHandle {
    commands: Sender<Command>,
    updates: Receiver<Update>,
    thread: Option<JoinHandle<()>>,
}

impl SimHandle {
    /// Moves `sim` onto a new thread. `ctx` lets that thread wake the UI
    /// when there is something new to draw.
    ///
    /// The `where` clause spells out what crossing threads requires: the
    /// model and its events must be `Send` (safe to move to another thread)
    /// and `'static` (no borrowed data that could disappear meanwhile).
    pub fn spawn<M>(sim: Sim<M>, ctx: egui::Context) -> Self
    where
        M: Model + Send + 'static,
        M::Event: Send,
    {
        let (command_tx, command_rx) = mpsc::channel();
        let (update_tx, update_rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("simulation".to_owned())
            .spawn(move || Worker::new(sim, update_tx, ctx).run(command_rx))
            .expect("the OS refused to start a thread");
        Self {
            commands: command_tx,
            updates: update_rx,
            thread: Some(thread),
        }
    }

    pub fn send(&self, command: Command) {
        // Fails only if the thread has stopped; then there is nobody to tell.
        let _ = self.commands.send(command);
    }

    /// All updates received since the last call, without waiting.
    pub fn poll(&self) -> Vec<Update> {
        self.updates.try_iter().collect()
    }
}

/// `Drop` runs when the handle goes out of scope (the window closes): stop
/// the thread and wait for it, so it never outlives the app.
impl Drop for SimHandle {
    fn drop(&mut self) {
        self.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Worker<M: Model> {
    sim: Sim<M>,
    updates: Sender<Update>,
    ctx: egui::Context,
    playing: bool,
    speed: Speed,
    error: Option<String>,
    sent_rows: usize,
    last_publish: Instant,
    days_at_publish: u64,
}

impl<M: Model> Worker<M> {
    fn new(sim: Sim<M>, updates: Sender<Update>, ctx: egui::Context) -> Self {
        Self {
            days_at_publish: sim.days_run(),
            sim,
            updates,
            ctx,
            playing: false,
            speed: Speed::DaysPerSecond(30.0),
            error: None,
            sent_rows: 0,
            last_publish: Instant::now(),
        }
    }

    fn run(mut self, commands: Receiver<Command>) {
        self.publish();
        // Days "owed" at the current speed but not yet simulated.
        let mut owed = 0.0;
        let mut last_tick = Instant::now();
        loop {
            let running = self.playing && self.error.is_none();
            // While paused, block until a command arrives (no busy waiting).
            // While running, just check for one.
            let command = if running {
                match commands.try_recv() {
                    Ok(c) => Some(c),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return,
                }
            } else {
                match commands.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                }
            };

            let mut steps = 0;
            let mut publish_now = false;
            if let Some(command) = command {
                publish_now = true;
                match command {
                    Command::Shutdown => return,
                    Command::Play => self.playing = true,
                    Command::Pause => self.playing = false,
                    Command::Step(n) => steps = n,
                    Command::SetSpeed(s) => self.speed = s,
                }
                owed = 0.0;
                last_tick = Instant::now();
            }

            if self.playing && self.error.is_none() {
                match self.speed {
                    Speed::Max => {
                        let until = Instant::now() + Duration::from_millis(30);
                        while Instant::now() < until && self.step() {}
                    }
                    Speed::DaysPerSecond(rate) => {
                        let now = Instant::now();
                        owed += now.duration_since(last_tick).as_secs_f64() * rate;
                        last_tick = now;
                        // Never build up more than a tenth of a second of backlog.
                        owed = owed.min(rate * 0.1 + 1.0);
                        let due = owed.floor();
                        owed -= due;
                        steps += due as u32;
                    }
                }
            }
            for _ in 0..steps {
                if !self.step() {
                    break;
                }
            }

            let changed = self.sim.days_run() != self.days_at_publish;
            if publish_now || (changed && self.last_publish.elapsed() >= Duration::from_millis(33))
            {
                self.publish();
            }
            if self.playing && self.error.is_none() && self.speed != Speed::Max {
                thread::sleep(Duration::from_millis(4));
            }
        }
    }

    /// One day. Returns false (and stops playing) on error.
    fn step(&mut self) -> bool {
        match self.sim.step() {
            Ok(()) => true,
            Err(e) => {
                self.error = Some(e.to_string());
                self.playing = false;
                false
            }
        }
    }

    fn publish(&mut self) {
        let rec = &self.sim.recorder;
        let columns = (self.sent_rows == 0 && !rec.is_empty()).then(|| rec.names().to_vec());
        let rows = (self.sent_rows..rec.len())
            .map(|r| (rec.date(r).as_year_fraction(), rec.row(r).to_vec()))
            .collect();
        self.sent_rows = rec.len();

        let elapsed = self.last_publish.elapsed().as_secs_f64();
        let days = self.sim.days_run() - self.days_at_publish;
        let update = Update {
            date: self.sim.date(),
            playing: self.playing,
            days_run: self.sim.days_run(),
            columns,
            rows,
            layers: self.sim.model.cell_layers(&self.sim.kernel),
            days_per_second: if elapsed > 0.0 {
                days as f64 / elapsed
            } else {
                0.0
            },
            next_event: self
                .sim
                .kernel
                .events
                .iter()
                .next()
                .map(|(date, event)| format!("{date}: {event:?}")),
            error: self.error.clone(),
        };
        self.last_publish = Instant::now();
        self.days_at_publish = self.sim.days_run();
        if self.updates.send(update).is_ok() {
            self.ctx.request_repaint();
        }
    }
}

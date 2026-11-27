//! Audio output: reads the report aloud with the operating system's
//! text-to-speech engine (via the cross-platform `tts` crate).
//!
//! * Windows: WinRT / SAPI voices (Settings > Time & language > Speech).
//! * macOS: AVFoundation voices.
//! * Linux: speech-dispatcher (must be installed and running).
//!
//! ## Threading model
//!
//! Speaking blocks for a long time, and the GUI must stay responsive while it
//! does, so the speech engine lives on its own background thread:
//!
//! ```text
//!   GUI thread                       speech thread (owns the Tts engine)
//!   ──────────                       ───────────────────────────────────
//!   SpeechController::play(lines) ─▶ Command::Play  → speaks each line in turn
//!   SpeechController::stop()      ─▶ Command::Stop  → silences the engine
//!   SpeechController::poll()      ◀─ SpeechEvent::{Speaking(i), Finished, Error}
//! ```
//!
//! The engine is created *on* the speech thread and never leaves it, because
//! the underlying `Tts` type is not safe to share between threads.
//!
//! The thread talks to the engine only through the private `SpeechEngine` trait, so
//! tests can drive it with a fake engine instead of real audio.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use tts::Tts;

use crate::error::{ReportError, Result};

/// Timing of the speech loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pacing {
    /// Short delay after starting an utterance before polling, so the engine
    /// has time to report that it is speaking (avoids moving on too early).
    start_grace: Duration,
    /// How often to check whether the engine has finished speaking.
    poll_interval: Duration,
    /// Pause between lines so the report doesn't sound rushed.
    line_pause: Duration,
}

impl Pacing {
    /// Pacing for a real voice.
    const NATURAL: Self = Self {
        start_grace: Duration::from_millis(250),
        poll_interval: Duration::from_millis(100),
        line_pause: Duration::from_millis(400),
    };
}

/// What the speech thread needs from a text-to-speech engine.
///
/// A trait is Rust's version of an interface (like a Python `Protocol`): the
/// speech thread is written against these methods, so any type implementing
/// them can be plugged in.
trait SpeechEngine {
    /// Starts speaking `text` without waiting for it to finish.
    ///
    /// # Arguments
    ///
    /// * `text` - The line to speak.
    ///
    /// # Returns
    ///
    /// `Ok(())` once speech has started.
    ///
    /// # Errors
    ///
    /// [`ReportError::Speech`] if the engine refuses the text.
    fn speak(&mut self, text: &str) -> Result<()>;

    /// Silences the engine immediately.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// `Ok(())` once speech has stopped.
    ///
    /// # Errors
    ///
    /// [`ReportError::Speech`] if the engine cannot be stopped.
    fn stop(&mut self) -> Result<()>;

    /// Whether the engine is still speaking.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// `true` while an utterance is playing.
    ///
    /// # Errors
    ///
    /// [`ReportError::Speech`] if the status cannot be read.
    fn is_speaking(&self) -> Result<bool>;

    /// Whether [`Self::is_speaking`] works on this engine. When it does not,
    /// the thread estimates each line's length from its word count instead.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// `true` if the engine can report its speaking status.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    fn can_poll(&self) -> bool;

    /// Timing of the speech loop for this engine.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// [`Pacing::NATURAL`] unless an engine overrides it.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    fn pacing(&self) -> Pacing {
        Pacing::NATURAL
    }
}

/// The operating system's text-to-speech engine.
struct SystemEngine {
    tts: Tts,
    /// Cached once at startup; the engine's features do not change.
    can_poll: bool,
}

impl SystemEngine {
    /// Opens the platform's default speech engine.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// A ready [`SystemEngine`].
    ///
    /// # Errors
    ///
    /// [`ReportError::Speech`] if no engine is available (for example,
    /// speech-dispatcher is not installed on Linux).
    fn open() -> Result<Self> {
        let tts = Tts::default().map_err(speech_error)?;
        let can_poll = tts.supported_features().is_speaking;
        Ok(Self { tts, can_poll })
    }
}

impl SpeechEngine for SystemEngine {
    fn speak(&mut self, text: &str) -> Result<()> {
        // `false` = don't interrupt; the thread already stopped anything earlier.
        self.tts.speak(text, false).map(drop).map_err(speech_error)
    }

    fn stop(&mut self) -> Result<()> {
        self.tts.stop().map(drop).map_err(speech_error)
    }

    fn is_speaking(&self) -> Result<bool> {
        self.tts.is_speaking().map_err(speech_error)
    }

    fn can_poll(&self) -> bool {
        self.can_poll
    }
}

/// Converts a `tts` crate error into Daybreak's error type.
///
/// # Arguments
///
/// * `error` - The engine's error.
///
/// # Returns
///
/// [`ReportError::Speech`] carrying the engine's message.
///
/// # Errors
///
/// None; this function cannot fail.
fn speech_error(error: tts::Error) -> ReportError {
    ReportError::Speech(error.to_string())
}

/// Rough speaking pace used to estimate durations on engines that cannot
/// report whether they are still speaking.
const WORDS_PER_SECOND: f64 = 2.6;

/// Safety cap so a stuck engine can never hang the speech thread forever.
const MAX_WAIT: Duration = Duration::from_secs(90);

/// Notifications sent from the speech thread back to the GUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeechEvent {
    /// Started speaking the line at this index of the most recent `play` call.
    Speaking(usize),
    /// Finished (or was stopped); nothing is being spoken now.
    Finished,
    /// The engine failed; the message describes why.
    Error(String),
}

/// Instructions sent from the GUI to the speech thread.
#[derive(Debug)]
enum Command {
    /// Speak these lines in order, replacing anything currently playing.
    Play(Vec<String>),
    /// Stop speaking immediately.
    Stop,
}

/// What happened while the speech thread was waiting.
enum WaitOutcome {
    /// The wait finished normally (speech ended or the timeout elapsed).
    Done,
    /// A new command arrived and should interrupt the current speech.
    Interrupted(Command),
    /// The GUI dropped its controller; the thread should exit.
    Disconnected,
}

/// The GUI's handle to the background speech thread.
///
/// Dropping the controller closes the command channel, which makes the speech
/// thread stop and exit on its own.
pub struct SpeechController {
    /// Sends commands to the speech thread.
    commands: Sender<Command>,
    /// Receives events from the speech thread.
    events: Receiver<SpeechEvent>,
}

impl SpeechController {
    /// Starts the speech thread and its text-to-speech engine.
    ///
    /// Blocks briefly until the engine has initialized, so that a missing
    /// engine is reported right away rather than on the first `play`.
    ///
    /// # Arguments
    ///
    /// * `notify` - Called from the speech thread after every event, so the
    ///   GUI can wake up and repaint (typically `ctx.request_repaint()`).
    ///
    /// # Returns
    ///
    /// A [`SpeechController`] connected to the running thread.
    ///
    /// # Errors
    ///
    /// [`ReportError::Speech`] if no speech engine is available (for example,
    /// speech-dispatcher is not installed on Linux), or if the thread could
    /// not be started.
    pub fn spawn(notify: impl Fn() + Send + 'static) -> Result<Self> {
        Self::spawn_with(SystemEngine::open, notify)
    }

    /// Starts the speech thread with the engine `open_engine` creates.
    ///
    /// # Arguments
    ///
    /// * `open_engine` - Creates the engine. It runs *on* the speech thread,
    ///   so the engine itself never has to be sent between threads.
    /// * `notify` - Called from the speech thread after every event.
    ///
    /// # Returns
    ///
    /// A [`SpeechController`] connected to the running thread.
    ///
    /// # Errors
    ///
    /// Whatever `open_engine` returns, or [`ReportError::Speech`] if the
    /// thread could not be started.
    fn spawn_with<E: SpeechEngine>(
        open_engine: impl FnOnce() -> Result<E> + Send + 'static,
        notify: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();

        thread::Builder::new()
            .name("speech".into())
            .spawn(move || speech_thread(open_engine, command_rx, event_tx, ready_tx, notify))
            .map_err(|e| ReportError::Speech(format!("could not start speech thread: {e}")))?;

        // Wait for the engine to report whether it started successfully.
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                commands: command_tx,
                events: event_rx,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(ReportError::Speech(
                "speech thread exited during startup".into(),
            )),
        }
    }

    /// Speaks the given lines in order, interrupting anything already playing.
    ///
    /// Returns immediately; progress is reported through [`Self::poll`].
    ///
    /// # Arguments
    ///
    /// * `lines` - Text to speak, one entry per section. Event indices refer
    ///   to positions in this vector.
    ///
    /// # Returns
    ///
    /// Nothing.
    ///
    /// # Errors
    ///
    /// None returned. If the speech thread has died, the command is silently
    /// dropped (it will already have sent a [`SpeechEvent::Error`]).
    pub fn play(&self, lines: Vec<String>) {
        let _ = self.commands.send(Command::Play(lines));
    }

    /// Stops speaking immediately.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// Nothing. A [`SpeechEvent::Finished`] event follows once speech stops.
    ///
    /// # Errors
    ///
    /// None returned (see [`Self::play`]).
    pub fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
    }

    /// Collects every event the speech thread has sent since the last call.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// The pending events, oldest first. Empty if nothing has happened.
    ///
    /// # Errors
    ///
    /// None; this function never blocks or fails.
    pub fn poll(&self) -> Vec<SpeechEvent> {
        self.events.try_iter().collect()
    }
}

/// Body of the background speech thread.
///
/// # Arguments
///
/// * `open_engine` - Creates the speech engine on this thread.
/// * `commands` - Incoming commands from the GUI.
/// * `events` - Outgoing progress events to the GUI.
/// * `ready` - One-shot channel reporting whether the engine initialized.
/// * `notify` - Wakes the GUI after each event.
///
/// # Returns
///
/// Nothing; the thread exits when the GUI drops its [`SpeechController`].
///
/// # Errors
///
/// None returned. Engine failures are sent as [`SpeechEvent::Error`].
fn speech_thread<E: SpeechEngine>(
    open_engine: impl FnOnce() -> Result<E>,
    commands: Receiver<Command>,
    events: Sender<SpeechEvent>,
    ready: Sender<Result<()>>,
    notify: impl Fn(),
) {
    // Create the engine on this thread; it must never be used from another one.
    let mut tts = match open_engine() {
        Ok(tts) => tts,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(()));

    let emit = |event: SpeechEvent| {
        let _ = events.send(event);
        notify();
    };

    // A command that interrupted playback and still needs to be handled.
    let mut pending: Option<Command> = None;

    loop {
        // Take the interrupting command if there is one; otherwise sleep until
        // the GUI sends something. `recv` fails only when the GUI has gone away.
        let command = match pending.take() {
            Some(c) => c,
            None => match commands.recv() {
                Ok(c) => c,
                Err(_) => return,
            },
        };

        let lines = match command {
            Command::Stop => {
                let _ = tts.stop();
                emit(SpeechEvent::Finished);
                continue;
            }
            Command::Play(lines) => lines,
        };

        // Speak each line, checking for interruptions while waiting.
        'lines: for (index, line) in lines.iter().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            emit(SpeechEvent::Speaking(index));

            if let Err(e) = tts.speak(line) {
                emit(SpeechEvent::Error(e.to_string()));
                break 'lines;
            }

            let outcome = match wait_for_speech(&tts, line, &commands) {
                Ok(WaitOutcome::Done) => wait_for_command(&commands, tts.pacing().line_pause),
                Ok(other) => other,
                Err(e) => {
                    emit(SpeechEvent::Error(e.to_string()));
                    break 'lines;
                }
            };

            match outcome {
                WaitOutcome::Done => {}
                WaitOutcome::Interrupted(next) => {
                    let _ = tts.stop();
                    pending = Some(next);
                    break 'lines;
                }
                WaitOutcome::Disconnected => {
                    let _ = tts.stop();
                    return;
                }
            }
        }

        // Only announce "finished" if nothing new is queued up; a pending
        // Stop announces it itself, and a pending Play starts straight away.
        if pending.is_none() {
            emit(SpeechEvent::Finished);
        }
    }
}

/// Waits until the engine finishes the current line, or a command arrives.
///
/// # Arguments
///
/// * `tts` - The engine that is speaking.
/// * `line` - The text being spoken; used to estimate duration when the
///   engine cannot report its status.
/// * `commands` - Command channel, checked between polls for interruptions.
///
/// # Returns
///
/// * [`WaitOutcome::Done`] when the line is finished (or [`MAX_WAIT`] elapses).
/// * [`WaitOutcome::Interrupted`] if the GUI sent a new command.
/// * [`WaitOutcome::Disconnected`] if the GUI has gone away.
///
/// # Errors
///
/// [`ReportError::Speech`] if querying the engine's status fails.
fn wait_for_speech(
    tts: &impl SpeechEngine,
    line: &str,
    commands: &Receiver<Command>,
) -> Result<WaitOutcome> {
    let pacing = tts.pacing();
    if !tts.can_poll() {
        // No status available: wait for an estimate based on word count.
        let words = line.split_whitespace().count() as f64;
        let estimate = Duration::from_secs_f64(words / WORDS_PER_SECOND).min(MAX_WAIT);
        return Ok(wait_for_command(commands, estimate));
    }

    match wait_for_command(commands, pacing.start_grace) {
        WaitOutcome::Done => {}
        other => return Ok(other),
    }

    let started = Instant::now();
    while tts.is_speaking()? {
        if started.elapsed() > MAX_WAIT {
            break;
        }
        match wait_for_command(commands, pacing.poll_interval) {
            WaitOutcome::Done => {}
            other => return Ok(other),
        }
    }
    Ok(WaitOutcome::Done)
}

/// Sleeps for up to `timeout`, waking early if a command arrives.
///
/// # Arguments
///
/// * `commands` - Command channel to listen on.
/// * `timeout` - Longest time to wait.
///
/// # Returns
///
/// [`WaitOutcome::Done`] on timeout, [`WaitOutcome::Interrupted`] with the
/// received command, or [`WaitOutcome::Disconnected`] if the channel closed.
///
/// # Errors
///
/// None; this function cannot fail.
fn wait_for_command(commands: &Receiver<Command>, timeout: Duration) -> WaitOutcome {
    match commands.recv_timeout(timeout) {
        Ok(command) => WaitOutcome::Interrupted(command),
        Err(RecvTimeoutError::Timeout) => WaitOutcome::Done,
        Err(RecvTimeoutError::Disconnected) => WaitOutcome::Disconnected,
    }
}

/// A silent speech engine for tests, shared with the GUI tests.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::sync::{Arc, Mutex, MutexGuard};

    /// How the fake engine behaves.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Behavior {
        /// Every line finishes as soon as it starts.
        Instant,
        /// A line keeps "speaking" until the engine is stopped.
        Busy,
        /// `speak` always fails.
        FailSpeak,
        /// Lines finish instantly, but the engine cannot report its status.
        NoPolling,
    }

    /// What the fake engine was asked to do, shared with the test.
    #[derive(Debug, Default)]
    pub(crate) struct Calls {
        /// Every line passed to `speak`, in order.
        pub(crate) spoken: Vec<String>,
        /// How many times `stop` was called.
        pub(crate) stops: usize,
    }

    /// A speech engine that records calls instead of making sound.
    struct FakeEngine {
        behavior: Behavior,
        calls: Arc<Mutex<Calls>>,
        speaking: bool,
    }

    /// Starts a speech thread backed by a fake engine.
    ///
    /// # Arguments
    ///
    /// * `behavior` - How the engine responds.
    /// * `notify` - Called after every event, as with [`SpeechController::spawn`].
    ///
    /// # Returns
    ///
    /// The controller and the engine's shared call log.
    ///
    /// # Errors
    ///
    /// None; panics only if the thread cannot start, which fails the test anyway.
    pub(crate) fn spawn(
        behavior: Behavior,
        notify: impl Fn() + Send + 'static,
    ) -> (SpeechController, Arc<Mutex<Calls>>) {
        let calls = Arc::new(Mutex::new(Calls::default()));
        // `Arc::clone` makes a second handle to the same data for the thread to own.
        let engine_calls = Arc::clone(&calls);
        let controller = SpeechController::spawn_with(
            move || {
                Ok(FakeEngine {
                    behavior,
                    calls: engine_calls,
                    speaking: false,
                })
            },
            notify,
        )
        .expect("fake engine starts");
        (controller, calls)
    }

    /// Locks the shared call log (a poisoned lock means another assertion already failed).
    ///
    /// # Arguments
    ///
    /// * `calls` - The call log from [`spawn`].
    ///
    /// # Returns
    ///
    /// A guard giving access to the log until it is dropped.
    ///
    /// # Errors
    ///
    /// None; panics if another thread panicked while holding the lock.
    pub(crate) fn lock(calls: &Mutex<Calls>) -> MutexGuard<'_, Calls> {
        calls.lock().expect("call log lock")
    }

    impl SpeechEngine for FakeEngine {
        fn speak(&mut self, text: &str) -> Result<()> {
            if self.behavior == Behavior::FailSpeak {
                return Err(ReportError::Speech("voice missing".into()));
            }
            lock(&self.calls).spoken.push(text.to_string());
            self.speaking = self.behavior == Behavior::Busy;
            Ok(())
        }

        fn stop(&mut self) -> Result<()> {
            lock(&self.calls).stops += 1;
            self.speaking = false;
            Ok(())
        }

        fn is_speaking(&self) -> Result<bool> {
            Ok(self.speaking)
        }

        fn can_poll(&self) -> bool {
            self.behavior != Behavior::NoPolling
        }

        fn pacing(&self) -> Pacing {
            let tick = Duration::from_millis(1);
            Pacing {
                start_grace: tick,
                poll_interval: tick,
                line_pause: tick,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{self, Behavior, Calls, lock};
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// Longest a test waits for the speech thread before failing.
    const DEADLINE: Duration = Duration::from_secs(3);

    /// A running controller plus what its fake engine and `notify` callback saw.
    struct Harness {
        controller: SpeechController,
        calls: Arc<Mutex<Calls>>,
        notifications: Arc<AtomicUsize>,
    }

    /// Starts a speech thread backed by a fake engine, counting notifications.
    fn start(behavior: Behavior) -> Harness {
        let notifications = Arc::new(AtomicUsize::new(0));
        let notify_count = Arc::clone(&notifications);
        let (controller, calls) = fake::spawn(behavior, move || {
            notify_count.fetch_add(1, Ordering::SeqCst);
        });

        Harness {
            controller,
            calls,
            notifications,
        }
    }

    /// Collects events until `last` arrives.
    fn events_until(controller: &SpeechController, last: &SpeechEvent) -> Vec<SpeechEvent> {
        let started = Instant::now();
        let mut events = Vec::new();
        while events.last() != Some(last) {
            assert!(started.elapsed() < DEADLINE, "no {last:?}; got {events:?}");
            events.extend(controller.poll());
            thread::sleep(Duration::from_millis(1));
        }
        events
    }

    /// Converts string literals into the owned lines `play` takes.
    fn lines(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| text.to_string()).collect()
    }

    /// Verifies a missing engine is reported by `spawn`, not on the first `play`.
    #[test]
    fn engine_failure_is_reported_at_spawn() {
        let result = SpeechController::spawn_with(
            // The engine type is only named, never built, because opening fails.
            || Err::<SystemEngine, _>(ReportError::Speech("no voices".into())),
            || {},
        );

        let Err(error) = result else {
            panic!("spawn should fail");
        };
        assert!(error.to_string().contains("no voices"));
    }

    /// Verifies lines are spoken in order, blank lines skipped, and the GUI notified.
    #[test]
    fn play_reports_progress() {
        let harness = start(Behavior::Instant);

        harness.controller.play(lines(&["one", "  ", "three"]));
        let events = events_until(&harness.controller, &SpeechEvent::Finished);

        assert_eq!(
            events,
            [
                SpeechEvent::Speaking(0),
                SpeechEvent::Speaking(2),
                SpeechEvent::Finished
            ]
        );
        assert_eq!(lock(&harness.calls).spoken, ["one", "three"]);
        assert_eq!(harness.notifications.load(Ordering::SeqCst), events.len());
    }

    /// Verifies `stop` silences the current line and skips the rest.
    #[test]
    fn stop_interrupts_playback() {
        let harness = start(Behavior::Busy);
        harness.controller.play(lines(&["one", "two"]));
        events_until(&harness.controller, &SpeechEvent::Speaking(0));

        harness.controller.stop();
        let events = events_until(&harness.controller, &SpeechEvent::Finished);

        assert_eq!(events, [SpeechEvent::Finished]);
        let calls = lock(&harness.calls);
        assert_eq!(calls.spoken, ["one"]);
        assert!(calls.stops >= 1);
    }

    /// Verifies a new `play` replaces the current one without a `Finished` in between.
    #[test]
    fn play_replaces_current_playback() {
        let harness = start(Behavior::Busy);
        harness.controller.play(lines(&["first a", "first b"]));
        events_until(&harness.controller, &SpeechEvent::Speaking(0));

        harness.controller.play(lines(&["second"]));
        let events = events_until(&harness.controller, &SpeechEvent::Speaking(0));

        assert_eq!(events, [SpeechEvent::Speaking(0)]);
        assert_eq!(lock(&harness.calls).spoken, ["first a", "second"]);
    }

    /// Verifies an engine error is reported and playback ends.
    #[test]
    fn speak_error_is_reported() {
        let harness = start(Behavior::FailSpeak);

        harness.controller.play(lines(&["one", "two"]));
        let events = events_until(&harness.controller, &SpeechEvent::Finished);

        assert_eq!(events.len(), 3, "{events:?}");
        assert_eq!(events[0], SpeechEvent::Speaking(0));
        assert!(
            matches!(&events[1], SpeechEvent::Error(message) if message.contains("voice missing"))
        );
        assert!(lock(&harness.calls).spoken.is_empty());
    }

    /// Verifies engines that cannot report status still finish, using the estimate.
    #[test]
    fn estimates_duration_without_polling() {
        let harness = start(Behavior::NoPolling);

        harness.controller.play(lines(&["Hello"]));
        let events = events_until(&harness.controller, &SpeechEvent::Finished);

        assert_eq!(events, [SpeechEvent::Speaking(0), SpeechEvent::Finished]);
    }

    /// Verifies dropping the controller silences the engine and ends the thread.
    #[test]
    fn dropping_controller_stops_engine() {
        let harness = start(Behavior::Busy);
        harness.controller.play(lines(&["one"]));
        events_until(&harness.controller, &SpeechEvent::Speaking(0));

        drop(harness.controller);

        let started = Instant::now();
        while lock(&harness.calls).stops == 0 {
            assert!(started.elapsed() < DEADLINE, "engine was never stopped");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Verifies the real engine keeps the natural pacing.
    #[test]
    fn natural_pacing() {
        assert_eq!(Pacing::NATURAL.line_pause, Duration::from_millis(400));
        assert!(Pacing::NATURAL.poll_interval < Pacing::NATURAL.start_grace);
    }
}

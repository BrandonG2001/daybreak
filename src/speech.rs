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

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use tts::Tts;

use crate::error::{ReportError, Result};

/// How often to check whether the engine has finished speaking.
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Short delay after starting an utterance before polling, so the engine has
/// time to report that it is speaking (avoids moving on too early).
const START_GRACE: Duration = Duration::from_millis(250);

/// Pause between lines so the report doesn't sound rushed.
const LINE_PAUSE: Duration = Duration::from_millis(400);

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
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();

        thread::Builder::new()
            .name("speech".into())
            .spawn(move || speech_thread(command_rx, event_tx, ready_tx, notify))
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
fn speech_thread(
    commands: Receiver<Command>,
    events: Sender<SpeechEvent>,
    ready: Sender<Result<()>>,
    notify: impl Fn(),
) {
    // Create the engine on this thread; it must never be used from another one.
    let mut tts = match Tts::default() {
        Ok(tts) => tts,
        Err(e) => {
            let _ = ready.send(Err(ReportError::Speech(e.to_string())));
            return;
        }
    };
    let can_poll = tts.supported_features().is_speaking;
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

            // `false` = don't interrupt; we already stopped anything earlier.
            if let Err(e) = tts.speak(line.as_str(), false) {
                emit(SpeechEvent::Error(e.to_string()));
                break 'lines;
            }

            let outcome = match wait_for_speech(&tts, can_poll, line, &commands) {
                Ok(WaitOutcome::Done) => wait_for_command(&commands, LINE_PAUSE),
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
/// * `can_poll` - Whether `tts.is_speaking()` is supported on this platform.
/// * `line` - The text being spoken; used to estimate duration when polling
///   is not supported.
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
    tts: &Tts,
    can_poll: bool,
    line: &str,
    commands: &Receiver<Command>,
) -> Result<WaitOutcome> {
    if !can_poll {
        // No status available: wait for an estimate based on word count.
        let words = line.split_whitespace().count() as f64;
        let estimate = Duration::from_secs_f64(words / WORDS_PER_SECOND).min(MAX_WAIT);
        return Ok(wait_for_command(commands, estimate));
    }

    match wait_for_command(commands, START_GRACE) {
        WaitOutcome::Done => {}
        other => return Ok(other),
    }

    let started = Instant::now();
    while tts
        .is_speaking()
        .map_err(|e| ReportError::Speech(e.to_string()))?
    {
        if started.elapsed() > MAX_WAIT {
            break;
        }
        match wait_for_command(commands, POLL_INTERVAL) {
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

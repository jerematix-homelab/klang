//! Playback in a dedicated thread: rodio's sink is not Send, so the audio
//! stream lives here and the UI only sends it a reader.
//!
//! Songs play from a `Download` that fills while they play: the decoder reads
//! what has arrived and waits at the edge for the rest.

use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Condvar;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[allow(dead_code)] // Next, Previous, SetPaused and the interruptions come from the iPhone.
pub enum Command {
    /// Play this song now (its download may still be filling), from this many
    /// seconds in (0: from the start; more for a song taken back from a speaker).
    Play(Track, Item, u64),
    /// Silence now: a new song was picked and is still loading.
    Stop,
    Toggle,
    /// Paused (true) or playing (false), from the lock screen's own buttons.
    SetPaused(bool),
    /// Jump to this many seconds into the track.
    Seek(u64),
    /// Loudness from 0 (silent) to 1 (as recorded).
    Volume(f32),
    /// The songs after the current one, in order: the player moves on by
    /// itself, also while the app sleeps in the background.
    Upcoming(Vec<Item>),
    Next,
    Previous,
    /// The system took the audio (a call, Siri, an alarm, another app's
    /// audio); `call` while a phone call is going on.
    Interrupted { call: bool },
    /// That is over; `resume` when iOS says playing on is expected.
    InterruptionEnded { resume: bool },
    /// The audio output went away (iOS reset its media services): open a new
    /// one and go on where the song was, if it was playing.
    Reopen,
    /// Where songs come from and who hears about changes (set after login).
    Setup(Source, Notify),
}

/// A song as the player knows it: enough to show it on the lock screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: u64,
    /// The cover's id on the server, and where it is (or will be) kept on disk.
    pub cover_id: String,
    pub cover: std::path::PathBuf,
}

/// Starts fetching a song by id and hands back its download.
pub type Source = Arc<dyn Fn(&str) -> Arc<Download> + Send + Sync>;
/// Told what plays (or nothing), how far in, and whether it is playing.
pub type Notify = Arc<dyn Fn(Option<&Item>, u64, bool) + Send + Sync>;

/// Seconds of a song that have to be in before it starts.
const HEAD_START: u64 = 8;

/// Whether enough of `download` arrived to start a song of `duration` seconds.
pub fn ready(download: &Download, duration: u64) -> bool {
    let (have, total, done, _) = download.progress();
    let enough = match total {
        Some(total) if duration > 0 => total * HEAD_START.min(duration) / duration,
        _ => 512 * 1024,
    };
    done || have >= enough
}

/// A song's file as it arrives: bytes so far, the full length once known.
pub struct Download {
    state: Mutex<Arrived>,
    more: Condvar,
    /// How far the decoder has read: the player pauses before it would have
    /// to wait for the network (on the system's audio thread, which must not).
    reading: std::sync::atomic::AtomicU64,
    /// To be played: fetch all of it. A song only fetched ahead (the first
    /// of an album just opened) stops after its first seconds until then.
    wanted: std::sync::atomic::AtomicBool,
    /// Dropped before it was ever played: the fetch stops.
    cancelled: std::sync::atomic::AtomicBool,
}

#[derive(Default)]
struct Arrived {
    bytes: Vec<u8>,
    total: Option<u64>,
    done: bool,
    error: Option<String>,
    /// Why the last try failed while it tries again (gone with the next bytes).
    trouble: Option<String>,
    /// When bytes last arrived (or the download began).
    moved_at: Option<Instant>,
}

impl Download {
    /// A download to play: fetched to the end.
    pub fn new() -> Arc<Self> {
        Self::with_wanted(true)
    }

    /// A download fetched ahead in case it is played: only its first
    /// seconds come until [`Download::want`].
    pub fn ahead() -> Arc<Self> {
        Self::with_wanted(false)
    }

    fn with_wanted(wanted: bool) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(Arrived { moved_at: Some(Instant::now()), ..Arrived::default() }),
            more: Condvar::new(),
            reading: Default::default(),
            wanted: std::sync::atomic::AtomicBool::new(wanted),
            cancelled: Default::default(),
        })
    }

    /// It is played: fetch the rest.
    pub fn want(&self) {
        self.wanted.store(true, std::sync::atomic::Ordering::SeqCst);
        let _guard = self.state.lock().unwrap();
        self.more.notify_all();
    }

    pub fn is_wanted(&self) -> bool {
        self.wanted.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Nobody will play it: a fetch waiting for [`Download::want`] ends.
    pub fn cancel(&self) {
        self.cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
        let _guard = self.state.lock().unwrap();
        self.more.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// For a fetch that has its first seconds: wait until the song is played
    /// (true) or dropped (false).
    pub fn wait_until_wanted(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        loop {
            if self.is_cancelled() {
                return false;
            }
            if self.is_wanted() {
                return true;
            }
            state = self.more.wait_timeout(state, Duration::from_secs(30)).unwrap().0;
        }
    }

    pub fn set_total(&self, total: u64) {
        let mut state = self.state.lock().unwrap();
        state.total = Some(total);
        state.bytes.reserve(total as usize);
    }

    pub fn push(&self, chunk: &[u8]) {
        let mut state = self.state.lock().unwrap();
        state.bytes.extend_from_slice(chunk);
        state.trouble = None;
        state.moved_at = Some(Instant::now());
        drop(state);
        self.more.notify_all();
    }

    /// The download ended; `error` if it broke off.
    pub fn finish(&self, error: Option<String>) {
        let mut state = self.state.lock().unwrap();
        state.done = true;
        state.error = error;
        self.more.notify_all();
    }

    /// A try failed and the fetch tries again: why, for the listener.
    pub fn trouble(&self, why: &str) {
        self.state.lock().unwrap().trouble = Some(why.to_owned());
    }

    /// While it is not done: how long no bytes came, and the last failure.
    pub fn stalled(&self) -> Option<(Duration, Option<String>)> {
        let state = self.state.lock().unwrap();
        if state.done {
            return None;
        }
        Some((state.moved_at.map_or(Duration::ZERO, |at| at.elapsed()), state.trouble.clone()))
    }

    /// Bytes arrived beyond what the decoder has read, and whether all are in.
    fn buffered(&self) -> (u64, bool) {
        let state = self.state.lock().unwrap();
        let reading = self.reading.load(std::sync::atomic::Ordering::Relaxed);
        ((state.bytes.len() as u64).saturating_sub(reading), state.done)
    }

    /// (bytes so far, full length if known, finished, error).
    pub fn progress(&self) -> (u64, Option<u64>, bool, Option<String>) {
        let state = self.state.lock().unwrap();
        (state.bytes.len() as u64, state.total, state.done, state.error.clone())
    }
}

/// Reads a `Download` from the start, waiting where it has not arrived yet.
pub struct Track {
    download: Arc<Download>,
    position: u64,
}

impl Track {
    pub fn new(download: Arc<Download>) -> Self {
        Self { download, position: 0 }
    }
}

impl Read for Track {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let mut state = self.download.state.lock().unwrap();
        while (state.bytes.len() as u64) <= self.position && !state.done {
            state = self.download.more.wait(state).unwrap();
        }
        let start = self.position as usize;
        if start >= state.bytes.len() {
            return Ok(0);
        }
        let count = buffer.len().min(state.bytes.len() - start);
        buffer[..count].copy_from_slice(&state.bytes[start..start + count]);
        self.position += count as u64;
        self.download.reading.store(self.position, std::sync::atomic::Ordering::Relaxed);
        Ok(count)
    }
}

impl Seek for Track {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let target = match to {
            SeekFrom::Start(offset) => offset as i64,
            SeekFrom::Current(offset) => self.position as i64 + offset,
            SeekFrom::End(offset) => {
                // Without a Content-Length the end is known only once it arrived.
                let mut state = self.download.state.lock().unwrap();
                while state.total.is_none() && !state.done {
                    state = self.download.more.wait(state).unwrap();
                }
                state.total.unwrap_or(state.bytes.len() as u64) as i64 + offset
            }
        };
        if target < 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek before start"));
        }
        self.position = target as u64;
        self.download.reading.store(self.position, std::sync::atomic::Ordering::Relaxed);
        Ok(self.position)
    }
}

#[derive(Clone, Copy, Default)]
pub struct PlayerState {
    pub active: bool,
    pub paused: bool,
    /// The next song is on its way (the player moved on by itself).
    pub loading: bool,
    /// Seconds into the current track.
    pub elapsed: u64,
    /// The same in milliseconds, for timed lyrics.
    pub position_ms: u64,
    /// The audio output is open: while music plays and `RELEASE_AFTER` past it.
    pub output: bool,
}

pub struct Player {
    tx: Sender<Command>,
    state: Arc<Mutex<PlayerState>>,
    current: Arc<Mutex<Option<String>>>,
    failed: Arc<Mutex<Option<Failure>>>,
}

/// A song the player could not play, and why: for the listener to see
/// instead of a song that never starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub title: String,
    pub why: FailureKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FailureKind {
    /// The file is not one the decoder reads (or arrived broken).
    Undecodable(String),
    /// No audio output to be had (iOS gave the audio to something else).
    NoOutput(String),
}

/// A second way to steer the player, e.g. from the lock screen.
#[allow(dead_code)]
#[derive(Clone)]
pub struct Handle(Sender<Command>);

impl Handle {
    #[allow(dead_code)]
    pub fn send(&self, command: Command) {
        let _ = self.0.send(command);
    }
}

impl Player {
    pub fn spawn() -> Self {
        let (tx, rx): (Sender<Command>, Receiver<Command>) = channel();
        let state = Arc::new(Mutex::new(PlayerState::default()));
        let current = Arc::new(Mutex::new(None));
        let failed = Arc::new(Mutex::new(None));
        let (shared, shared_current, shared_failed) = (state.clone(), current.clone(), failed.clone());
        thread::spawn(move || run(rx, shared, shared_current, shared_failed));
        Self { tx, state, current, failed }
    }

    /// The last song that could not be played, once.
    pub fn take_failure(&self) -> Option<Failure> {
        self.failed.lock().unwrap().take()
    }

    /// Play from `from` seconds in: that part has to be downloaded already.
    pub fn play(&self, download: Arc<Download>, item: Item, from: u64) {
        let _ = self.tx.send(Command::Play(Track::new(download), item, from));
    }

    pub fn stop(&self) {
        let _ = self.tx.send(Command::Stop);
    }

    pub fn toggle(&self) {
        let _ = self.tx.send(Command::Toggle);
    }

    pub fn set_volume(&self, level: f32) {
        let _ = self.tx.send(Command::Volume(level.clamp(0.0, 1.0)));
    }

    pub fn seek(&self, seconds: u64) {
        let _ = self.tx.send(Command::Seek(seconds));
    }

    pub fn upcoming(&self, items: Vec<Item>) {
        let _ = self.tx.send(Command::Upcoming(items));
    }

    pub fn setup(&self, source: Source, notify: Notify) {
        let _ = self.tx.send(Command::Setup(source, notify));
    }

    #[allow(dead_code)]
    pub fn handle(&self) -> Handle {
        Handle(self.tx.clone())
    }

    pub fn state(&self) -> PlayerState {
        *self.state.lock().unwrap()
    }

    /// The id of the song the player is on (it may have moved on by itself).
    pub fn current(&self) -> Option<String> {
        self.current.lock().unwrap().clone()
    }
}

/// How long the output stays open once nothing plays. An open output plays
/// silence, and on the iPhone that keeps the audio hardware on and the app
/// awake in the background for as long as it is open: klang used to open it
/// at launch and never close it, so it never slept (2 % CPU around the clock
/// on the Simulator, paused or not). Closed, iOS suspends klang; play on the
/// lock screen wakes it, and the output opens again where the song was.
const RELEASE_AFTER: Duration = if cfg!(test) { Duration::from_millis(600) } else { Duration::from_secs(10) };

/// An interruption by something other than a call (another app's audio,
/// Siri, an alarm) is followed by the music only if it was this short.
const RESUME_WITHIN: Duration = Duration::from_secs(120);

/// The lock screen hears where the song is this often while it plays, and
/// at every change; it counts on by itself in between.
const TELL_EVERY: Duration = Duration::from_secs(30);

/// Whether to play on when an interruption ended: only music that was
/// playing when it began, only when iOS says playing on is expected, and only
/// after a call or a short interruption. Paused music stays paused (it used
/// to start whenever another app's audio ended), and after a longer stretch of
/// another app's audio klang stays quiet, like other players.
pub fn resume_after(was_playing: bool, system_says_resume: bool, lasted: Duration, call: bool) -> bool {
    was_playing && system_says_resume && (call || lasted <= RESUME_WITHIN)
}

struct Interruption {
    since: Instant,
    was_playing: bool,
    call: bool,
}

/// What the player thread keeps.
struct Engine {
    shared: Arc<Mutex<PlayerState>>,
    shared_current: Arc<Mutex<Option<String>>>,
    failed: Arc<Mutex<Option<Failure>>>,
    /// Open only while music plays and `RELEASE_AFTER` past it. The sink is
    /// always on this output while it is open.
    output: Option<rodio::OutputStream>,
    sink: rodio::Sink,
    /// While the output is closed: where the loaded song goes on.
    parked_at: Option<Duration>,
    /// Since when no sound has been wanted.
    quiet_since: Option<Instant>,
    interrupted: Option<Interruption>,
    volume: f32,
    source: Option<Source>,
    notify: Option<Notify>,
    current: Option<Item>,
    upcoming: VecDeque<Item>,
    history: Vec<Item>,
    /// The download of the song in the sink: to put it into a new output,
    /// and to pause before the decoder would wait for the network.
    playing: Option<Arc<Download>>,
    /// Paused by us because too little had arrived (not by the listener).
    starved: bool,
    /// The song the player moved on to, while it loads.
    pending: Option<(Item, Arc<Download>)>,
    /// The next song, fetched ahead half a minute before the end.
    ahead: Option<(String, Arc<Download>)>,
    /// When the lock screen last heard where the song is.
    told: Instant,
    /// A jump into a part of the song that has not arrived yet: it happens
    /// once that part is in. Until then the song waits, paused.
    seek_wait: Option<Duration>,
}

fn run(
    rx: Receiver<Command>,
    shared: Arc<Mutex<PlayerState>>,
    shared_current: Arc<Mutex<Option<String>>>,
    failed: Arc<Mutex<Option<Failure>>>,
) {
    let mut engine = Engine {
        shared,
        shared_current,
        failed,
        output: None,
        // On no output until the first song.
        sink: rodio::Sink::new().0,
        parked_at: None,
        quiet_since: None,
        interrupted: None,
        volume: 1.0,
        source: None,
        notify: None,
        current: None,
        upcoming: VecDeque::new(),
        history: Vec::new(),
        playing: None,
        starved: false,
        pending: None,
        ahead: None,
        told: Instant::now(),
        seek_wait: None,
    };
    loop {
        let command = match engine.sleep() {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            },
        };
        if let Some(command) = command {
            engine.handle(command);
        }
        engine.tick();
    }
}

impl Engine {
    fn state(&self) -> std::sync::MutexGuard<'_, PlayerState> {
        self.shared.lock().unwrap()
    }

    fn paused(&self) -> bool {
        self.state().paused
    }

    /// Sound is coming out or about to: a song playing (also while it waits
    /// for data), or the next one loading to play.
    fn wants_sound(&self) -> bool {
        let state = *self.state();
        !state.paused && (state.active || self.pending.is_some())
    }

    /// Where the loaded song is: in the sink, or where it was parked.
    fn position(&self) -> Duration {
        self.seek_wait.or(self.parked_at).unwrap_or_else(|| self.sink.get_pos())
    }

    /// How long the thread may sleep: a tenth of a second while music plays
    /// (timed lyrics follow it), until the output is due to close while it is
    /// quiet, and until the next command once it is closed.
    fn sleep(&self) -> Option<Duration> {
        if self.wants_sound() {
            return Some(Duration::from_millis(100));
        }
        self.output.as_ref()?;
        let quiet = self.quiet_since.map_or(Duration::ZERO, |since| since.elapsed());
        Some(RELEASE_AFTER.saturating_sub(quiet).max(Duration::from_millis(50)))
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Play(track, item, from) => {
                self.pending = None;
                self.parked_at = None;
                self.seek_wait = None;
                self.interrupted = None;
                if let Some(old) = self.current.take().filter(|old| old.id != item.id) {
                    self.remember(old);
                }
                self.playing = Some(track.download.clone());
                self.starved = false;
                let from = Duration::from_secs(from);
                crate::diag::note(format!("player: play \"{}\" ({}) from {} s", item.title, crate::diag::short(&item.id), from.as_secs()));
                *self.shared_current.lock().unwrap() = Some(item.id.clone());
                self.current = Some(item.clone());
                let started = match self.wake() {
                    Err(why) => Err(FailureKind::NoOutput(why)),
                    Ok(()) => self.start(track, from).map_err(FailureKind::Undecodable),
                };
                match started {
                    Ok(()) => crate::diag::note("player: started"),
                    Err(why) => {
                        // Nothing plays: the listener hears why instead of waiting.
                        self.fail(&item, why);
                        let mut state = self.state();
                        state.active = false;
                        state.loading = false;
                    }
                }
                self.told = Instant::now();
                let playing = self.state().active;
                tell(&self.notify, Some(&item), from.as_secs(), playing);
            }
            Command::Stop => {
                self.sink.stop();
                self.pending = None;
                self.parked_at = None;
                self.seek_wait = None;
                // The app picked another song and starts it itself.
                *self.shared_current.lock().unwrap() = None;
                let mut state = self.state();
                state.active = false;
                state.paused = false;
                state.loading = false;
                state.elapsed = 0;
            }
            Command::Toggle => {
                // Waiting for data counts as playing: a tap then pauses.
                let paused = !self.paused();
                self.set_paused(paused);
            }
            Command::SetPaused(paused) => self.set_paused(paused),
            Command::Volume(level) => {
                self.volume = level;
                self.sink.set_volume(audible(level));
            }
            Command::Seek(seconds) => self.seek(Duration::from_secs(seconds)),
            Command::Upcoming(items) => self.upcoming = items.into(),
            Command::Interrupted { call } => {
                crate::diag::note(format!("player: interrupted{}", if call { " by a call" } else { "" }));
                // A second one (Siri during a call) keeps what the first saw.
                if self.interrupted.is_none() {
                    let was_playing = self.wants_sound();
                    self.interrupted = Some(Interruption { since: Instant::now(), was_playing, call });
                }
                self.sink.pause();
                self.starved = false;
                self.state().paused = true;
                // iOS stopped the output; it opens again when music is wanted.
                self.release();
                self.tell_now();
            }
            Command::InterruptionEnded { resume } => {
                if let Some(interruption) = self.interrupted.take() {
                    let lasted = interruption.since.elapsed();
                    let goes_on = resume_after(interruption.was_playing, resume, lasted, interruption.call);
                    crate::diag::note(format!("player: interruption over after {} s, {}", lasted.as_secs(), if goes_on { "plays on" } else { "stays paused" }));
                    if goes_on {
                        self.set_paused(false);
                    }
                }
            }
            Command::Reopen => {
                crate::diag::note("player: media services reset, output reopens");
                // The old output went with the media services.
                let resume = self.wants_sound();
                self.release();
                if resume {
                    self.set_paused(false);
                }
            }
            Command::Setup(source, notify) => {
                self.source = Some(source);
                self.notify = Some(notify);
            }
            Command::Next => {
                if !self.upcoming.is_empty() {
                    if let Some(item) = self.current.take() {
                        self.remember(item);
                    }
                    self.state().paused = false;
                    self.interrupted = None;
                    self.advance(None);
                }
            }
            Command::Previous => {
                if self.position().as_secs() > 3 || self.history.is_empty() {
                    self.seek(Duration::ZERO);
                } else if let Some(previous) = self.history.pop() {
                    if let Some(item) = self.current.take() {
                        self.upcoming.push_front(item);
                    }
                    self.state().paused = false;
                    self.interrupted = None;
                    self.advance(Some(previous));
                }
            }
        }
    }

    /// After each command and every wake-up: start what loaded, keep the
    /// decoder fed, follow the song, and close the output when it is quiet.
    fn tick(&mut self) {
        if self.pending.is_some() {
            self.start_pending();
        } else {
            self.follow();
        }
        if self.wants_sound() {
            self.quiet_since = None;
        } else if self.output.is_some() {
            let since = *self.quiet_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= RELEASE_AFTER {
                self.release();
            }
        }
    }

    /// The song that is loading starts once enough is in, unless paused.
    fn start_pending(&mut self) {
        let Some((item, download)) = &self.pending else {
            return;
        };
        if self.paused() {
            return;
        }
        if let Some(error) = download.progress().3 {
            // It broke off: on to the one after.
            crate::diag::note(format!("player: \"{}\" broke off ({error}), on to the next", item.title));
            self.pending = None;
            self.advance(None);
            return;
        }
        if !ready(download, item.duration) {
            return;
        }
        let (item, download) = self.pending.take().unwrap();
        self.playing = Some(download.clone());
        self.starved = false;
        if let Err(why) = self.wake() {
            // No output to be had: paused, the listener can try again.
            self.fail(&item, FailureKind::NoOutput(why));
            self.pending = Some((item, download));
            self.set_paused(true);
            return;
        }
        if let Err(why) = self.start(Track::new(download), Duration::ZERO) {
            // Not playable: on to the next instead of silence.
            self.fail(&item, FailureKind::Undecodable(why));
            self.advance(None);
            return;
        }
        crate::diag::note(format!("player: on to \"{}\" ({})", item.title, crate::diag::short(&item.id)));
        self.state().loading = false;
        self.told = Instant::now();
        tell(&self.notify, Some(&item), 0, true);
    }

    /// While a song is loaded: pause before the decoder runs dry, keep the
    /// shared position up to date, move on at the end, fetch the next ahead.
    fn follow(&mut self) {
        let live = self.output.is_some();
        // A jump that waits for its part of the song: made once it is in.
        if let Some(to) = self.seek_wait.filter(|_| live) {
            if !self.reachable(to) {
                return;
            }
            self.seek_wait = None;
            let _ = self.sink.try_seek(to);
            crate::diag::note(format!("player: jumped to {} s once it was in", to.as_secs()));
            self.state().loading = false;
            if !self.paused() {
                self.sink.play();
            }
            self.tell_now();
        }
        // Pause before the decoder runs dry, resume once a few seconds are in.
        if let Some((ahead_bytes, done)) = self.playing.as_ref().filter(|_| live).map(|download| download.buffered()) {
            let active = self.state().active;
            if active && !done && !self.starved && !self.sink.is_paused() && ahead_bytes < LOW_WATER {
                self.sink.pause();
                self.starved = true;
                self.state().loading = true;
                crate::diag::note(format!("player: waits for data ({} KB ahead)", ahead_bytes / 1024));
                self.tell_now();
            } else if self.starved && (done || ahead_bytes >= HIGH_WATER) {
                self.sink.play();
                self.starved = false;
                self.state().loading = false;
                crate::diag::note("player: data in, plays on");
                self.tell_now();
            }
        }
        let state = *self.state();
        if !state.active {
            return;
        }
        let position = self.position();
        {
            let mut shared = self.state();
            shared.elapsed = position.as_secs();
            shared.position_ms = position.as_millis() as u64;
        }
        if !live {
            return;
        }
        if !state.paused && !self.starved && self.told.elapsed() >= TELL_EVERY {
            self.told = Instant::now();
            self.tell_now();
        }
        if self.sink.empty() {
            // It ran out: the next one, without waiting for the app.
            {
                let mut shared = self.state();
                shared.active = false;
                shared.paused = false;
            }
            if let Some(item) = self.current.take() {
                self.remember(item);
            }
            self.advance(None);
            return;
        }
        // Half a minute before the end, fetch the next one.
        let left = self.current.as_ref().map(|item| item.duration.saturating_sub(position.as_secs())).unwrap_or(u64::MAX);
        if left <= 30 {
            if let (Some(next), Some(source)) = (self.upcoming.front(), &self.source) {
                if self.ahead.as_ref().map(|(id, _)| id) != Some(&next.id) {
                    self.ahead = Some((next.id.clone(), source(&next.id)));
                }
            }
        }
    }

    /// The listener (or the lock screen) pauses or plays.
    fn set_paused(&mut self, paused: bool) {
        self.starved = false;
        if paused {
            self.sink.pause();
        } else {
            // The listener took over from an interruption.
            self.interrupted = None;
            if self.wake().is_err() {
                return;
            }
            // A jump still waiting for its part of the song plays from there.
            if self.seek_wait.is_none() {
                self.sink.play();
            }
        }
        self.state().paused = paused;
        self.tell_now();
    }

    /// Whether the part of the loaded song at `to` has arrived, with a
    /// margin. A jump past what arrived made the audio thread wait for the
    /// network inside the decoder, and this thread with it: the player took
    /// no command (no pause, no other song) until those bytes came, or for
    /// good when the connection was gone.
    fn reachable(&self, to: Duration) -> bool {
        let Some(download) = &self.playing else {
            return true;
        };
        let (have, total, done, _) = download.progress();
        if done {
            return true;
        }
        let duration = self.current.as_ref().map_or(0, |item| item.duration);
        match total {
            // Where `to` sits in the file, as if the bitrate were even, plus
            // a margin for uneven ones and for the decoder's look ahead.
            Some(total) if duration > 0 => {
                let at = (u128::from(total) * to.as_millis() / (u128::from(duration) * 1000)) as u64;
                have >= at.saturating_add(HIGH_WATER.max(total / 50))
            }
            // Without the size or the length nobody knows where it is.
            _ => false,
        }
    }

    /// Jump within the loaded song. With the output closed only the place
    /// changes; the song goes on from there when it plays again. A part that
    /// has not arrived yet is waited for, paused (`seek_wait`).
    fn seek(&mut self, to: Duration) {
        if !self.state().active {
            return;
        }
        if self.output.is_none() {
            self.parked_at = Some(to);
        } else if !self.reachable(to) {
            crate::diag::note(format!("player: jump to {} s waits for that part", to.as_secs()));
            self.seek_wait = Some(to);
            self.sink.pause();
            self.starved = false;
            self.state().loading = true;
        } else {
            self.seek_wait = None;
            if self.sink.try_seek(to).is_err() {
                return;
            }
            if !self.paused() && !self.starved {
                self.sink.play();
            }
            self.state().loading = false;
        }
        {
            let mut state = self.state();
            state.elapsed = to.as_secs();
            state.position_ms = to.as_millis() as u64;
        }
        self.tell_now();
    }

    /// Sound is wanted: open the output if it is closed (on the iPhone, take
    /// the audio session) and put the loaded song back in where it stopped,
    /// paused; the caller plays it. An error if there is no output to be had.
    fn wake(&mut self) -> Result<(), String> {
        if self.output.is_some() {
            return Ok(());
        }
        #[cfg(target_os = "ios")]
        crate::now_playing::activate_session();
        match rodio::OutputStreamBuilder::open_default_stream() {
            Ok(mut stream) => {
                stream.log_on_drop(false);
                self.sink.stop();
                self.sink = rodio::Sink::connect_new(stream.mixer());
                self.sink.set_volume(audible(self.volume));
                self.output = Some(stream);
                crate::diag::note("player: audio output open");
            }
            Err(error) => {
                crate::diag::note(format!("player: no audio output: {error}"));
                return Err(error.to_string());
            }
        }
        self.state().output = true;
        let parked = self.parked_at.take();
        if let (Some(at), Some(download)) = (parked, self.playing.clone()) {
            if self.state().active && self.load(Track::new(download)).is_ok() {
                if self.reachable(at) {
                    let _ = self.sink.try_seek(at);
                } else {
                    self.seek_wait = Some(at);
                    self.state().loading = true;
                }
            }
        }
        Ok(())
    }

    /// Close the output and give the audio back, keeping the place in the
    /// loaded song.
    fn release(&mut self) {
        if self.output.is_none() {
            return;
        }
        if self.parked_at.is_none() && self.state().active {
            self.parked_at = Some(self.seek_wait.take().unwrap_or_else(|| self.sink.get_pos()));
        }
        self.output = None;
        self.quiet_since = None;
        self.state().output = false;
        crate::diag::note("player: audio output closed");
        #[cfg(target_os = "ios")]
        crate::now_playing::deactivate_session();
    }

    /// A fresh sink on the open output with `track` in it, paused. An error
    /// if the song cannot be decoded.
    fn load(&mut self, track: Track) -> Result<(), String> {
        let Some(output) = &self.output else {
            return Err("no audio output".into());
        };
        self.sink.stop();
        self.sink = rodio::Sink::connect_new(output.mixer());
        self.sink.set_volume(audible(self.volume));
        self.sink.pause();
        // The length lets the decoder seek without reading to the end.
        let total = track.download.progress().1;
        let mut decoder = rodio::Decoder::builder().with_data(track).with_seekable(true);
        if let Some(total) = total {
            decoder = decoder.with_byte_len(total);
        }
        match decoder.build() {
            Ok(decoder) => {
                self.sink.append(decoder);
                Ok(())
            }
            Err(error) => {
                crate::diag::note(format!("player: cannot decode: {error}"));
                Err(error.to_string())
            }
        }
    }

    /// Play `track` from `from`; an error if it cannot be decoded.
    fn start(&mut self, track: Track, from: Duration) -> Result<(), String> {
        self.seek_wait = None;
        self.load(track)?;
        // Still paused: no sound from the start before the jump.
        let waits = !from.is_zero() && !self.reachable(from);
        if waits {
            self.seek_wait = Some(from);
        } else if !from.is_zero() {
            let _ = self.sink.try_seek(from);
        }
        if !waits {
            self.sink.play();
        }
        let mut state = self.state();
        state.active = true;
        state.paused = false;
        state.loading = waits;
        state.elapsed = from.as_secs();
        state.position_ms = from.as_millis() as u64;
        Ok(())
    }

    /// The listener hears that `item` could not be played, and why.
    fn fail(&self, item: &Item, why: FailureKind) {
        crate::diag::note(format!("player: cannot play \"{}\" ({}): {why:?}", item.title, crate::diag::short(&item.id)));
        *self.failed.lock().unwrap() = Some(Failure { title: item.title.clone(), why });
    }

    /// Move on to the next song (`next`, else the first upcoming): by itself
    /// at the end of one, or asked to. It loads; `tick` starts it.
    fn advance(&mut self, next: Option<Item>) {
        self.sink.stop();
        self.parked_at = None;
        self.seek_wait = None;
        let Some(next) = next.or_else(|| self.upcoming.pop_front()) else {
            self.current = None;
            *self.shared_current.lock().unwrap() = None;
            {
                let mut state = self.state();
                state.active = false;
                state.loading = false;
            }
            tell(&self.notify, None, 0, false);
            return;
        };
        let download = match self.ahead.take() {
            Some((id, download)) if id == next.id => download,
            _ => match &self.source {
                Some(source) => source(&next.id),
                None => return,
            },
        };
        *self.shared_current.lock().unwrap() = Some(next.id.clone());
        {
            let mut state = self.state();
            state.active = false;
            state.loading = true;
            state.elapsed = 0;
        }
        tell(&self.notify, Some(&next), 0, false);
        self.current = Some(next.clone());
        self.pending = Some((next, download));
    }

    /// What played before is where "previous" on the lock screen goes.
    fn remember(&mut self, item: Item) {
        self.history.push(item);
        if self.history.len() > 200 {
            self.history.remove(0);
        }
    }

    /// The lock screen hears what plays, how far in, and whether it moves.
    fn tell_now(&self) {
        let state = *self.state();
        let moving = state.active && !state.paused && !self.starved;
        tell(&self.notify, self.current.as_ref(), self.position().as_secs(), moving);
    }
}

/// Silent test runs: `--muted` on the command line (also as an iOS launch
/// argument) or `KLANG_MUTED=1` play everything at volume 0.
pub fn muted() -> bool {
    static MUTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *MUTED.get_or_init(|| {
        std::env::args().any(|arg| arg == "--muted")
            || std::env::var("KLANG_MUTED").is_ok_and(|value| !value.is_empty() && value != "0")
    })
}

fn audible(volume: f32) -> f32 {
    if muted() { 0.0 } else { volume }
}

fn tell(notify: &Option<Notify>, item: Option<&Item>, elapsed: u64, playing: bool) {
    if let Some(notify) = notify {
        notify(item, elapsed, playing);
    }
}

/// Below this many bytes ahead of the decoder the song pauses to wait
/// (about 2 s at 320 kbit/s); it goes on once HIGH_WATER are in.
const LOW_WATER: u64 = 80 * 1024;
const HIGH_WATER: u64 = 320 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interruptions_resume_only_music_that_was_playing() {
        let short = Duration::from_secs(20);
        let long = Duration::from_secs(20 * 60);
        // Paused, then another app's audio came and went: stays paused.
        assert!(!resume_after(false, true, short, false));
        // Playing, then Siri or a voice message: goes on.
        assert!(resume_after(true, true, short, false));
        // Playing, then twenty minutes of a video: stays quiet.
        assert!(!resume_after(true, true, long, false));
        // Playing, then a long call: goes on.
        assert!(resume_after(true, true, long, true));
        // iOS says not to.
        assert!(!resume_after(true, false, short, true));
    }

    /// `seconds` of a quiet tone as a WAV file.
    fn tone_wav(seconds: u32, rate: u32, channels: u16) -> Vec<u8> {
        let frames = rate * seconds;
        let data = frames * u32::from(channels) * 2;
        let mut wav = Vec::with_capacity(44 + data as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&channels.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        wav.extend_from_slice(&(channels * 2).to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data.to_le_bytes());
        for frame in 0..frames {
            let sample = ((frame as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 300.0) as i16;
            for _ in 0..channels {
                wav.extend_from_slice(&sample.to_le_bytes());
            }
        }
        wav
    }

    /// `seconds` of a quiet tone, fully downloaded.
    fn tone(seconds: u32) -> Arc<Download> {
        let wav = tone_wav(seconds, 44_100, 2);
        let download = Download::new();
        download.set_total(wav.len() as u64);
        download.push(&wav);
        download.finish(None);
        download
    }

    fn wait_for(player: &Player, what: &str, check: impl Fn(&PlayerState) -> bool) -> PlayerState {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let state = player.state();
            if check(&state) {
                return state;
            }
            assert!(Instant::now() < until, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Plays on this machine's audio output at volume 0 (never a sound), as
    /// the iPhone's interruption and lock screen callbacks drive it. Skipped
    /// where there is no audio output.
    #[test]
    fn output_closes_when_quiet_and_paused_music_stays_paused() {
        std::env::set_var("KLANG_MUTED", "1");
        if rodio::OutputStreamBuilder::open_default_stream().is_err() {
            eprintln!("no audio output here: skipped");
            return;
        }
        let player = Player::spawn();
        player.set_volume(0.0);
        let control = player.handle();
        let item = Item { id: "tone".into(), title: "Tone".into(), duration: 20, ..Item::default() };
        player.play(tone(20), item, 0);
        wait_for(&player, "playing", |s| s.active && !s.paused && s.output && s.position_ms > 300);

        // Paused: the output closes after a while and the place is kept.
        control.send(Command::SetPaused(true));
        let at = wait_for(&player, "paused", |s| s.paused).position_ms;
        let closed = wait_for(&player, "the output to close", |s| !s.output);
        assert!(closed.active && closed.paused);
        assert!(closed.position_ms.abs_diff(at) < 150, "kept {} ms, paused at {at} ms", closed.position_ms);

        // A seek while closed only moves the place.
        control.send(Command::Seek(2));
        let moved = wait_for(&player, "the seek", |s| s.elapsed == 2);
        assert!(!moved.output);

        // Play opens it again and goes on from there, not from the start.
        control.send(Command::SetPaused(false));
        wait_for(&player, "playing again", |s| s.output && !s.paused);
        thread::sleep(Duration::from_millis(300));
        let again = player.state();
        assert!(again.position_ms >= 2000, "went on at {} ms instead of 2000", again.position_ms);

        // Playing, a short interruption with "resume": it goes on.
        control.send(Command::Interrupted { call: false });
        let interrupted = wait_for(&player, "the interruption", |s| s.paused && !s.output);
        assert!(interrupted.active);
        control.send(Command::InterruptionEnded { resume: true });
        wait_for(&player, "playing after the interruption", |s| s.output && !s.paused);

        // Paused by the listener, then another app's audio comes and goes
        // with "resume": klang stays paused and keeps the output closed.
        control.send(Command::SetPaused(true));
        control.send(Command::Interrupted { call: false });
        control.send(Command::InterruptionEnded { resume: true });
        thread::sleep(Duration::from_millis(400));
        let after = player.state();
        assert!(after.paused, "paused music started by itself after an interruption");
        assert!(!after.output, "the output opened again for nothing");

        // Taken back from a speaker: the song starts where the speaker was.
        let item = Item { id: "taken".into(), title: "Taken back".into(), duration: 20, ..Item::default() };
        player.play(tone(20), item, 12);
        let taken = wait_for(&player, "the song taken back", |s| s.active && !s.paused && s.output && s.position_ms > 0);
        assert!(taken.position_ms >= 12_000, "started at {} ms instead of 12000", taken.position_ms);
    }

    /// Jeremy's "it stops until I restart the app" (6 Dec): a jump to a part of the
    /// song that has not arrived, while the connection hangs, made the
    /// decoder wait for the network on the audio thread, and the player
    /// thread waited for the decoder. No pause, no other song, nothing
    /// worked until those bytes came. Now the jump waits for its part and
    /// the player keeps listening.
    #[test]
    fn a_jump_past_the_download_does_not_freeze_the_player() {
        std::env::set_var("KLANG_MUTED", "1");
        if rodio::OutputStreamBuilder::open_default_stream().is_err() {
            eprintln!("no audio output here: skipped");
            return;
        }
        let player = Player::spawn();
        player.set_volume(0.0);
        // Two minutes at 22 kHz mono (5 MB), of which only the first 1.5 MB arrive.
        let wav = tone_wav(120, 22_050, 1);
        let download = Download::new();
        download.set_total(wav.len() as u64);
        download.push(&wav[..1_500_000]);
        let item = Item { id: "slow".into(), title: "Slow".into(), duration: 120, ..Item::default() };
        player.play(download.clone(), item, 0);
        wait_for(&player, "playing", |s| s.active && !s.paused && s.position_ms > 200);

        // Jump to 1:40, far past what is in, then pick another song: it
        // plays at once (it waited forever before).
        player.seek(100);
        thread::sleep(Duration::from_millis(300));
        let other = Item { id: "other".into(), title: "Other".into(), duration: 20, ..Item::default() };
        player.play(tone(20), other, 0);
        wait_for(&player, "the other song (the player froze)", |s| s.active && !s.paused && !s.loading && s.position_ms > 300);
        assert_eq!(player.current().as_deref(), Some("other"));

        // Back to the slow one, jump again; once the rest arrives it plays from there.
        let item = Item { id: "slow".into(), title: "Slow".into(), duration: 120, ..Item::default() };
        player.play(download.clone(), item, 0);
        wait_for(&player, "the slow song again", |s| s.active && s.position_ms > 100);
        player.seek(100);
        let waiting = wait_for(&player, "the jump to wait for its part", |s| s.loading && s.elapsed == 100);
        assert!(waiting.active);
        download.push(&wav[1_500_000..]);
        download.finish(None);
        let there = wait_for(&player, "the jump once the data is in", |s| !s.loading && s.position_ms > 100_200);
        assert!(there.position_ms < 110_000, "plays from 1:40, at {} ms", there.position_ms);
    }

    /// A file the decoder cannot read is reported, not waited for.
    #[test]
    fn a_song_that_cannot_be_decoded_is_reported() {
        std::env::set_var("KLANG_MUTED", "1");
        if rodio::OutputStreamBuilder::open_default_stream().is_err() {
            eprintln!("no audio output here: skipped");
            return;
        }
        let player = Player::spawn();
        player.set_volume(0.0);
        let broken = Download::new();
        broken.set_total(4096);
        broken.push(&[0x42; 4096]);
        broken.finish(None);
        player.play(broken, Item { id: "x".into(), title: "Kaputt".into(), duration: 100, ..Item::default() }, 0);
        let until = Instant::now() + Duration::from_secs(5);
        let failure = loop {
            if let Some(failure) = player.take_failure() {
                break failure;
            }
            assert!(Instant::now() < until, "no failure reported");
            thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(failure.title, "Kaputt");
        assert!(matches!(failure.why, FailureKind::Undecodable(_)));
        let state = player.state();
        assert!(!state.active && !state.loading);
    }
}

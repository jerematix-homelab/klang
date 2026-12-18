//! Songs kept on the device, to play without a connection: the original
//! files in the app's data directory plus an index of what each one is.
//! One worker fetches them one after another.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

use serde::{Deserialize, Serialize};

use crate::api::{Client, Song};

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    song: Song,
    bytes: u64,
    /// Seconds since 1970, for "newest first".
    added: u64,
}

#[derive(Default)]
struct State {
    /// What is on the device, by song id.
    index: BTreeMap<String, Entry>,
    /// Waiting to be fetched, with the client to fetch them with.
    queue: VecDeque<(Song, Arc<Client>)>,
    /// The one being fetched right now.
    current: Option<String>,
    /// The last failure, for the status line.
    error: Option<String>,
}

pub struct Offline {
    dir: PathBuf,
    state: Mutex<State>,
    more: Condvar,
    /// Called when something changed, to draw again.
    repaint: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Offline {
    pub fn open(dir: PathBuf) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&dir);
        let index: BTreeMap<String, Entry> = std::fs::read_to_string(dir.join("index.json"))
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        // An entry whose file is gone (the system cleared it) is not on the device.
        let index = index.into_iter().filter(|(id, _)| dir.join(file_name(id)).exists()).collect();
        let offline = Arc::new(Self {
            dir,
            state: Mutex::new(State { index, ..Default::default() }),
            more: Condvar::new(),
            repaint: Mutex::new(None),
        });
        let worker = offline.clone();
        std::thread::spawn(move || worker.work());
        offline
    }

    pub fn on_change(&self, repaint: impl Fn() + Send + 'static) {
        *self.repaint.lock().unwrap() = Some(Box::new(repaint));
    }

    /// The file of a song that is on the device.
    pub fn file(&self, song_id: &str) -> Option<PathBuf> {
        self.state.lock().unwrap().index.contains_key(song_id).then(|| self.dir.join(file_name(song_id)))
    }

    pub fn has(&self, song_id: &str) -> bool {
        self.state.lock().unwrap().index.contains_key(song_id)
    }

    /// Waiting or being fetched.
    pub fn pending(&self, song_id: &str) -> bool {
        let state = self.state.lock().unwrap();
        state.current.as_deref() == Some(song_id) || state.queue.iter().any(|(song, _)| song.id == song_id)
    }

    /// (songs waiting including the current one, last error).
    pub fn progress(&self) -> (usize, Option<String>) {
        let state = self.state.lock().unwrap();
        (state.queue.len() + state.current.is_some() as usize, state.error.clone())
    }

    /// Everything on the device, newest first.
    pub fn songs(&self) -> Vec<Song> {
        let state = self.state.lock().unwrap();
        let mut entries: Vec<&Entry> = state.index.values().collect();
        entries.sort_by(|a, b| b.added.cmp(&a.added).then(a.song.album.cmp(&b.song.album)).then(a.song.track.cmp(&b.song.track)));
        entries.into_iter().map(|entry| entry.song.clone()).collect()
    }

    /// Bytes on the device.
    pub fn size(&self) -> u64 {
        self.state.lock().unwrap().index.values().map(|entry| entry.bytes).sum()
    }

    /// Fetch these songs to the device; those already there or waiting are skipped.
    pub fn add(&self, client: Arc<Client>, songs: &[Song]) {
        let mut state = self.state.lock().unwrap();
        state.error = None;
        for song in songs {
            let known = state.index.contains_key(&song.id)
                || state.current.as_deref() == Some(song.id.as_str())
                || state.queue.iter().any(|(queued, _)| queued.id == song.id);
            if !known {
                state.queue.push_back((song.clone(), client.clone()));
            }
        }
        drop(state);
        self.more.notify_all();
        self.changed();
    }

    /// Take songs off the device (and out of the queue).
    pub fn remove(&self, song_ids: &[String]) {
        let mut state = self.state.lock().unwrap();
        state.queue.retain(|(song, _)| !song_ids.contains(&song.id));
        for id in song_ids {
            if state.index.remove(id).is_some() {
                let _ = std::fs::remove_file(self.dir.join(file_name(id)));
            }
        }
        self.save(&state);
        drop(state);
        self.changed();
    }

    fn work(self: Arc<Self>) {
        loop {
            let (song, client) = {
                let mut state = self.state.lock().unwrap();
                loop {
                    if let Some(next) = state.queue.pop_front() {
                        state.current = Some(next.0.id.clone());
                        break next;
                    }
                    state = self.more.wait(state).unwrap();
                }
            };
            self.changed();
            let path = self.dir.join(file_name(&song.id));
            crate::diag::note(format!("offline: fetch \"{}\" ({})", song.title, crate::diag::short(&song.id)));
            let began = std::time::Instant::now();
            let result = client.download_file(&song.id, &path);
            let mut state = self.state.lock().unwrap();
            state.current = None;
            match &result {
                Ok(bytes) => crate::diag::note(format!("offline: \"{}\" on the device, {} KB in {:.1} s", song.title, bytes / 1024, began.elapsed().as_secs_f32())),
                Err(error) => crate::diag::note(format!("offline: \"{}\" failed: {error}", song.title)),
            }
            match result {
                Ok(bytes) => {
                    let added = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    state.index.insert(song.id.clone(), Entry { song, bytes, added });
                    self.save(&state);
                }
                Err(error) => state.error = Some(format!("{}: {error}", song.title)),
            }
            drop(state);
            self.changed();
        }
    }

    fn save(&self, state: &State) {
        if let Ok(raw) = serde_json::to_string(&state.index) {
            let path = self.dir.join("index.json");
            let partial = path.with_extension("partial");
            if std::fs::write(&partial, raw).is_ok() {
                let _ = std::fs::rename(&partial, &path);
            }
        }
    }

    fn changed(&self) {
        if let Some(repaint) = self.repaint.lock().unwrap().as_ref() {
            repaint();
        }
    }
}

fn file_name(song_id: &str) -> String {
    // Song ids are server ids; keep only what is safe in a file name.
    let safe: String = song_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    format!("{safe}.audio")
}

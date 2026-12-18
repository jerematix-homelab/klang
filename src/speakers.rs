//! Speakers: Echos (or other speakers) through the optional `/klang-echo/`
//! extension beside the music server, behind the same gate as Navidrome.
//! klang hands it the song ids; the speaker then streams from the server
//! itself, so the music does not go through this device. No extra login: the
//! server's gate credentials go along. The HTTP contract is in the README.

use serde_json::{json, Value};

/// A status question gets this long: they come every few seconds, and an
/// unreachable server must not pile up waiting requests.
const ASK_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// A speaker that has run this far past the end of its song is not playing
/// it, whatever the server says: an Echo that went offline (power, Wi-Fi)
/// sends no "stopped", and the server counts the position on for ever.
const PAST_THE_END_MS: u64 = 60_000;

/// Whether a session can still be going: not far past its song's end.
pub fn live(song: &crate::api::Song, position_ms: u64) -> bool {
    song.duration == 0 || position_ms <= song.duration * 1000 + PAST_THE_END_MS
}

/// The session this device follows while it plays nothing itself: the first
/// speaker playing a song that can still be going, except the one the music
/// was taken back from (`released`).
pub fn to_follow(
    sessions: Vec<(Speaker, crate::api::Song, u64, bool)>,
    released: Option<&str>,
) -> Option<(Speaker, crate::api::Song, u64, bool)> {
    sessions
        .into_iter()
        .find(|(speaker, song, position, playing)| *playing && live(song, *position) && released != Some(speaker.id.as_str()))
}

/// Whether `speaker` still plays in these sessions; once it does not, it may
/// be followed again.
pub fn still_playing(sessions: &[(Speaker, crate::api::Song, u64, bool)], speaker: &str) -> bool {
    sessions.iter().any(|(on, song, position, playing)| on.id == speaker && *playing && live(song, *position))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Speaker {
    pub id: String,
    pub name: String,
    /// "alexa" for now.
    pub kind: String,
}

/// What a speaker that already plays can be told.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Pause,
    Resume,
    Next,
    Previous,
    Volume(f32),
    /// Milliseconds into the current song.
    Seek(u64),
}

pub struct Echos {
    base: String,
    client: std::sync::Arc<crate::api::Client>,
}

impl Echos {
    pub fn new(client: std::sync::Arc<crate::api::Client>) -> Self {
        Self { base: client.base(), client }
    }

    fn url(&self, path: &str) -> String {
        format!("{}/klang-echo/{path}", self.base)
    }

    /// The Echos the server knows.
    pub fn speakers(&self) -> Result<Vec<Speaker>, String> {
        let value = self.client.gate_json(self.client.get(&self.url("speakers")))?;
        Ok(value
            .as_array()
            .into_iter()
            .flatten()
            .map(|speaker| Speaker {
                id: string(speaker, "id"),
                name: string(speaker, "name"),
                kind: string(speaker, "kind"),
            })
            .filter(|speaker| !speaker.id.is_empty())
            .collect())
    }

    /// Play these songs, in order, on `speaker`; the first from `offset_ms`.
    pub fn play(&self, speaker: &Speaker, song_ids: &[String], offset_ms: u64) -> Result<(), String> {
        let body = json!({ "device": speaker.id, "song_ids": song_ids, "offset_ms": offset_ms });
        self.client.gate_json(self.client.post(&self.url("play")).json(&body)).map(|_| ())
    }

    /// What `speaker` plays now: the song, milliseconds in, playing; None when idle.
    pub fn status(&self, speaker: &Speaker) -> Result<Option<(crate::api::Song, u64, bool)>, String> {
        let url = format!("{}?device={}", self.url("status"), speaker.id);
        let value = self.client.gate_json(self.client.get(&url).timeout(ASK_WITHIN))?;
        Ok(session(&value))
    }

    /// Every speaker klang plays on now (also when started by voice).
    pub fn sessions(&self) -> Result<Vec<(Speaker, crate::api::Song, u64, bool)>, String> {
        let value = self.client.gate_json(self.client.get(&self.url("status")).timeout(ASK_WITHIN))?;
        Ok(value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|one| {
                let (song, position, playing) = session(one)?;
                let speaker = Speaker { id: string(one, "device"), name: string(one, "name"), kind: "alexa".into() };
                (!speaker.id.is_empty()).then_some((speaker, song, position, playing))
            })
            .collect())
    }

    pub fn control(&self, speaker: &Speaker, control: Control) -> Result<(), String> {
        let (action, volume) = match control {
            Control::Pause => ("pause", None),
            Control::Resume => ("resume", None),
            Control::Next => ("next", None),
            Control::Previous => ("previous", None),
            Control::Volume(level) => ("volume", Some(level)),
            Control::Seek(_) => ("seek", None),
        };
        let position = match control {
            Control::Seek(ms) => Some(ms),
            _ => None,
        };
        let body = json!({ "device": speaker.id, "action": action, "volume": volume, "position_ms": position });
        self.client.gate_json(self.client.post(&self.url("control")).json(&body)).map(|_| ())
    }
}

/// A status answer as song, milliseconds in, playing; None when nothing plays.
fn session(value: &Value) -> Option<(crate::api::Song, u64, bool)> {
    let id = string(value, "song_id");
    if id.is_empty() {
        return None;
    }
    let number = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
    let song = crate::api::Song {
        id,
        title: string(value, "title"),
        artist: string(value, "artist"),
        album: string(value, "album"),
        cover_art: string(value, "cover_art"),
        duration: number("duration"),
        album_id: string(value, "album_id"),
        artist_id: string(value, "artist_id"),
        ..Default::default()
    };
    let playing = value.get("playing").and_then(Value::as_bool).unwrap_or(false);
    Some((song, number("position_ms"), playing))
}

fn string(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Song;

    fn session(speaker: &str, duration: u64, position_ms: u64, playing: bool) -> (Speaker, Song, u64, bool) {
        let speaker = Speaker { id: speaker.into(), name: speaker.into(), kind: "alexa".into() };
        let song = Song { id: format!("{}-song", speaker.id), duration, ..Song::default() };
        (speaker, song, position_ms, playing)
    }

    #[test]
    fn an_echo_long_past_its_song_is_not_followed() {
        // Offline for an hour, the server still says "playing" at 63 minutes into a 3-minute song.
        let stale = session("kitchen", 180, 63 * 60_000, true);
        assert!(to_follow(vec![stale.clone()], None).is_none());
        assert!(!still_playing(&[stale], "kitchen"));
        // A little past the end is the next song starting.
        assert!(to_follow(vec![session("kitchen", 180, 200_000, true)], None).is_some());
        // Unknown length: trust it.
        assert!(to_follow(vec![session("kitchen", 0, 63 * 60_000, true)], None).is_some());
    }

    #[test]
    fn the_echo_taken_back_from_stays_released_while_it_plays() {
        let kitchen = session("kitchen", 180, 30_000, true);
        let bath = session("bath", 180, 30_000, true);
        assert!(to_follow(vec![kitchen.clone()], Some("kitchen")).is_none());
        // Another Echo that plays is still followed.
        assert_eq!(to_follow(vec![kitchen.clone(), bath], Some("kitchen")).map(|s| s.0.id), Some("bath".into()));
        // Paused or gone: it counts again.
        assert!(still_playing(&[kitchen], "kitchen"));
        assert!(!still_playing(&[session("kitchen", 180, 30_000, false)], "kitchen"));
        assert!(!still_playing(&[], "kitchen"));
    }
}

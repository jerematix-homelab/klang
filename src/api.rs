//! Subsonic/Navidrome client: requests, auth and the small data model.
//!
//! Two auth layers are supported because the server may sit behind a reverse
//! proxy that asks for its own credentials:
//!   * the Subsonic token (`t`/`s` from the password) - Navidrome's own login,
//!   * optional static headers of any name (e.g. `X-Api-Key`) and/or HTTP
//!     Basic for the proxy.
//!
//! Or, when the server offers it, one account for both: an OpenID Connect
//! sign-in whose Bearer token goes on every request (see `auth`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::i18n::{prefixed, t, Key};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub base: String,
    pub user: String,
    pub password: String,
    /// Extra headers sent with every request, for the gate in front of the
    /// server: `X-Api-Key`, a Cloudflare Access token, whatever it asks for.
    pub headers: Vec<Header>,
    /// The single `X-Api-Key` of older settings files; moved into `headers` on load.
    #[serde(skip_serializing)]
    pub api_key: String,
    /// Optional HTTP Basic pair for the same gate.
    pub basic_user: String,
    pub basic_password: String,
    /// Offer what the library lacks from the catalogue, fetched to the server
    /// by the optional `klang-requests` extension. On unless switched off; the
    /// old key `downloads` defaulted to off, so it is renamed.
    #[serde(rename = "server_downloads", default = "on")]
    pub downloads: bool,
    /// English, German, or whatever the system speaks.
    pub language: crate::i18n::Choice,
    /// Signed in with the server's account instead of the password: its
    /// tokens. `user` is then the Navidrome user the server named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<crate::auth::Account>,
}

fn on() -> bool {
    true
}

/// One header sent to the gate on every request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub name: String,
    pub value: String,
}

impl Settings {
    /// Bring an older settings file up to date: its `api_key` becomes a header.
    pub fn migrate(&mut self) {
        let key = std::mem::take(&mut self.api_key);
        if !key.is_empty() && !self.headers.iter().any(|header| header.name.eq_ignore_ascii_case("x-api-key")) {
            self.headers.push(Header {
                name: "X-Api-Key".into(),
                value: key,
            });
        }
    }

    /// Whether any gate credentials are set.
    pub fn has_gate(&self) -> bool {
        self.headers.iter().any(|header| !header.value.is_empty()) || !self.basic_user.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub album_count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub cover_art: String,
    pub year: Option<i64>,
    pub song_count: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_art: String,
    pub duration: u64,
    pub track: u64,
    /// Hearted on the server (Subsonic "star"), so every client sees it.
    pub starred: bool,
    /// How often it was played to the end, counted on the server.
    pub play_count: u64,
    /// Where it belongs, for "Zum Album" and "Zum Künstler".
    pub album_id: String,
    pub artist_id: String,
}

/// A song's words: timed lines when there are, else plain ones.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Lyrics {
    /// (milliseconds from the start, line), in order.
    pub synced: Vec<(u64, String)>,
    pub plain: Vec<String>,
    /// "Navidrome" or "LRCLIB".
    pub source: String,
}

impl Lyrics {
    pub fn is_empty(&self) -> bool {
        self.synced.is_empty() && self.plain.is_empty()
    }
}

/// "[01:23.45] words" lines into (ms, words).
fn parse_lrc(text: &str) -> Vec<(u64, String)> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut stamps = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let stamp = &stripped[..end];
            rest = stripped[end + 1..].trim_start();
            let Some((minutes, seconds)) = stamp.split_once(':') else { continue };
            let (Ok(minutes), Ok(seconds)) = (minutes.parse::<u64>(), seconds.parse::<f64>()) else { continue };
            stamps.push(minutes * 60_000 + (seconds * 1000.0) as u64);
        }
        for stamp in stamps {
            lines.push((stamp, rest.to_owned()));
        }
    }
    lines.sort_by_key(|(at, _)| *at);
    lines
}

/// A track from the streaming catalogue, maybe not in the library yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CatalogueTrack {
    /// Deezer's ids, to open the album page.
    pub id: u64,
    pub album_id: u64,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub cover: String,
    pub duration: u64,
}

/// An artist from the streaming catalogue.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CatalogueArtist {
    /// Deezer's id, to open the artist page.
    pub id: u64,
    pub name: String,
    pub picture: String,
    pub fans: u64,
}

/// An album from the streaming catalogue.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CatalogueAlbum {
    pub id: u64,
    pub title: String,
    pub artist: String,
    pub cover: String,
    /// "2019", or empty.
    pub year: String,
    /// "album", "single", "ep", "compile".
    pub kind: String,
}

/// An artist page from the catalogue: best-known songs and every release.
#[derive(Clone, Debug, Default)]
pub struct CatalogueArtistPage {
    pub id: u64,
    pub name: String,
    pub picture: String,
    pub fans: u64,
    pub top: Vec<CatalogueTrack>,
    pub albums: Vec<CatalogueAlbum>,
}

/// An album page from the catalogue with all its tracks.
#[derive(Clone, Debug, Default)]
pub struct CatalogueAlbumPage {
    pub album: CatalogueAlbum,
    pub artist_id: u64,
    pub tracks: Vec<CatalogueTrack>,
}

fn catalogue_track(hit: &Value) -> CatalogueTrack {
    CatalogueTrack {
        id: number(hit.get("id")),
        album_id: number(hit.pointer("/album/id")),
        artist: text(hit.pointer("/artist/name")),
        title: text(hit.get("title")),
        album: text(hit.pointer("/album/title")),
        cover: text(hit.pointer("/album/cover_medium")),
        duration: number(hit.get("duration")),
    }
}

#[derive(Clone, Debug, Default)]
pub struct CatalogueHit {
    pub artists: Vec<CatalogueArtist>,
    pub tracks: Vec<CatalogueTrack>,
}

/// One wish sent to the server's `klang-requests` extension and how far it got.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    pub id: String,
    /// "track" or "artist".
    pub kind: String,
    /// "queued", "loading", "done" or "failed".
    pub state: String,
    pub detail: String,
    pub artist: String,
    pub title: String,
    pub name: String,
}

impl Request {
    fn from(value: &Value) -> Self {
        Self {
            id: text(value.get("id")),
            kind: text(value.get("kind")),
            state: text(value.get("state")),
            detail: text(value.get("detail")),
            artist: text(value.get("artist")),
            title: text(value.get("title")),
            name: text(value.get("name")),
        }
    }

    pub fn pending(&self) -> bool {
        self.state == "queued" || self.state == "loading"
    }
}

/// A place played from lately: an album, playlist, artist or the favourites.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recent {
    /// "album", "playlist", "artist" or "favorites".
    pub kind: String,
    pub id: String,
    pub name: String,
    /// Texture key of its picture (a cover id or a catalogue/artist key).
    pub cover: String,
}

/// The key a wish is filed under: artist and title, or the artist alone.
/// A podcast: its feed is its identity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Podcast {
    pub feed: String,
    pub title: String,
    pub author: String,
    pub picture: String,
}

impl From<&Value> for Podcast {
    fn from(value: &Value) -> Self {
        Self {
            feed: text(value.get("feed")),
            title: text(value.get("title")),
            author: text(value.get("author")),
            picture: text(value.get("picture")),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Episode {
    pub guid: String,
    pub title: String,
    /// Seconds since 1970.
    pub date: i64,
    pub duration: u64,
    /// "", "queued", "loading", "done" or "failed".
    pub state: String,
}

#[derive(Clone, Debug, Default)]
pub struct PodcastPage {
    pub podcast: Podcast,
    pub description: String,
    pub subscribed: bool,
    pub auto: bool,
    pub episodes: Vec<Episode>,
}

impl From<&Value> for PodcastPage {
    fn from(value: &Value) -> Self {
        let flag = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(false);
        Self {
            podcast: Podcast::from(value),
            description: text(value.get("description")),
            subscribed: flag("subscribed"),
            auto: flag("auto"),
            episodes: value
                .get("episodes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|episode| Episode {
                    guid: text(episode.get("guid")),
                    title: text(episode.get("title")),
                    date: episode.get("date").and_then(Value::as_f64).unwrap_or(0.0) as i64,
                    duration: episode.get("duration").and_then(Value::as_u64).unwrap_or(0),
                    state: text(episode.get("state")),
                })
                .collect(),
        }
    }
}

/// The single names in an artist credit like "Schur • Andrew Schur" or
/// "A feat. B & C"; the whole credit when there is nothing to split.
pub fn credited(artist: &str) -> Vec<&str> {
    let mut names = vec![artist];
    for separator in [" • ", " · ", ", ", " & ", " feat. ", " feat ", " ft. ", " x ", " / ", "; "] {
        names = names.into_iter().flat_map(|name| name.split(separator)).collect();
    }
    names.into_iter().map(str::trim).filter(|name| !name.is_empty()).collect()
}

pub fn wish_key(artist: &str, title: &str) -> String {
    let title = &unsanitized(title);
    format!("{}|{}{}", loose(artist), loose(&bare_title(title)), version_marks(title))
}

/// Downloaded files are named "Cocoon _Live From Vienna_" (no parentheses in
/// file names), and a tag can carry that name: read " _…_" as " (…)" again,
/// so the live take is not taken for the studio song. A lone "_" as in
/// "Oh_ Darling" stays.
fn unsanitized(title: &str) -> String {
    if !title.contains(" _") {
        return title.to_owned();
    }
    let mut out = String::with_capacity(title.len());
    let mut open = false;
    let mut previous = ' ';
    for c in title.chars() {
        match c {
            '_' if !open && previous == ' ' => {
                open = true;
                out.push('(');
            }
            '_' if open => {
                open = false;
                out.push(')');
            }
            _ => out.push(c),
        }
        previous = c;
    }
    out
}

/// What makes a recording another version, as "+live" or "+remix": only
/// what stands next to the song's own name counts, so "Synchronize (Live From
/// Vienna)" and "Tainted Love - FM4 Session" are live, "Live Forever" is the
/// studio song. A live take is never the studio song. The server's importer
/// uses the same words (playlist-import/import.py, `marks`).
fn version_marks(title: &str) -> String {
    const WORDS: [&str; 25] = [
        "live", "session", "unplugged", "concert", "rockpalast", "remix", "acoustic", "akustik", "demo",
        "instrumental", "reprise", "rework", "bootleg", "slowed", "nightcore", "karaoke", "acapella", "orchestral",
        "symphonic", "cover", "vip", "hardtekk", "tekk", "hardstyle", "mashup",
    ];
    let split = |text: &str| -> Vec<String> {
        text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
    };
    let mut words = split(title);
    // The song's own name is not a version: take it out once.
    let name = split(&bare_title(title));
    if !name.is_empty() {
        if let Some(start) = (0..=words.len().saturating_sub(name.len())).find(|&i| words.get(i..i + name.len()) == Some(&name[..])) {
            words.drain(start..start + name.len());
        }
    }
    let mut found: Vec<&str> = WORDS
        .iter()
        .copied()
        .filter(|word| words.iter().any(|w| w == word))
        .map(|word| if matches!(word, "session" | "unplugged" | "concert" | "rockpalast") { "live" } else { word })
        .collect();
    if words.windows(2).any(|pair| pair[0] == "sped" && pair[1] == "up") {
        found.push("spedup");
    }
    if words.windows(2).any(|pair| pair[0] == "a" && pair[1] == "cappella") || words.iter().any(|w| w == "acappella") {
        found.push("acapella");
    }
    found.sort_unstable();
    found.dedup();
    found.iter().map(|word| format!("+{word}")).collect()
}

/// The optional services next to Navidrome, on the same address and behind
/// the same gate (see the README for their HTTP contracts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extensions {
    /// `{base}/klang-requests/`: fetch missing music to the server, shared play history.
    pub requests: bool,
    /// `{base}/klang-echo/`: play on speakers (Alexa) that stream from the server.
    pub echo: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub song_count: usize,
    pub cover_art: String,
    /// The Navidrome user it belongs to: others' public playlists are listed too.
    pub owner: String,
}

impl Playlist {
    /// Whether it is `me`'s (Navidrome user names, any case); one without an owner counts as mine.
    pub fn is_mine(&self, me: &str) -> bool {
        self.owner.trim().is_empty() || self.owner.trim().to_lowercase() == me.trim().to_lowercase()
    }
}

/// Playlists split into `me`'s and, per other owner (by name, any case),
/// theirs; each keeps the server's order.
pub fn by_owner(playlists: &[Playlist], me: &str) -> (Vec<Playlist>, Vec<(String, Vec<Playlist>)>) {
    let mut mine = Vec::new();
    let mut others: Vec<(String, Vec<Playlist>)> = Vec::new();
    for playlist in playlists {
        if playlist.is_mine(me) {
            mine.push(playlist.clone());
            continue;
        }
        let owner = playlist.owner.trim();
        match others.iter_mut().find(|(name, _)| name.to_lowercase() == owner.to_lowercase()) {
            Some((_, list)) => list.push(playlist.clone()),
            None => others.push((owner.to_owned(), vec![playlist.clone()])),
        }
    }
    others.sort_by_key(|(name, _)| name.to_lowercase());
    (mine, others)
}

#[derive(Clone, Debug, Default)]
pub struct SearchHit {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub songs: Vec<Song>,
}

pub struct Client {
    http: reqwest::blocking::Client,
    settings: Settings,
    /// The account's tokens when signed in with the server's account, shared
    /// by every client of the login (a reconnect keeps the rotated ones).
    session: Arc<crate::auth::Session>,
}

fn text(value: Option<&Value>) -> String {
    value
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

fn number(value: Option<&Value>) -> u64 {
    value.and_then(|v| v.as_u64()).unwrap_or(0)
}

impl Client {
    /// The credentials for the music server on `request`, the one place they
    /// are added: the account's Bearer token (`token`), or else the gate's
    /// headers and Basic credentials (rows with an empty name or value are
    /// skipped). Never both: Basic uses the Authorization header too.
    fn gate(&self, mut request: reqwest::blocking::RequestBuilder, token: Option<&str>) -> reqwest::blocking::RequestBuilder {
        if let Some(token) = token {
            return request.bearer_auth(token);
        }
        for header in &self.settings.headers {
            let name = header.name.trim();
            if !name.is_empty() && !header.value.is_empty() {
                request = request.header(name, header.value.trim());
            }
        }
        if !self.settings.basic_user.is_empty() {
            request = request.basic_auth(&self.settings.basic_user, Some(&self.settings.basic_password));
        }
        request
    }

    /// The music server's address, without a trailing slash.
    pub fn base(&self) -> String {
        self.settings.base.trim_end_matches('/').to_owned()
    }

    /// A GET or POST to `url` beside the music server, to go out through
    /// [`Client::send`] or [`Client::gate_json`], which add the credentials.
    pub fn get(&self, url: &str) -> reqwest::blocking::RequestBuilder {
        self.http.get(url)
    }

    pub fn post(&self, url: &str) -> reqwest::blocking::RequestBuilder {
        self.http.post(url)
    }

    /// Send `request` to the music server with its credentials. With an
    /// account the token is refreshed first when it runs out within a
    /// minute; when the gate still answers 401 it is refreshed (unless another
    /// request just did) and the request goes once more.
    pub fn send(&self, request: reqwest::blocking::RequestBuilder) -> reqwest::Result<reqwest::blocking::Response> {
        let Some(token) = self.session.token(&self.http) else {
            return self.gate(request, None).send();
        };
        let again = request.try_clone();
        let response = self.gate(request, Some(&token)).send()?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            if let Some(again) = again {
                if let Some(fresh) = self.session.refresh_after(&self.http, &token) {
                    return self.gate(again, Some(&fresh)).send();
                }
            }
        }
        Ok(response)
    }

    /// Send `request`; its JSON answer, or the server's error text.
    pub fn gate_json(&self, request: reqwest::blocking::RequestBuilder) -> Result<Value, String> {
        let response = self.send(request).map_err(|error| prefixed(Key::SpeakersPrefix, error))?;
        let status = response.status();
        let value: Value = response.json().unwrap_or(Value::Null);
        if !status.is_success() {
            let why = value.get("error").and_then(Value::as_str).unwrap_or_default();
            return Err(match status.as_u16() {
                404 => t(Key::EchoMissing).to_owned(),
                502 => t(Key::EchoDown).to_owned(),
                _ if !why.is_empty() => prefixed(Key::SpeakersPrefix, why),
                _ => prefixed(Key::SpeakersPrefix, format!("HTTP {status}")),
            });
        }
        Ok(value)
    }

    /// Which optional extensions answer beside the music server. Anything
    /// but a successful JSON list (a 404, the gate's error page) means absent.
    pub fn extensions(&self) -> Extensions {
        let answers = |path: &str| {
            self.send(self.get(&format!("{}/{path}", self.base())))
                .ok()
                .filter(|response| response.status().is_success())
                .and_then(|response| response.json::<Value>().ok())
                .is_some_and(|value| value.is_array())
        };
        Extensions { requests: answers("klang-requests/"), echo: answers("klang-echo/speakers") }
    }

    /// A client with its own session from `settings.account` (tests, tools).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(settings: Settings) -> Result<Self, String> {
        let session = Arc::new(crate::auth::Session::new(settings.account.clone()));
        Self::with_session(settings, session)
    }

    /// A client whose account tokens live in `session` (the app's, which
    /// stores refreshed ones); `settings.account` is not looked at.
    pub fn with_session(settings: Settings, session: Arc<crate::auth::Session>) -> Result<Self, String> {
        let http = http_builder()
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(10))
            .user_agent("klang/0.1")
            .build()
            .map_err(|error| format!("http client: {error}"))?;
        Ok(Self { http, settings, session })
    }

    fn request(&self, endpoint: &str, extra: &[(&str, String)]) -> Result<Value, String> {
        let salt = format!("{:x}", std::process::id());
        let token = format!("{:x}", md5::compute(format!("{}{}", self.settings.password, salt)));
        let mut url = format!(
            "{}/rest/{}.view?u={}&t={}&s={}&v=1.16.1&c=klang&f=json",
            self.settings.base.trim_end_matches('/'),
            endpoint,
            urlencode(&self.settings.user),
            token,
            salt
        );
        for (key, value) in extra {
            url.push('&');
            url.push_str(key);
            url.push('=');
            url.push_str(&urlencode(value));
        }

        let response = self.send(self.http.get(url)).map_err(|error| format!("{endpoint}: {error}"))?;
        let status = response.status();
        let body = response.bytes().map_err(|error| format!("{endpoint}: {error}"))?;
        if !status.is_success() {
            let snippet = String::from_utf8_lossy(&body[..body.len().min(200)]).to_string();
            return Err(format!("{endpoint}: HTTP {status} {snippet}"));
        }
        let payload: Value =
            serde_json::from_slice(&body).map_err(|error| format!("{endpoint}: {error}"))?;
        let root = payload
            .get("subsonic-response")
            .ok_or_else(|| format!("{endpoint}: unexpected response"))?;
        if root.get("status").and_then(|v| v.as_str()) != Some("ok") {
            let message = text(root.get("error").and_then(|e| e.get("message")));
            return Err(format!("{endpoint}: {message}"));
        }
        Ok(root.clone())
    }

    pub fn ping(&self) -> Result<String, String> {
        let root = self.request("ping", &[])?;
        // Navidrome names itself in serverVersion; `version` is only the API level.
        let server = text(root.get("serverVersion"));
        Ok(if server.is_empty() { text(root.get("version")) } else { server })
    }

    pub fn artists(&self) -> Result<Vec<Artist>, String> {
        let root = self.request("getArtists", &[])?;
        let mut artists = Vec::new();
        if let Some(indexes) = root.pointer("/artists/index").and_then(|v| v.as_array()) {
            for index in indexes {
                if let Some(items) = index.get("artist").and_then(|v| v.as_array()) {
                    for item in items {
                        artists.push(Artist {
                            id: text(item.get("id")),
                            name: text(item.get("name")),
                            album_count: number(item.get("albumCount")) as usize,
                        });
                    }
                }
            }
        }
        artists.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(artists)
    }

    /// Albums of the whole library, newest or alphabetical, without walking
    /// every artist first.
    pub fn album_list(&self, kind: &str, size: u32) -> Result<Vec<Album>, String> {
        let root = self.request(
            "getAlbumList2",
            &[
                ("type", kind.to_string()),
                ("size", size.to_string()),
                ("offset", "0".into()),
            ],
        )?;
        Ok(albums_from(root.pointer("/albumList2/album")))
    }

    pub fn artist_albums(&self, artist_id: &str) -> Result<Vec<Album>, String> {
        let root = self.request("getArtist", &[("id", artist_id.to_string())])?;
        Ok(albums_from(root.pointer("/artist/album")))
    }

    /// Every song on the artist's albums in the library, albums and singles
    /// alike, album by album; a few albums are asked for at once. An album
    /// that does not answer is left out, unless none does.
    pub fn artist_songs(&self, artist_id: &str) -> Result<Vec<Song>, String> {
        let albums = self.artist_albums(artist_id)?;
        let next = std::sync::atomic::AtomicUsize::new(0);
        let found: Vec<Mutex<Option<Result<Vec<Song>, String>>>> = albums.iter().map(|_| Mutex::new(None)).collect();
        std::thread::scope(|scope| {
            for _ in 0..albums.len().min(4) {
                scope.spawn(|| loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(album) = albums.get(index) else { break };
                    *found[index].lock().unwrap() = Some(self.album(&album.id).map(|(_, songs)| songs));
                });
            }
        });
        let mut songs: Vec<Song> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut first_error = None;
        for result in found.into_iter().filter_map(|slot| slot.into_inner().unwrap()) {
            match result {
                Ok(album) => songs.extend(album.into_iter().filter(|song| seen.insert(song.id.clone()))),
                Err(error) => {
                    crate::diag::note(format!("artist songs: an album failed: {error}"));
                    first_error.get_or_insert(error);
                }
            }
        }
        match first_error {
            Some(error) if songs.is_empty() => Err(error),
            _ => Ok(songs),
        }
    }

    pub fn album(&self, album_id: &str) -> Result<(Album, Vec<Song>), String> {
        let root = self.request("getAlbum", &[("id", album_id.to_string())])?;
        let node = root.get("album").cloned().unwrap_or(Value::Null);
        let album = Album {
            id: text(node.get("id")),
            name: text(node.get("name")),
            artist: text(node.get("artist")),
            cover_art: text(node.get("coverArt")),
            year: node.get("year").and_then(|v| v.as_i64()),
            song_count: number(node.get("songCount")) as usize,
        };
        let songs = songs_from(node.get("song"));
        Ok((album, songs))
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>, String> {
        let root = self.request("getPlaylists", &[])?;
        let mut items = Vec::new();
        if let Some(list) = root.pointer("/playlists/playlist").and_then(|v| v.as_array()) {
            for item in list {
                items.push(Playlist {
                    id: text(item.get("id")),
                    name: text(item.get("name")),
                    song_count: number(item.get("songCount")) as usize,
                    cover_art: text(item.get("coverArt")),
                    owner: text(item.get("owner")),
                });
            }
        }
        Ok(items)
    }

    pub fn playlist_songs(&self, playlist_id: &str) -> Result<Vec<Song>, String> {
        let root = self.request("getPlaylist", &[("id", playlist_id.to_string())])?;
        Ok(songs_from(root.pointer("/playlist/entry")))
    }

    /// Heart (`true`) or un-heart a song on the server.
    pub fn set_starred(&self, song_id: &str, starred: bool) -> Result<(), String> {
        let endpoint = if starred { "star" } else { "unstar" };
        self.request(endpoint, &[("id", song_id.to_string())]).map(|_| ())
    }

    /// Every hearted song, newest heart first as the server orders them.
    pub fn starred_songs(&self) -> Result<Vec<Song>, String> {
        let root = self.request("getStarred2", &[])?;
        Ok(songs_from(root.pointer("/starred2/song")))
    }

    /// Tell the server a song started (`finished` false: "now playing") or was
    /// heard (`finished` true: its play count goes up).
    pub fn scrobble(&self, song_id: &str, finished: bool) -> Result<(), String> {
        self.request(
            "scrobble",
            &[("id", song_id.to_string()), ("submission", finished.to_string())],
        )
        .map(|_| ())
    }

    /// The artist's songs in this library, found by name.
    fn songs_of(&self, artist: &str) -> Result<Vec<Song>, String> {
        let root = self.request(
            "search3",
            &[
                ("query", artist.to_string()),
                ("artistCount", "0".into()),
                ("albumCount", "0".into()),
                ("songCount", "500".into()),
            ],
        )?;
        let wanted = loose(artist);
        Ok(songs_from(root.pointer("/searchResult3/song"))
            .into_iter()
            .filter(|song| loose(&song.artist).contains(&wanted))
            .collect())
    }

    /// The artist's songs in this library, best-known first, at most `count`:
    /// the server's own top list (Last.fm) if it has one, else Deezer's top
    /// tracks matched against the library, then the rest by how often they
    /// were played, so playing from the top list goes on with their other songs.
    pub fn top_songs(&self, artist: &str, count: usize) -> Result<Vec<Song>, String> {
        // The three lookups run side by side: the page waits for the slowest
        // instead of all of them in a row.
        let (server_top, mine, chart) = std::thread::scope(|scope| {
            let mine = scope.spawn(|| self.songs_of(artist));
            let chart = scope.spawn(|| self.deezer_top(artist));
            let server_top = self
                .request("getTopSongs", &[("artist", artist.to_string()), ("count", count.to_string())])
                .map(|root| songs_from(root.pointer("/topSongs/song")))
                .unwrap_or_default();
            (server_top, mine.join(), chart.join())
        });
        let mine = match mine.map_err(|_| "top songs".to_string())? {
            Ok(mine) => mine,
            Err(_) if !server_top.is_empty() => Vec::new(),
            Err(error) => return Err(error),
        };
        let mut top: Vec<Song> = server_top;
        top.truncate(count);
        let chart = if top.is_empty() { chart.unwrap_or_default() } else { Vec::new() };
        for title in chart {
            let title = loose(&bare_title(&title));
            if let Some(song) = mine
                .iter()
                .find(|song| loose(&bare_title(&song.title)) == title && !top.iter().any(|t| t.id == song.id))
            {
                top.push(song.clone());
            }
            if top.len() >= count {
                break;
            }
        }
        // Then what was listened to most here.
        let mut played: Vec<&Song> = mine.iter().filter(|song| !top.iter().any(|t| t.id == song.id)).collect();
        played.sort_by(|a, b| b.play_count.cmp(&a.play_count));
        top.extend(played.into_iter().take(count.saturating_sub(top.len())).cloned());
        Ok(top)
    }

    /// Deezer's top track titles of `artist`, best first; empty when unknown.
    fn deezer_top(&self, artist: &str) -> Vec<String> {
        let url = format!("https://api.deezer.com/search/artist?limit=5&q={}", urlencode(artist));
        let Some(id) = self
            .external(&url)
            .ok()
            .and_then(|body| serde_json::from_slice::<Value>(&body).ok())
            .and_then(|hits| {
                hits.get("data")?
                    .as_array()?
                    .iter()
                    .find(|hit| loose(&text(hit.get("name"))) == loose(artist))
                    .map(|hit| number(hit.get("id")))
            })
            .filter(|id| *id > 0)
        else {
            return Vec::new();
        };
        let url = format!("https://api.deezer.com/artist/{id}/top?limit=50");
        self.external(&url)
            .ok()
            .and_then(|body| serde_json::from_slice::<Value>(&body).ok())
            .and_then(|chart| chart.get("data").and_then(|d| d.as_array()).cloned())
            .into_iter()
            .flatten()
            .map(|hit| text(hit.get("title")))
            .collect()
    }

    pub fn search(&self, query: &str) -> Result<SearchHit, String> {
        let root = self.request(
            "search3",
            &[
                ("query", query.to_string()),
                ("artistCount", "10".into()),
                ("albumCount", "20".into()),
                ("songCount", "40".into()),
            ],
        )?;
        let artists = root
            .pointer("/searchResult3/artist")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .map(|item| Artist {
                        id: text(item.get("id")),
                        name: text(item.get("name")),
                        album_count: number(item.get("albumCount")) as usize,
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(SearchHit {
            artists,
            albums: albums_from(root.pointer("/searchResult3/album")),
            songs: songs_from(root.pointer("/searchResult3/song")),
        })
    }

    pub fn cover(&self, cover_id: &str, size: u32) -> Result<Vec<u8>, String> {
        self.binary(
            "getCoverArt",
            &[("id", cover_id.to_string()), ("size", size.to_string())],
        )
    }

    /// The song's original file, written to `path` (through a ".partial" file,
    /// so a broken-off download never looks finished).
    pub fn download_file(&self, song_id: &str, path: &std::path::Path) -> Result<u64, String> {
        let url = self.url("download", &[("id", song_id.to_string())]);
        // Offline downloads may run long on mobile data.
        let mut response = self
            .send(self.http.get(url).timeout(std::time::Duration::from_secs(3 * 3600)))
            .map_err(|error| format!("download: {error}"))?;
        if !response.status().is_success() {
            return Err(format!("download: HTTP {}", response.status()));
        }
        let partial = path.with_extension("partial");
        let mut file = std::fs::File::create(&partial).map_err(|error| error.to_string())?;
        let written = std::io::copy(&mut response, &mut file).map_err(|error| format!("download: {error}"))?;
        drop(file);
        std::fs::rename(&partial, path).map_err(|error| error.to_string())?;
        Ok(written)
    }

    /// Download a song into `into` piece by piece, so it can play while the
    /// rest is still on its way. It asks for 1 MB ranges with a short time
    /// limit each: a connection that breaks or hangs (Wi-Fi to mobile data in
    /// the car, a tunnel) costs one retry, not the song. Servers without
    /// ranges (transcoding) send it whole in one long request. Gives up after
    /// five minutes without progress. A download only fetched ahead (not
    /// played yet) stops after its first two pieces and goes on once it is
    /// played; dropped unplayed, it ends there.
    pub fn stream_into(&self, song_id: &str, into: &crate::player::Download) {
        use std::io::Read;
        const PIECE: u64 = 1 << 20;
        const AHEAD: u64 = 2 * PIECE;
        let short = crate::diag::short(song_id);
        let began = std::time::Instant::now();
        crate::diag::note(format!("stream {short}: start{}", if into.is_wanted() { "" } else { " (ahead)" }));
        let url = self.url("stream", &[("id", song_id.to_string())]);
        let mut have: u64 = 0;
        let mut total: Option<u64> = None;
        // Set once the server ignored a range: then one long request.
        let mut whole = false;
        let mut failures = 0u32;
        let mut last_error = String::new();
        let mut progress_at = std::time::Instant::now();
        loop {
            if !whole && have >= AHEAD && !into.is_wanted() && total.is_none_or(|total| have < total) {
                crate::diag::note(format!("stream {short}: first {} KB in, waits to be played", have / 1024));
                if !into.wait_until_wanted() {
                    crate::diag::note(format!("stream {short}: dropped unplayed"));
                    into.finish(Some("cancelled".into()));
                    return;
                }
                crate::diag::note(format!("stream {short}: played, fetches the rest"));
                progress_at = std::time::Instant::now();
            }
            if failures > 0 {
                if progress_at.elapsed() > Duration::from_secs(300) {
                    crate::diag::note(format!("stream {short}: gives up after 5 min without data: {last_error}"));
                    into.finish(Some(last_error));
                    return;
                }
                into.trouble(&last_error);
                crate::diag::note(format!("stream {short}: try {} after: {last_error}", failures + 1));
                std::thread::sleep(Duration::from_secs((1u64 << failures.min(3)).min(8)));
            }
            let mut request = self.http.get(&url);
            request = if whole {
                request.timeout(Duration::from_secs(3 * 3600))
            } else {
                request.timeout(Duration::from_secs(45)).header("Range", format!("bytes={have}-{}", have + PIECE - 1))
            };
            let mut response = match self.send(request) {
                Ok(response) => response,
                Err(error) => {
                    last_error = format!("stream: {error}");
                    failures += 1;
                    continue;
                }
            };
            let status = response.status();
            if status.as_u16() == 416 && total.is_some_and(|t| have >= t) {
                crate::diag::note(format!("stream {short}: done, {} KB in {:.1} s", have / 1024, began.elapsed().as_secs_f32()));
                into.finish(None);
                return;
            }
            if !status.is_success() {
                last_error = format!("stream: HTTP {status}");
                if status.is_client_error() && ![408, 429].contains(&status.as_u16()) {
                    crate::diag::note(format!("stream {short}: fails: {last_error}"));
                    into.finish(Some(last_error));
                    return;
                }
                failures += 1;
                continue;
            }
            let ranged = status.as_u16() == 206;
            if ranged && total.is_none() {
                // "Content-Range: bytes 0-1048575/7340032"
                total = response
                    .headers()
                    .get("content-range")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.rsplit('/').next())
                    .and_then(|value| value.trim().parse().ok());
                if let Some(total) = total {
                    into.set_total(total);
                }
            }
            if !ranged {
                whole = true;
                if have == 0 {
                    if let Some(length) = response.content_length() {
                        into.set_total(length);
                    }
                }
            }
            // A whole answer starts at the beginning again: skip what is here.
            let mut skip = if ranged { 0 } else { have };
            let mut chunk = vec![0u8; 64 * 1024];
            let broke = loop {
                match response.read(&mut chunk) {
                    Ok(0) => break false,
                    Ok(count) => {
                        let mut part = &chunk[..count];
                        if skip > 0 {
                            let drop = (skip as usize).min(part.len());
                            part = &part[drop..];
                            skip -= drop as u64;
                        }
                        if !part.is_empty() {
                            into.push(part);
                            have += part.len() as u64;
                            progress_at = std::time::Instant::now();
                            failures = 0;
                        }
                    }
                    Err(error) => {
                        last_error = format!("stream: {error}");
                        break true;
                    }
                }
            };
            if broke {
                failures += 1;
                continue;
            }
            let complete = if ranged { total.is_none_or(|total| have >= total) } else { true };
            if complete {
                crate::diag::note(format!("stream {short}: done, {} KB in {:.1} s", have / 1024, began.elapsed().as_secs_f32()));
                into.finish(None);
                return;
            }
        }
    }

    /// A picture of the artist. Navidrome's own agents first (getArtistInfo2),
    /// then Deezer's catalogue; an error when neither has one.
    pub fn artist_image(&self, artist_id: &str, name: &str) -> Result<Vec<u8>, String> {
        if let Ok(root) = self.request("getArtistInfo2", &[("id", artist_id.to_string())]) {
            for key in ["largeImageUrl", "mediumImageUrl"] {
                let url = text(root.pointer(&format!("/artistInfo2/{key}")));
                // Last.fm answers every miss with the same grey star.
                if url.starts_with("http") && !url.contains("2a96cbd8b46e442fc41c2b86b821562f") {
                    if let Ok(bytes) = self.external(&url) {
                        return Ok(bytes);
                    }
                }
            }
        }
        let url = format!("https://api.deezer.com/search/artist?limit=5&q={}", urlencode(name));
        let hits: Value = serde_json::from_slice(&self.external(&url)?).map_err(|error| error.to_string())?;
        let wanted = loose(name);
        let picture = hits
            .get("data")
            .and_then(|data| data.as_array())
            .into_iter()
            .flatten()
            .find(|hit| loose(&text(hit.get("name"))) == wanted)
            .map(|hit| text(hit.get("picture_xl")))
            // Deezer's stand-in for "no picture" has an empty hash in its path.
            .filter(|url| url.starts_with("http") && !url.contains("/artist//"))
            .ok_or_else(|| format!("no picture for {name}"))?;
        self.external(&picture)
    }

    /// An album cover from the catalogues, for albums the server has none for:
    /// Deezer first, then the iTunes store.
    pub fn catalogue_cover(&self, artist: &str, album: &str) -> Result<Vec<u8>, String> {
        // "Closer EP (Deluxe Edition) " and "Doso EP / KATER116" are "Closer", "Doso".
        let album = bare_title(album);
        let artist = first_artist(artist);
        let (want_artist, want_album) = (loose(&artist), loose(&album));
        if want_album.is_empty() {
            return Err("nothing to look up".into());
        }
        let same_album = |hit: &str| loose(&bare_title(hit)) == want_album;
        let same_artist = |hit: &str| {
            let hit = loose(hit);
            !want_artist.is_empty() && (hit.contains(&want_artist) || want_artist.contains(&hit))
        };
        // Deezer: artist and album first, then the album alone, which still
        // has to come from the same artist.
        for query in [format!("artist:\"{artist}\" album:\"{album}\""), album.clone()] {
            let url = format!("https://api.deezer.com/search/album?limit=15&q={}", urlencode(&query));
            let Ok(body) = self.external(&url) else { continue };
            let hits: Value = serde_json::from_slice(&body).unwrap_or_default();
            let found = hits.get("data").and_then(|d| d.as_array()).into_iter().flatten().find(|hit| {
                same_album(&text(hit.get("title"))) && same_artist(&text(hit.pointer("/artist/name")))
            });
            if let Some(hit) = found {
                return self.external(&text(hit.get("cover_xl")));
            }
        }
        let url = format!(
            "https://itunes.apple.com/search?entity=album&limit=15&term={}",
            urlencode(&format!("{artist} {album}"))
        );
        let hits: Value = serde_json::from_slice(&self.external(&url)?).map_err(|error| error.to_string())?;
        let found = hits
            .get("results")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
            .find(|hit| same_album(&text(hit.get("collectionName"))) && same_artist(&text(hit.get("artistName"))))
            .ok_or_else(|| format!("no cover for {artist} - {album}"))?;
        // The store serves any size by rewriting the file name.
        let art = text(found.get("artworkUrl100")).replace("100x100bb", "1000x1000bb");
        self.external(&art)
    }

    /// Search the whole catalogue (Deezer), not just this library.
    pub fn catalogue_search(&self, query: &str) -> Result<CatalogueHit, String> {
        let get = |kind: &str| -> Result<Value, String> {
            let url = format!("https://api.deezer.com/search/{kind}?limit=12&q={}", urlencode(query));
            serde_json::from_slice(&self.external(&url)?).map_err(|error| error.to_string())
        };
        let artists = get("artist")?
            .get("data")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .map(|hit| CatalogueArtist {
                id: number(hit.get("id")),
                name: text(hit.get("name")),
                picture: text(hit.get("picture_medium")),
                fans: number(hit.get("nb_fan")),
            })
            .filter(|artist| !artist.name.is_empty())
            .take(6)
            .collect();
        let tracks = get("track")?
            .get("data")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .map(catalogue_track)
            .filter(|track| !track.title.is_empty())
            .collect();
        Ok(CatalogueHit { artists, tracks })
    }

    fn deezer(&self, path: &str) -> Result<Value, String> {
        let value: Value = serde_json::from_slice(&self.external(&format!("https://api.deezer.com/{path}"))?)
            .map_err(|error| error.to_string())?;
        if let Some(error) = value.get("error") {
            return Err(prefixed(Key::CataloguePrefix, text(error.get("message"))));
        }
        Ok(value)
    }

    /// An artist's page from the catalogue: top songs and releases, newest first.
    pub fn catalogue_artist(&self, id: u64) -> Result<CatalogueArtistPage, String> {
        let artist = self.deezer(&format!("artist/{id}"))?;
        let top = self.deezer(&format!("artist/{id}/top?limit=10"))?;
        let albums = self.deezer(&format!("artist/{id}/albums?limit=200"))?;
        let name = text(artist.get("name"));
        let mut albums: Vec<CatalogueAlbum> = albums
            .get("data")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .map(|hit| CatalogueAlbum {
                id: number(hit.get("id")),
                title: text(hit.get("title")),
                artist: name.clone(),
                cover: text(hit.get("cover_medium")),
                year: text(hit.get("release_date")).chars().take(4).collect(),
                kind: text(hit.get("record_type")),
            })
            .collect();
        // Albums first, then EPs and singles; newest first within each.
        let rank = |kind: &str| match kind {
            "album" => 0,
            "ep" => 1,
            "single" => 2,
            _ => 3,
        };
        albums.sort_by(|a, b| rank(&a.kind).cmp(&rank(&b.kind)).then(b.year.cmp(&a.year)));
        // The same release in several editions: keep the first of each title.
        let mut seen = std::collections::HashSet::new();
        // "Rubber Soul", "Rubber Soul (Remastered 2009)", "Rubber Soul (2026 Mix)".
        albums.retain(|album| seen.insert(release_key(&album.title)));
        Ok(CatalogueArtistPage {
            id,
            picture: text(artist.get("picture_medium")),
            fans: number(artist.get("nb_fan")),
            top: top.get("data").and_then(|d| d.as_array()).into_iter().flatten().map(catalogue_track).collect(),
            albums,
            name,
        })
    }

    /// A song's words: the server's own (from the file or an .lrc beside it)
    /// first, else LRCLIB's, timed where possible. Empty when nobody has any.
    pub fn lyrics(&self, song: &Song) -> Result<Lyrics, String> {
        let mut plain_only: Option<Lyrics> = None;
        if let Ok(root) = self.request("getLyricsBySongId", &[("id", song.id.clone())]) {
            for entry in root.pointer("/lyricsList/structuredLyrics").and_then(|v| v.as_array()).into_iter().flatten() {
                let lines: Vec<(u64, String)> = entry
                    .get("line")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                    .map(|line| (number(line.get("start")), text(line.get("value"))))
                    .collect();
                if lines.is_empty() {
                    continue;
                }
                if entry.get("synced").and_then(|v| v.as_bool()).unwrap_or(false) {
                    return Ok(Lyrics { synced: lines, plain: Vec::new(), source: "Navidrome".into() });
                }
                plain_only.get_or_insert(Lyrics { synced: Vec::new(), plain: lines.into_iter().map(|(_, line)| line).collect(), source: "Navidrome".into() });
            }
        }
        // LRCLIB: the exact match first, then a search by artist and title.
        let artist = first_artist(&song.artist);
        let get = format!(
            "https://lrclib.net/api/get?artist_name={}&track_name={}&album_name={}&duration={}",
            urlencode(&artist),
            urlencode(&song.title),
            urlencode(&song.album),
            song.duration
        );
        let mut hit: Option<Value> = self.external(&get).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        if hit.as_ref().is_none_or(|h| h.get("id").is_none()) {
            let search = format!(
                "https://lrclib.net/api/search?artist_name={}&track_name={}",
                urlencode(&artist),
                urlencode(&bare_title(&song.title))
            );
            let found: Vec<Value> = self.external(&search).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
            // The one closest in length, within ten seconds; timed ones preferred.
            hit = found
                .into_iter()
                .filter(|h| (h.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0) - song.duration as f64).abs() <= 10.0 || song.duration == 0)
                .max_by_key(|h| h.get("syncedLyrics").and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()) as u8);
        }
        if let Some(hit) = hit {
            let synced = parse_lrc(&text(hit.get("syncedLyrics")));
            if !synced.is_empty() {
                return Ok(Lyrics { synced, plain: Vec::new(), source: "LRCLIB".into() });
            }
            let plain: Vec<String> = text(hit.get("plainLyrics")).lines().map(str::to_owned).collect();
            if plain_only.is_none() && !plain.is_empty() {
                plain_only = Some(Lyrics { synced: Vec::new(), plain, source: "LRCLIB".into() });
            }
        }
        Ok(plain_only.unwrap_or_default())
    }

    /// The catalogue page of an artist known by name (the library's own
    /// artist page uses it for what is not here yet); None when not found.
    pub fn catalogue_artist_by_name(&self, name: &str) -> Result<Option<CatalogueArtistPage>, String> {
        let found = self.deezer(&format!("search/artist?limit=5&q={}", urlencode(name)))?;
        let want = loose(name);
        let id = found
            .get("data")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .find(|hit| loose(&text(hit.get("name"))) == want)
            .map(|hit| number(hit.get("id")));
        match id {
            Some(id) => self.catalogue_artist(id).map(Some),
            None => Ok(None),
        }
    }

    /// An album's page from the catalogue with all its tracks.
    pub fn catalogue_album(&self, id: u64) -> Result<CatalogueAlbumPage, String> {
        let album = self.deezer(&format!("album/{id}"))?;
        let info = CatalogueAlbum {
            id,
            title: text(album.get("title")),
            artist: text(album.pointer("/artist/name")),
            cover: text(album.get("cover_medium")),
            year: text(album.get("release_date")).chars().take(4).collect(),
            kind: text(album.get("record_type")),
        };
        let tracks = album
            .pointer("/tracks/data")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .map(|hit| CatalogueTrack {
                album_id: id,
                album: info.title.clone(),
                cover: info.cover.clone(),
                ..catalogue_track(hit)
            })
            .collect();
        Ok(CatalogueAlbumPage { artist_id: number(album.pointer("/artist/id")), album: info, tracks })
    }

    /// Every song of an artist in the library (search3 by name, filtered to
    /// that artist), to tell what of the catalogue is already here.
    pub fn library_songs_of(&self, artist: &str) -> Result<Vec<Song>, String> {
        let root = self.request(
            "search3",
            &[
                ("query", artist.to_string()),
                ("artistCount", "0".into()),
                ("albumCount", "0".into()),
                ("songCount", "500".into()),
            ],
        )?;
        let want = loose(artist);
        Ok(songs_from(root.pointer("/searchResult3/song"))
            .into_iter()
            .filter(|song| {
                let have = loose(&song.artist);
                have.contains(&want) || want.contains(&have)
            })
            .collect())
    }

    /// Ask the server to fetch a track (`title` set) or every album of an artist.
    pub fn wish(&self, artist: &str, title: Option<&str>, album: &str) -> Result<Request, String> {
        let (path, body) = match title {
            Some(title) => ("track", serde_json::json!({ "artist": artist, "title": title, "album": album })),
            None => ("artist", serde_json::json!({ "name": artist })),
        };
        let url = format!("{}/klang-requests/{path}", self.settings.base.trim_end_matches('/'));
        let response = self.send(self.http.post(url).json(&body)).map_err(|error| prefixed(Key::WishPrefix, error))?;
        if !response.status().is_success() {
            return Err(prefixed(Key::WishPrefix, format!("HTTP {}", response.status())));
        }
        let value: Value = response.json().map_err(|error| prefixed(Key::WishPrefix, error))?;
        Ok(Request::from(&value))
    }

    /// Podcasts by name, from Apple's public podcast directory.
    pub fn podcast_search(&self, term: &str) -> Result<Vec<Podcast>, String> {
        let url = format!("https://itunes.apple.com/search?media=podcast&limit=12&term={}", urlencode(term));
        let value: Value = serde_json::from_slice(&self.external(&url)?).map_err(|error| error.to_string())?;
        Ok(value
            .get("results")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|hit| {
                let feed = text(hit.get("feedUrl"));
                (!feed.is_empty()).then(|| Podcast {
                    feed,
                    title: text(hit.get("collectionName")),
                    author: text(hit.get("artistName")),
                    picture: text(hit.get("artworkUrl600")),
                })
            })
            .collect())
    }

    fn podcast_url(&self, path: &str) -> String {
        format!("{}/klang-requests/{path}", self.settings.base.trim_end_matches('/'))
    }

    /// A feed's episodes with what the server has of them.
    pub fn podcast(&self, feed: &str) -> Result<PodcastPage, String> {
        let url = format!("{}?feed={}", self.podcast_url("podcast"), urlencode(feed));
        Ok(PodcastPage::from(&self.gate_json(self.get(&url))?))
    }

    /// Subscribe (`auto`: new episodes are fetched by themselves) or unsubscribe.
    pub fn podcast_subscribe(&self, feed: &str, subscribed: bool, auto: bool) -> Result<PodcastPage, String> {
        let body = serde_json::json!({ "feed": feed, "subscribed": subscribed, "auto": auto });
        Ok(PodcastPage::from(&self.gate_json(self.post(&self.podcast_url("podcast")).json(&body))?))
    }

    /// Have the server fetch one episode into the library.
    pub fn podcast_episode(&self, feed: &str, guid: &str) -> Result<(), String> {
        let body = serde_json::json!({ "feed": feed, "guid": guid });
        self.gate_json(self.post(&self.podcast_url("episode")).json(&body)).map(|_| ())
    }

    /// The podcasts subscribed to on the server.
    pub fn podcasts(&self) -> Result<Vec<Podcast>, String> {
        let value = self.gate_json(self.get(&self.podcast_url("podcasts")))?;
        Ok(value.as_array().into_iter().flatten().map(Podcast::from).collect())
    }

    /// The downloaded episodes of a show: an album named after it.
    pub fn podcast_songs(&self, show: &str) -> Result<Vec<Song>, String> {
        let root = self.request(
            "search3",
            &[("query", show.to_string()), ("artistCount", "0".into()), ("albumCount", "0".into()), ("songCount", "500".into())],
        )?;
        Ok(songs_from(root.pointer("/searchResult3/song")).into_iter().filter(|song| song.album == show).collect())
    }

    /// The server's recent wishes and how far each got.
    pub fn requests(&self) -> Result<Vec<Request>, String> {
        let url = format!("{}/klang-requests/", self.settings.base.trim_end_matches('/'));
        let response = self.send(self.http.get(url)).map_err(|error| prefixed(Key::WishesPrefix, error))?;
        if !response.status().is_success() {
            return Err(prefixed(Key::WishesPrefix, format!("HTTP {}", response.status())));
        }
        let value: Value = response.json().map_err(|error| prefixed(Key::WishesPrefix, error))?;
        Ok(value.as_array().into_iter().flatten().map(Request::from).collect())
    }

    /// The places played from lately, newest first: kept by the server's
    /// `klang-requests` extension, else built from Navidrome's recently played albums.
    pub fn history(&self) -> Result<Vec<Recent>, String> {
        let url = format!("{}/klang-requests/history", self.settings.base.trim_end_matches('/'));
        if let Ok(response) = self.send(self.http.get(url)) {
            if response.status().is_success() {
                if let Ok(value) = response.json::<Value>() {
                    return Ok(value
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|item| Recent {
                            kind: text(item.get("kind")),
                            id: text(item.get("id")),
                            name: text(item.get("name")),
                            cover: text(item.get("cover")),
                        })
                        .collect());
                }
            }
        }
        Ok(self
            .album_list("recent", 12)?
            .into_iter()
            .map(|album| Recent {
                kind: "album".into(),
                id: album.id,
                name: album.name,
                cover: album.cover_art,
            })
            .collect())
    }

    /// Tell the server a place was played from, so it heads the history everywhere.
    pub fn remember(&self, recent: &Recent) -> Result<(), String> {
        let url = format!("{}/klang-requests/history", self.settings.base.trim_end_matches('/'));
        let body = serde_json::json!({ "kind": recent.kind, "id": recent.id, "name": recent.name, "cover": recent.cover });
        self.send(self.http.post(url).json(&body)).map_err(|error| error.to_string())?;
        Ok(())
    }

    /// A picture by URL, e.g. a catalogue cover.
    pub fn picture(&self, url: &str) -> Result<Vec<u8>, String> {
        self.external(url)
    }

    /// A plain GET outside the server: no Subsonic auth, no gate headers.
    fn external(&self, url: &str) -> Result<Vec<u8>, String> {
        let response = self
            .http
            .get(url)
            .header("User-Agent", "klang/0.1")
            .send()
            .map_err(|error| error.to_string())?;
        if !response.status().is_success() {
            return Err(format!("HTTP {}", response.status()));
        }
        response.bytes().map(|bytes| bytes.to_vec()).map_err(|error| error.to_string())
    }

    /// The full Subsonic URL of `endpoint` with auth and `extra` parameters.
    fn url(&self, endpoint: &str, extra: &[(&str, String)]) -> String {
        let salt = format!("{:x}", std::process::id());
        let token = format!("{:x}", md5::compute(format!("{}{}", self.settings.password, salt)));
        let mut url = format!(
            "{}/rest/{}.view?u={}&t={}&s={}&v=1.16.1&c=klang",
            self.settings.base.trim_end_matches('/'),
            endpoint,
            urlencode(&self.settings.user),
            token,
            salt
        );
        for (key, value) in extra {
            url.push('&');
            url.push_str(key);
            url.push('=');
            url.push_str(&urlencode(value));
        }
        url
    }

    fn binary(&self, endpoint: &str, extra: &[(&str, String)]) -> Result<Vec<u8>, String> {
        let salt = format!("{:x}", std::process::id());
        let token = format!("{:x}", md5::compute(format!("{}{}", self.settings.password, salt)));
        let mut url = format!(
            "{}/rest/{}.view?u={}&t={}&s={}&v=1.16.1&c=klang",
            self.settings.base.trim_end_matches('/'),
            endpoint,
            urlencode(&self.settings.user),
            token,
            salt
        );
        for (key, value) in extra {
            url.push('&');
            url.push_str(key);
            url.push('=');
            url.push_str(&urlencode(value));
        }
        let response = self.send(self.http.get(url)).map_err(|error| format!("{endpoint}: {error}"))?;
        if !response.status().is_success() {
            return Err(format!("{endpoint}: HTTP {}", response.status()));
        }
        response
            .bytes()
            .map(|bytes| bytes.to_vec())
            .map_err(|error| format!("{endpoint}: {error}"))
    }
}

fn albums_from(value: Option<&Value>) -> Vec<Album> {
    value
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|item| Album {
                    id: text(item.get("id")),
                    name: text(item.get("name")),
                    artist: text(item.get("artist")),
                    cover_art: text(item.get("coverArt")),
                    year: item.get("year").and_then(|v| v.as_i64()),
                    song_count: number(item.get("songCount")) as usize,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn songs_from(value: Option<&Value>) -> Vec<Song> {
    value
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|item| Song {
                    id: text(item.get("id")),
                    title: text(item.get("title")),
                    artist: text(item.get("artist")),
                    album: text(item.get("album")),
                    cover_art: text(item.get("coverArt")),
                    duration: number(item.get("duration")),
                    track: number(item.get("track")),
                    starred: item.get("starred").is_some(),
                    play_count: number(item.get("playCount")),
                    album_id: text(item.get("albumId")),
                    artist_id: text(item.get("artistId")),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A release name without what catalogues spell differently: "(Deluxe
/// Edition)", "[Radio Edit]", " / KATER101", a trailing "EP" or "- Single".
/// Whether two release names mean the same release ("Abbey Road" and
/// "Abbey Road (Remastered 2009)").
pub fn same_release(a: &str, b: &str) -> bool {
    let (a, b) = (release_key(a), release_key(b));
    !a.is_empty() && a == b
}

/// A release name without edition notes in brackets or after a dash.
fn release_key(title: &str) -> String {
    let cut = title.find(['(', '[']).unwrap_or(title.len());
    let head = &title[..cut];
    let head = head.split(" - ").next().unwrap_or(head);
    let key = loose(&bare_title(head));
    if key.is_empty() { loose(title) } else { key }
}

fn bare_title(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.split(" / ").next().unwrap_or_default().trim().to_owned();
    let out = out.trim_end_matches(" - Single").trim_end_matches(" - EP").trim();
    let out = out.strip_suffix(" EP").unwrap_or(out).trim();
    if out.is_empty() { title.trim().to_owned() } else { out.to_owned() }
}

/// The lead artist of "Fynn, Junge Junge, Kyle Pearce" or "A feat. B".
fn first_artist(artist: &str) -> String {
    let lower = artist.to_lowercase();
    let cut = [",", " & ", " feat", " ft.", " x ", " vs"]
        .iter()
        .filter_map(|sep| lower.find(sep))
        .min()
        .unwrap_or(artist.len());
    artist[..cut].trim().to_owned()
}

/// An HTTP client builder that works everywhere. On Android the system's
/// certificate store is reachable only through the JVM, which a native-only
/// app does not set up, so TLS is checked against Mozilla's root list there.
pub fn http_builder() -> reqwest::blocking::ClientBuilder {
    let builder = reqwest::blocking::Client::builder();
    #[cfg(target_os = "android")]
    let builder = {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        match rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map(|config| config.with_root_certificates(roots).with_no_client_auth())
        {
            Ok(config) => builder.tls_backend_preconfigured(config),
            Err(_) => builder,
        }
    };
    builder
}

/// Lowercase letters and digits only, accents folded: "Kölsch" ~ "kolsch".
fn loose(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'ä' | 'á' | 'à' | 'â' => 'a',
            'ö' | 'ó' | 'ò' | 'ô' => 'o',
            'ü' | 'ú' | 'ù' | 'û' => 'u',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            other => other,
        })
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub(crate) fn urlencode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub fn format_duration(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod settings_tests {
    use super::*;

    #[test]
    fn old_api_key_becomes_a_header_row() {
        let mut settings: Settings =
            serde_json::from_str(r#"{"base":"https://m.example","api_key":"k1"}"#).unwrap();
        settings.migrate();
        assert_eq!(settings.headers, vec![Header { name: "X-Api-Key".into(), value: "k1".into() }]);
        // Saved again, the old field is gone and the row stays.
        let saved = serde_json::to_string(&settings).unwrap();
        assert!(!saved.contains("api_key"));
        let mut again: Settings = serde_json::from_str(&saved).unwrap();
        again.migrate();
        assert_eq!(again.headers.len(), 1);
    }

    #[test]
    fn old_settings_file_still_loads() {
        // Fields of older versions (the Music Assistant speakers) are ignored, not an error.
        let raw = r#"{"base":"https://m.example","user":"u","password":"p","speakers_url":"https://ma.example",
            "speakers_token":"t","speakers_headers":[{"name":"X","value":"y"}],"server_downloads":false}"#;
        let settings: Settings = serde_json::from_str(raw).unwrap();
        assert_eq!(settings.base, "https://m.example");
        assert!(!settings.downloads);
        assert!(settings.account.is_none());
        let saved = serde_json::to_string(&settings).unwrap();
        assert!(!saved.contains("speakers"));
        // Without an account the file looks as it always did.
        assert!(!saved.contains("account"));
    }

    #[test]
    fn account_round_trips() {
        let raw = r#"{"base":"https://m.example","user":"jeremy","account":{"issuer":"https://auth.example",
            "client_id":"klang","token_endpoint":"https://auth.example/api/oidc/token","access_token":"a",
            "refresh_token":"r","expires_at":1700000000,"name":"jerematix","later_field":1}}"#;
        let settings: Settings = serde_json::from_str(raw).unwrap();
        let account = settings.account.clone().unwrap();
        assert_eq!((account.refresh_token.as_str(), account.expires_at, account.name.as_str()), ("r", 1_700_000_000, "jerematix"));
        let again: Settings = serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(again.account, Some(account));
    }

    #[test]
    fn playlists_split_by_owner() {
        let list = |name: &str, owner: &str| Playlist { id: name.into(), name: name.into(), owner: owner.into(), ..Default::default() };
        let all = [list("Mine", "jeremy"), list("Hers", "julia"), list("Old", ""), list("Shared", "Jeremy"), list("Zed", "zoe"), list("Hers 2", "Julia")];
        let (mine, others) = by_owner(&all, "JEREMY");
        assert_eq!(mine.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Mine", "Old", "Shared"]);
        let names: Vec<(&str, Vec<&str>)> =
            others.iter().map(|(owner, lists)| (owner.as_str(), lists.iter().map(|p| p.name.as_str()).collect())).collect();
        assert_eq!(names, [("julia", vec!["Hers", "Hers 2"]), ("zoe", vec!["Zed"])]);
    }
}

/// Account mode against a gate and a token endpoint on this machine.
#[cfg(test)]
mod account_tests {
    use super::*;
    use crate::auth::{Account, Session};
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    type Handler = dyn Fn(&str, &str) -> (u16, String) + Send + Sync;

    /// An HTTP server on 127.0.0.1 answering every request with `handler(head, body)`.
    fn serve(handler: Arc<Handler>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let handler = handler.clone();
                std::thread::spawn(move || {
                    let mut data = Vec::new();
                    let mut buffer = [0u8; 4096];
                    let (head, body) = loop {
                        let count = stream.read(&mut buffer).unwrap_or(0);
                        data.extend_from_slice(&buffer[..count]);
                        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&data[..end]).to_string();
                            let length: usize = head
                                .lines()
                                .find_map(|line| line.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                                .unwrap_or(0);
                            while data.len() < end + 4 + length {
                                let count = stream.read(&mut buffer).unwrap_or(0);
                                if count == 0 {
                                    break;
                                }
                                data.extend_from_slice(&buffer[..count]);
                            }
                            break (head, String::from_utf8_lossy(&data[end + 4..]).to_string());
                        }
                        if count == 0 {
                            return;
                        }
                    };
                    let (status, reply) = handler(&head, &body);
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                });
            }
        });
        format!("http://{address}")
    }

    const PING: &str = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","serverVersion":"0.58.0"}}"#;

    /// The gate lets the newest access token through; the token endpoint
    /// hands out a1/r1 → a2/r2 → … and takes each refresh token once.
    struct Issuer {
        base: String,
        refreshes: Arc<AtomicUsize>,
        heads: Arc<Mutex<Vec<String>>>,
    }

    fn issuer() -> Issuer {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let heads = Arc::new(Mutex::new(Vec::new()));
        let (counter, seen) = (refreshes.clone(), heads.clone());
        let base = serve(Arc::new(move |head: &str, body: &str| {
            seen.lock().unwrap().push(head.to_owned());
            let generation = counter.load(Ordering::SeqCst);
            if head.starts_with("POST /token") {
                let wanted = format!("refresh_token=r{generation}");
                if !body.contains("grant_type=refresh_token") || !body.contains("client_id=klang") || !body.split('&').any(|pair| pair == wanted) {
                    return (400, r#"{"error":"invalid_grant","error_description":"rotated"}"#.into());
                }
                let next = counter.fetch_add(1, Ordering::SeqCst) + 1;
                // Slow enough that parallel requests pile up behind one refresh.
                std::thread::sleep(Duration::from_millis(150));
                return (200, format!(r#"{{"access_token":"a{next}","refresh_token":"r{next}","expires_in":3600,"token_type":"bearer"}}"#));
            }
            if head.to_lowercase().contains(&format!("authorization: bearer a{generation}\r")) || head.to_lowercase().ends_with(&format!("authorization: bearer a{generation}")) {
                (200, PING.into())
            } else {
                (401, r#"{"error":"invalid_token"}"#.into())
            }
        }));
        Issuer { base, refreshes, heads }
    }

    fn account(base: &str, generation: usize, expires_in: i64) -> Account {
        Account {
            issuer: base.into(),
            client_id: "klang".into(),
            token_endpoint: format!("{base}/token"),
            access_token: format!("a{generation}"),
            refresh_token: format!("r{generation}"),
            expires_at: (crate::auth::now() as i64 + expires_in) as u64,
            name: "jerematix".into(),
        }
    }

    fn client(base: &str, session: Arc<Session>) -> Client {
        let settings = Settings {
            base: base.into(),
            user: "jeremy".into(),
            headers: vec![Header { name: "X-Api-Key".into(), value: "old-key".into() }],
            basic_user: "gate".into(),
            basic_password: "pw".into(),
            ..Default::default()
        };
        Client::with_session(settings, session).unwrap()
    }

    #[test]
    fn a_401_refreshes_once_retries_and_stores_the_rotated_token() {
        let issuer = issuer();
        let stored: Arc<Mutex<Vec<Option<Account>>>> = Arc::default();
        let keep = stored.clone();
        // a0 is what the gate takes, and it has long to go: no refresh.
        let session = Arc::new(Session::new(Some(account(&issuer.base, 0, 3000))).persisting(move |account| keep.lock().unwrap().push(account.cloned())));
        let client = client(&issuer.base, session.clone());
        assert_eq!(client.ping().unwrap(), "0.58.0");
        assert_eq!(issuer.refreshes.load(Ordering::SeqCst), 0, "a valid token needs no refresh");
        assert!(stored.lock().unwrap().is_empty());

        // A token the gate refuses although it has not run out: 401, one refresh, the request again.
        session.set(Some(Account { access_token: "revoked".into(), ..account(&issuer.base, 0, 3000) }));
        assert_eq!(client.ping().unwrap(), "0.58.0");
        assert_eq!(issuer.refreshes.load(Ordering::SeqCst), 1);
        let now = session.account().unwrap();
        assert_eq!((now.access_token.as_str(), now.refresh_token.as_str()), ("a1", "r1"));
        // The rotated refresh token was handed over to be stored at once.
        assert_eq!(stored.lock().unwrap().last().cloned().flatten().map(|a| a.refresh_token), Some("r1".into()));

        // In account mode neither the gate's headers nor Basic go along, but u does.
        let heads = issuer.heads.lock().unwrap().clone();
        let last = heads.iter().rev().find(|head| head.starts_with("GET /rest/ping")).unwrap().to_lowercase();
        assert!(last.contains("authorization: bearer a1"), "{last}");
        assert!(!last.contains("x-api-key") && !last.contains("basic"), "{last}");
        assert!(last.contains("u=jeremy"), "{last}");
    }

    #[test]
    fn parallel_requests_share_one_refresh() {
        let issuer = issuer();
        // Runs out in 30 s: refreshed before it is sent, by one thread only.
        let session = Arc::new(Session::new(Some(account(&issuer.base, 0, 30))));
        let client = Arc::new(client(&issuer.base, session.clone()));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let client = client.clone();
                std::thread::spawn(move || client.ping())
            })
            .collect();
        for thread in threads {
            assert_eq!(thread.join().unwrap().unwrap(), "0.58.0");
        }
        assert_eq!(issuer.refreshes.load(Ordering::SeqCst), 1);
        assert_eq!(session.account().unwrap().refresh_token, "r1");
    }

    #[test]
    fn a_refused_refresh_signs_out() {
        let issuer = issuer();
        let stored: Arc<Mutex<Vec<Option<Account>>>> = Arc::default();
        let keep = stored.clone();
        // A refresh token the issuer no longer takes, and a token the gate refuses.
        let dead = Account { access_token: "revoked".into(), refresh_token: "r-dead".into(), ..account(&issuer.base, 0, 3000) };
        let session = Arc::new(Session::new(Some(dead)).persisting(move |account| keep.lock().unwrap().push(account.cloned())));
        let client = client(&issuer.base, session.clone());
        let error = client.ping().unwrap_err();
        assert!(error.contains("401"), "{error}");
        assert!(!session.active());
        assert!(session.take_expired());
        assert!(!session.take_expired(), "said once");
        assert_eq!(*stored.lock().unwrap(), vec![None]);
    }

    #[test]
    fn password_mode_sends_the_gate() {
        let heads: Arc<Mutex<Vec<String>>> = Arc::default();
        let seen = heads.clone();
        let base = serve(Arc::new(move |head: &str, _body: &str| {
            seen.lock().unwrap().push(head.to_lowercase());
            (200, PING.into())
        }));
        let client = client(&base, Arc::new(Session::new(None)));
        client.ping().unwrap();
        let head = heads.lock().unwrap()[0].clone();
        assert!(head.contains("x-api-key: old-key") && head.contains("authorization: basic"), "{head}");
        assert!(!head.contains("bearer"), "{head}");
    }
}

/// Against a real server, only on request:
/// `KLANG_BASE=… KLANG_USER=… KLANG_PASSWORD=… KLANG_HEADER='X-Api-Key: …' cargo test live_server -- --ignored`
#[cfg(test)]
mod live_tests {
    use super::*;

    #[test]
    #[ignore]
    fn live_server() {
        let env = |name: &str| std::env::var(name).unwrap_or_default();
        let (name, value) = env("KLANG_HEADER").split_once(':').map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned())).unwrap_or_default();
        let client = Client::new(Settings {
            base: env("KLANG_BASE"),
            user: env("KLANG_USER"),
            password: env("KLANG_PASSWORD"),
            headers: vec![Header { name, value }],
            ..Default::default()
        })
        .unwrap();
        let version = client.ping().unwrap();
        let albums = client.album_list("alphabeticalByName", 5).unwrap();
        let (_, songs) = client.album(&albums[0].id).unwrap();
        let song = &songs[0];
        let before = song.starred;
        client.set_starred(&song.id, !before).unwrap();
        let hearted = client.starred_songs().unwrap().iter().any(|s| s.id == song.id);
        client.set_starred(&song.id, before).unwrap();
        assert_eq!(hearted, !before);
        eprintln!("server {version}, {} albums seen, heart round trip ok on {:?}", albums.len(), song.title);
        // Catalogue search and the server's wish list.
        let found = client.catalogue_search("Milky Chance").unwrap();
        eprintln!("catalogue: {} artists, {} tracks, first {:?}", found.artists.len(), found.tracks.len(), found.tracks.first().map(|t| &t.title));
        let wishes = client.requests().unwrap();
        eprintln!("wishes: {:?}", wishes.iter().map(|w| (&w.kind, &w.title, &w.state)).collect::<Vec<_>>());
        // Streaming: playable long before the file is complete.
        {
            use rodio::Source;
            let download = crate::player::Download::new();
            let started = std::time::Instant::now();
            let worker = {
                let download = download.clone();
                let client = Client::new(client.settings.clone()).unwrap();
                let id = song.id.clone();
                std::thread::spawn(move || client.stream_into(&id, &download))
            };
            let enough = loop {
                let (have, total, done, _) = download.progress();
                if let Some(total) = total {
                    let wanted = total * 30 / song.duration.max(30);
                    if have >= wanted || done {
                        break (have, total, done);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            let at_enough = started.elapsed();
            let total = download.progress().1;
            let mut builder = rodio::Decoder::builder().with_data(crate::player::Track::new(download.clone())).with_seekable(true);
            if let Some(total) = total {
                builder = builder.with_byte_len(total);
            }
            let decoder = builder.build().unwrap();
            let rate = decoder.sample_rate();
            let samples = decoder.take(rate as usize).count();
            let decoded = started.elapsed();
            worker.join().unwrap();
            eprintln!(
                "stream: 30 s in after {at_enough:?} ({} of {} bytes, done={}), first second decoded after {decoded:?} ({samples} samples), whole file after {:?}",
                enough.0, enough.1, enough.2, started.elapsed()
            );
        }
        // Top songs and a counted play.
        let artists = client.artists().unwrap();
        let busiest = artists.iter().max_by_key(|a| a.album_count).unwrap();
        let top = client.top_songs(&busiest.name, 5).unwrap();
        eprintln!("top songs of {}: {:?}", busiest.name, top.iter().map(|s| (&s.title, s.play_count)).collect::<Vec<_>>());
        if std::env::var("KLANG_SCROBBLE").is_ok() {
            client.scrobble(&song.id, true).unwrap();
            let (_, again) = client.album(&albums[0].id).unwrap();
            eprintln!("play count of {:?}: {} -> {}", song.title, song.play_count, again[0].play_count);
        }
        if std::env::var("KLANG_PICTURES").is_err() {
            return;
        }
        // Pictures from outside: count how many artists and cover-less albums find one.
        let artists = client.artists().unwrap();
        let pictured = artists.iter().take(40).filter(|a| client.artist_image(&a.id, &a.name).is_ok()).count();
        eprintln!("artist pictures: {pictured} of {}", artists.len().min(40));
        let bare: Vec<Album> = client
            .album_list("alphabeticalByName", 500)
            .unwrap()
            .into_iter()
            .filter(|a| a.cover_art.is_empty() && !a.name.starts_with('['))
            .collect();
        let found: Vec<&Album> = bare.iter().filter(|a| client.catalogue_cover(&a.artist, &a.name).is_ok()).collect();
        eprintln!("catalogue covers: {} of {} cover-less albums", found.len(), bare.len());
        for album in bare.iter().filter(|a| !found.iter().any(|f| f.id == a.id)).take(12) {
            eprintln!("  none: {} - {}", album.artist, album.name);
        }
    }
}

#[cfg(test)]
mod version_tests {
    use super::wish_key;

    #[test]
    fn live_is_not_the_studio_song() {
        assert_ne!(wish_key("Milky Chance", "Synchronize (Live From Vienna)"), wish_key("Milky Chance", "Synchronize"));
        assert_eq!(wish_key("Milky Chance", "Synchronize (Live From Vienna)"), wish_key("Milky Chance", "Synchronize (Live)"));
        assert_eq!(wish_key("Milky Chance", "Stolen Dance (Remastered 2019)"), wish_key("Milky Chance", "Stolen Dance"));
        assert_eq!(wish_key("Oasis", "Live Forever"), wish_key("Oasis", "Live Forever"));
        assert_ne!(wish_key("Oasis", "Live Forever (Live at Knebworth)"), wish_key("Oasis", "Live Forever"));
        assert_eq!(wish_key("Milky Chance", "Tainted Love (FM4 Session)"), wish_key("Milky Chance", "Tainted Love (Live From Vienna)"));
        assert_eq!(wish_key("Milky Chance", "Alive"), wish_key("Milky Chance", "Alive"));
        assert_eq!(wish_key("Milky Chance", "Cocoon _Live From Vienna_"), wish_key("Milky Chance", "Cocoon (Live From Vienna)"));
        assert_ne!(wish_key("Milky Chance", "Cocoon _Live From Vienna_"), wish_key("Milky Chance", "Cocoon"));
        assert_eq!(wish_key("The Beatles", "Oh_ Darling _2019 Mix_"), wish_key("The Beatles", "Oh_ Darling (2019 Mix)"));
        assert_ne!(wish_key("A", "Song (Sped Up)"), wish_key("A", "Song"));
    }
}

#[cfg(test)]
mod live_album_tests {
    use super::*;

    /// Which Milky Chance catalogue albums the server has song by song.
    #[test]
    #[ignore]
    fn catalogue_albums_on_server() {
        let env = |name: &str| std::env::var(name).unwrap_or_default();
        let (name, value) = env("KLANG_HEADER").split_once(':').map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned())).unwrap_or_default();
        let client = Client::new(Settings {
            base: env("KLANG_BASE"),
            user: env("KLANG_USER"),
            password: env("KLANG_PASSWORD"),
            headers: vec![Header { name, value }],
            ..Default::default()
        })
        .unwrap();
        let mut library = std::collections::HashSet::new();
        for song in client.library_songs_of("Milky Chance").unwrap() {
            for artist in credited(&song.artist) {
                library.insert(wish_key(artist, &song.title));
            }
            library.insert(wish_key(&song.artist, &song.title));
        }
        let page = client.catalogue_artist_by_name("Milky Chance").unwrap().unwrap();
        for album in page.albums {
            let tracks = client.catalogue_album(album.id).unwrap().tracks;
            let here = tracks.iter().filter(|t| library.contains(&wish_key(&t.artist, &t.title))).count();
            eprintln!("{here:>2}/{:<2} {}", tracks.len(), album.title);
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use crate::player::Download;
    use crate::test_http::{serve, Request, Response};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn client(base: String) -> Client {
        Client::new(Settings { base, user: "julia".into(), password: "x".into(), ..Default::default() }).unwrap()
    }

    fn wait(what: &str, check: impl Fn() -> bool) {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while !check() {
            assert!(std::time::Instant::now() < until, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Opening an album fetched its whole first song in case it was played:
    /// 24 MB of FLAC for a look at Neurotica on Julia's phone. Fetched ahead,
    /// a song now stops after its first two pieces; played, the rest comes;
    /// dropped unplayed, the fetch ends.
    #[test]
    fn a_song_fetched_ahead_stops_after_its_first_seconds() {
        let file: Arc<Vec<u8>> = Arc::new((0..5_000_000u32).map(|i| (i % 251) as u8).collect());
        let requests = Arc::new(AtomicUsize::new(0));
        let (served, counted) = (file.clone(), requests.clone());
        let base = serve(Arc::new(move |request: &Request| {
            counted.fetch_add(1, Ordering::SeqCst);
            Response::ranged(request, &served)
        }));
        let client = Arc::new(client(base));

        let ahead = Download::ahead();
        let (into, by) = (ahead.clone(), client.clone());
        let fetch = std::thread::spawn(move || by.stream_into("song", &into));
        wait("the first seconds", || ahead.progress().0 >= 2 << 20);
        std::thread::sleep(Duration::from_millis(300));
        let (have, total, done, _) = ahead.progress();
        assert_eq!((have, total, done), (2 << 20, Some(5_000_000), false), "fetched on past the first two pieces");
        assert_eq!(requests.load(Ordering::SeqCst), 2);

        // Played: the rest comes, and the file is whole.
        ahead.want();
        wait("the rest", || ahead.progress().2);
        fetch.join().unwrap();
        let (have, _, _, error) = ahead.progress();
        assert_eq!((have, error), (5_000_000, None));

        // Dropped before it was played: the fetch ends there.
        requests.store(0, Ordering::SeqCst);
        let dropped = Download::ahead();
        let (into, by) = (dropped.clone(), client.clone());
        let fetch = std::thread::spawn(move || by.stream_into("other", &into));
        wait("the first seconds", || dropped.progress().0 >= 2 << 20);
        dropped.cancel();
        fetch.join().unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 2);
        assert!(dropped.progress().2);
    }

    /// The artist's shuffle gathers every song of every album of theirs,
    /// once each; an album that fails is left out.
    #[test]
    fn artist_songs_come_from_every_album() {
        let base = serve(Arc::new(|request: &Request| {
            let id = request.query("id").unwrap_or_default();
            match request.path() {
                "/rest/getArtist.view" => Response::json(
                    r#"{"subsonic-response":{"status":"ok","artist":{"id":"ar-1","album":[{"id":"al-1"},{"id":"al-2"},{"id":"al-3"},{"id":"al-4"},{"id":"al-5"}]}}}"#,
                ),
                "/rest/getAlbum.view" if id == "al-4" => Response::new(500, "broken"),
                "/rest/getAlbum.view" => {
                    // al-5 is a single that is also on al-1.
                    let songs = match id.as_str() {
                        "al-5" => r#"[{"id":"al-1-s1","title":"Single"}]"#.to_owned(),
                        _ => format!(r#"[{{"id":"{id}-s1","title":"One"}},{{"id":"{id}-s2","title":"Two"}}]"#),
                    };
                    Response::json(&format!(r#"{{"subsonic-response":{{"status":"ok","album":{{"id":"{id}","song":{songs}}}}}}}"#))
                }
                _ => Response::new(404, ""),
            }
        }));
        let songs = client(base).artist_songs("ar-1").unwrap();
        let ids: Vec<&str> = songs.iter().map(|song| song.id.as_str()).collect();
        assert_eq!(ids, ["al-1-s1", "al-1-s2", "al-2-s1", "al-2-s2", "al-3-s1", "al-3-s2"]);
    }
}

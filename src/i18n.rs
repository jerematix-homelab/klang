//! The app's words in English and German.
//!
//! Every text on screen goes through [`t`] (or one of the small helpers below
//! for texts with numbers or names in them), so a missing translation is a
//! compile error rather than a German word in an English app. The language
//! follows the system unless the settings pick one.

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
}

/// The language setting: the system's, or a fixed one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    #[default]
    System,
    En,
    De,
}

/// Anything unknown (a language of a newer version, a broken value) is
/// "System", so the settings file always loads.
impl<'de> Deserialize<'de> for Choice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Option::<String>::deserialize(deserializer).ok().flatten().as_deref() {
            Some("en") => Choice::En,
            Some("de") => Choice::De,
            _ => Choice::System,
        })
    }
}

impl Choice {
    pub fn lang(self) -> Lang {
        match self {
            Choice::System => system(),
            Choice::En => Lang::En,
            Choice::De => Lang::De,
        }
    }
}

/// German when the system's preferred language is German, else English.
pub fn system() -> Lang {
    match sys_locale::get_locale() {
        Some(locale) if locale.to_lowercase().starts_with("de") => Lang::De,
        _ => Lang::En,
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

#[cfg(test)]
thread_local! {
    /// Tests run side by side: each picks its language for its own thread.
    pub static TEST_LANG: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

pub fn lang() -> Lang {
    #[cfg(test)]
    if let Some(lang) = TEST_LANG.with(|cell| cell.get()) {
        return lang;
    }
    if CURRENT.load(Ordering::Relaxed) == Lang::De as u8 {
        Lang::De
    } else {
        Lang::En
    }
}

fn de() -> bool {
    lang() == Lang::De
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Albums,
    Artists,
    Artist,
    ArtistCaps,
    ArtistInCatalogue,
    AlbumInCatalogue,
    Search,
    SearchHint,
    Favorites,
    YourHearts,
    TabHearts,
    TabOffline,
    OnThisDevice,
    Library,
    RecentlyPlayed,
    MyPlaylists,
    Title,
    Songs,
    Popular,
    Queue,
    Lyrics,
    Settings,
    Back,
    BackShortcut,
    ForwardShortcut,
    Reload,
    Connecting,
    SignOut,
    Language,
    LanguageSystem,
    ShowMissing,
    ShowMissingHint,
    ConnectTitle,
    User,
    UserHint,
    Password,
    Headers,
    Value,
    RemoveHeader,
    AddHeader,
    BasicUser,
    BasicPassword,
    Connect,
    /// Only Android has its own paste link.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Paste,
    PleaseFill,
    DetailsMissing,
    WrongLogin,
    GateRefused,
    Unreachable,
    NotFound,
    RequestFailed,
    SpeakersPrefix,
    EchoMissing,
    EchoDown,
    WishPrefix,
    WishesPrefix,
    CataloguePrefix,
    PlayAll,
    ShufflePlay,
    ShuffleOn,
    ShuffleOff,
    Shuffled,
    Mute,
    Unmute,
    NothingPlaying,
    TapToPlay,
    NowPlaying,
    /// The TV's player when nothing plays.
    SelectToPlay,
    /// Under the TV's login title: how to type with the remote.
    TvTypeHint,
    /// The on-screen keyboard's key that closes it.
    Done,
    UpNext,
    Clear,
    QueueEmpty,
    QueueEmptyHint,
    QueueEndHint,
    PlayNext,
    AddToQueue,
    RemoveFromQueue,
    Heart,
    Unheart,
    GoToAlbum,
    GoToArtist,
    SaveToDevice,
    SaveToDeviceHint,
    RemoveFromDevice,
    LookingForLyrics,
    NoLyrics,
    NoLyricsHint,
    LyricsHint,
    NothingOnDevice,
    OfflineHint,
    LoadingAlbums,
    LoadingArtists,
    LoadingPlaylists,
    LoadingTracks,
    LoadingFavorites,
    LoadingCatalogue,
    NoAlbums,
    NoArtists,
    NoPlaylists,
    NoTracks,
    NoHearts,
    WhatToHear,
    SearchEmptyHint,
    Searching,
    NothingFound,
    TryOtherSearch,
    InCatalogue,
    MoreInCatalogue,
    NotOnServer,
    NotOnServerOnRequest,
    Play,
    Get,
    GetAlbum,
    GetAllAlbums,
    Podcasts,
    /// Search: podcasts found that are subscribed already.
    YourPodcasts,
    Subscribe,
    Subscribed,
    AutoEpisodes,
    LoadingPodcast,
    NoEpisodes,
    Requested,
    Loading,
    OnServer,
    LidarrLoading,
    LidarrAll,
    WishNotFound,
    TryAgain,
    PlayOn,
    PlayOnSpeaker,
    PlayOnSpeakerAlexa,
    ThisPhone,
    ThisComputer,
    BackHere,
    NoSpeakers,
    SignInFirst,
    PlaySomethingFirst,
    /// The login's main button when the server offers account login.
    SignInWithAccount,
    AccountHint,
    /// The Navidrome password form, folded under the account button.
    SignInWithPassword,
    Or,
    WaitingForBrowser,
    Cancel,
    /// The refresh token was refused: back at the login.
    SignInAgain,
    SessionExpired,
    AccountPrefix,
    AccountFailed,
    AccountDenied,
    AccountStateMismatch,
    AccountNoCode,
    AccountUnavailable,
    /// The page the browser shows after the desktop sign-in, and its time limit.
    #[cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]
    BrowserDone,
    #[cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]
    BrowserFailed,
    #[cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]
    AccountTimeout,
    ShuffleArtist,
    GatheringSongs,
    NoArtistSongs,
    Log,
    LogHint,
    LogEmpty,
    Copy,
    Copied,
    #[cfg_attr(not(target_os = "ios"), allow(dead_code))]
    LogInFiles,
    NotConnected,
}

/// The text for `key` in the current language.
pub fn t(key: Key) -> &'static str {
    match lang() {
        Lang::De => german(key),
        Lang::En => english(key),
    }
}

fn german(key: Key) -> &'static str {
    use Key::*;
    match key {
        Albums => "Alben",
        Artists => "Künstler",
        Artist => "Künstler",
        ArtistCaps => "KÜNSTLER",
        ArtistInCatalogue => "KÜNSTLER · IM KATALOG",
        AlbumInCatalogue => "ALBUM · IM KATALOG",
        Search => "Suche",
        SearchHint => "Suchen…",
        Favorites => "Lieblingssongs",
        YourHearts => "Deine Herzen",
        TabHearts => "Herzen",
        TabOffline => "Geladen",
        OnThisDevice => "Auf diesem Gerät",
        Library => "Bibliothek",
        RecentlyPlayed => "Zuletzt gehört",
        MyPlaylists => "Meine Playlists",
        Title => "Titel",
        Songs => "Titel",
        Popular => "Beliebt",
        Queue => "Warteschlange",
        Lyrics => "Songtext",
        Settings => "Einstellungen",
        Back => "Zurück",
        BackShortcut => "Zurück  (⌘[)",
        ForwardShortcut => "Vor  (⌘])",
        Reload => "Neu laden",
        Connecting => "Verbinde…",
        SignOut => "Abmelden",
        Language => "Sprache / Language",
        LanguageSystem => "System",
        ShowMissing => "Auch Musik zeigen, die noch fehlt",
        ShowMissingHint => "Suche und Künstler zeigen dann alles, was es gibt. Ein Tipp auf den Pfeil holt es auf deinen Server.",
        ConnectTitle => "Navidrome / Subsonic verbinden",
        User => "Benutzer",
        UserHint => "Navidrome-Benutzer",
        Password => "Passwort",
        Headers => "Header",
        Value => "Wert",
        RemoveHeader => "Header entfernen",
        AddHeader => "+ Header hinzufügen",
        BasicUser => "Basic-Auth-Benutzer",
        BasicPassword => "Basic-Auth-Passwort",
        Connect => "Verbinden",
        Paste => "Einfügen",
        PleaseFill => "Bitte ausfüllen",
        DetailsMissing => "Es fehlen Angaben",
        WrongLogin => "Navidrome: Benutzer oder Passwort falsch",
        GateRefused => "Gateway lässt nicht durch: Header (X-Api-Key) prüfen",
        Unreachable => "Server nicht erreichbar",
        NotFound => "Nicht gefunden",
        RequestFailed => "Anfrage fehlgeschlagen",
        SpeakersPrefix => "Lautsprecher",
        EchoMissing => "Lautsprecher: der Server kennt /klang-echo noch nicht",
        EchoDown => "Lautsprecher: der Lautsprecher-Dienst antwortet nicht",
        WishPrefix => "Wunsch",
        WishesPrefix => "Wünsche",
        CataloguePrefix => "Katalog",
        PlayAll => "Alles abspielen",
        ShufflePlay => "Zufällig abspielen",
        ShuffleOn => "Zufallswiedergabe an",
        ShuffleOff => "Zufallswiedergabe aus",
        Shuffled => "· zufällig",
        Mute => "Stumm",
        Unmute => "Ton an",
        NothingPlaying => "Nichts läuft",
        TapToPlay => "Tipp auf einen Titel, um ihn zu spielen.",
        NowPlaying => "Läuft gerade",
        SelectToPlay => "Wähle ein Album oder einen Titel und drücke OK.",
        TvTypeHint => "Feld wählen und OK drücken: Die Bildschirmtastatur öffnet sich.",
        Done => "Fertig",
        UpNext => "Als Nächstes",
        Clear => "Leeren",
        QueueEmpty => "Nichts in der Warteschlange",
        QueueEmptyHint => "Spiel ein Album oder eine Playlist, oder wähle per Rechtsklick „Als Nächstes spielen“.",
        QueueEndHint => "Danach ist Schluss. Rechtsklick auf einen Titel: „Zur Warteschlange hinzufügen“.",
        PlayNext => "Als Nächstes spielen",
        AddToQueue => "Zur Warteschlange hinzufügen",
        RemoveFromQueue => "Aus der Warteschlange entfernen",
        Heart => "Herz geben",
        Unheart => "Herz entfernen",
        GoToAlbum => "Zum Album",
        GoToArtist => "Zum Künstler",
        SaveToDevice => "Aufs Gerät laden",
        SaveToDeviceHint => "Aufs Gerät laden (offline hören)",
        RemoveFromDevice => "Vom Gerät löschen",
        LookingForLyrics => "Songtext wird gesucht…",
        NoLyrics => "Kein Songtext gefunden",
        NoLyricsHint => "Weder dein Server noch LRCLIB kennen den Text zu diesem Song.",
        LyricsHint => "Spiel einen Song, dann steht hier sein Text.",
        NothingOnDevice => "Noch nichts auf dem Gerät",
        OfflineHint => "Tipp bei einem Album oder einer Playlist auf den Pfeil, bei einem Song aufs „…“-Menü. Was hier liegt, spielt auch ohne Netz.",
        LoadingAlbums => "Alben werden geladen…",
        LoadingArtists => "Künstler werden geladen…",
        LoadingPlaylists => "Playlists werden geladen…",
        LoadingTracks => "Titel werden geladen…",
        LoadingFavorites => "Lieblingssongs werden geladen…",
        LoadingCatalogue => "Katalog wird geladen…",
        NoAlbums => "keine Alben",
        NoArtists => "keine Künstler",
        NoPlaylists => "keine Playlists",
        NoTracks => "Keine Titel",
        NoHearts => "Noch keine Herzen: tipp bei einem Titel aufs Herz.",
        WhatToHear => "Was möchtest du hören?",
        SearchEmptyHint => "Künstler, Alben oder Songs: aus deiner Bibliothek und allem, was es sonst gibt.",
        Searching => "Es wird gesucht…",
        NothingFound => "Nichts gefunden",
        TryOtherSearch => "Versuch es mit einem anderen Suchbegriff.",
        InCatalogue => "Im Katalog",
        MoreInCatalogue => "Mehr im Katalog",
        NotOnServer => "noch nicht auf deinem Server",
        NotOnServerOnRequest => "noch nicht auf deinem Server · auf Wunsch geladen",
        Play => "Abspielen",
        Get => "Laden",
        GetAlbum => "Album laden",
        GetAllAlbums => "Alle Alben laden",
        Podcasts => "Podcasts",
        YourPodcasts => "Deine Podcasts",
        Subscribe => "Abonnieren",
        Subscribed => "Abonniert",
        AutoEpisodes => "Neue Folgen automatisch laden",
        LoadingPodcast => "Folgen werden geladen…",
        NoEpisodes => "Keine Folgen im Feed",
        Requested => "angefragt…",
        Loading => "wird geladen…",
        OnServer => "auf dem Server",
        LidarrLoading => "Lidarr lädt",
        LidarrAll => "Lidarr lädt alle Alben",
        WishNotFound => "nicht gefunden",
        TryAgain => "Nochmal versuchen",
        PlayOn => "Abspielen auf",
        PlayOnSpeaker => "Auf Lautsprecher abspielen",
        PlayOnSpeakerAlexa => "Auf Lautsprecher abspielen (Alexa, …)",
        ThisPhone => "Dieses Handy",
        ThisComputer => "Dieser Computer",
        BackHere => "Spielt wieder hier",
        NoSpeakers => "Der Server kennt noch keine Lautsprecher.",
        SignInFirst => "Erst anmelden",
        PlaySomethingFirst => "Erst etwas abspielen, dann auf einen Lautsprecher schicken",
        SignInWithAccount => "Mit Server-Konto anmelden",
        AccountHint => "Die Anmeldung deines Servers öffnet sich im Browser, mit Zwei-Faktor wie gewohnt.",
        SignInWithPassword => "Mit Navidrome-Passwort anmelden",
        Or => "oder",
        WaitingForBrowser => "Anmeldung im Browser…",
        Cancel => "Abbrechen",
        SignInAgain => "Bitte neu anmelden",
        SessionExpired => "Die Anmeldung ist abgelaufen oder wurde widerrufen.",
        AccountPrefix => "Server-Konto",
        AccountFailed => "Anmeldung mit dem Server-Konto hat nicht geklappt",
        AccountDenied => "Anmeldung abgelehnt",
        AccountStateMismatch => "Die Antwort gehört zu keiner Anmeldung von hier (state)",
        AccountNoCode => "Antwort ohne Code",
        AccountUnavailable => "Der Server bietet keine Anmeldung mit Konto an",
        BrowserDone => "Angemeldet. Zurück zu klang.",
        BrowserFailed => "Anmeldung abgebrochen. Zurück zu klang.",
        AccountTimeout => "Keine Antwort aus dem Browser (5 Minuten)",
        ShuffleArtist => "Zufällig abspielen",
        GatheringSongs => "Sammle Songs …",
        NoArtistSongs => "Keine Songs von diesem Artist auf dem Server",
        Log => "Protokoll",
        LogHint => "Was beim Laden und Abspielen passiert ist, Zeiten in UTC. Wenn etwas nicht geht: kopieren und mitschicken.",
        LogEmpty => "Noch nichts protokolliert.",
        Copy => "Kopieren",
        Copied => "Protokoll kopiert",
        LogInFiles => "Auch in der Dateien-App: Auf meinem iPhone › klang › klang-log.txt",
        NotConnected => "Keine Verbindung zum Server",
    }
}

fn english(key: Key) -> &'static str {
    use Key::*;
    match key {
        Albums => "Albums",
        Artists => "Artists",
        Artist => "Artist",
        ArtistCaps => "ARTIST",
        ArtistInCatalogue => "ARTIST · IN THE CATALOGUE",
        AlbumInCatalogue => "ALBUM · IN THE CATALOGUE",
        Search => "Search",
        SearchHint => "Search…",
        Favorites => "Favorites",
        YourHearts => "Your hearts",
        TabHearts => "Hearts",
        TabOffline => "Offline",
        OnThisDevice => "On this device",
        Library => "Library",
        RecentlyPlayed => "Recently played",
        MyPlaylists => "My playlists",
        Title => "Title",
        Songs => "Songs",
        Popular => "Popular",
        Queue => "Queue",
        Lyrics => "Lyrics",
        Settings => "Settings",
        Back => "Back",
        BackShortcut => "Back  (⌘[)",
        ForwardShortcut => "Forward  (⌘])",
        Reload => "Reload",
        Connecting => "Connecting…",
        SignOut => "Sign out",
        Language => "Sprache / Language",
        LanguageSystem => "System",
        ShowMissing => "Also show music you don’t have yet",
        ShowMissingHint => "Search and artist pages then show everything there is. Tap the arrow to fetch it to your server.",
        ConnectTitle => "Connect to Navidrome / Subsonic",
        User => "User",
        UserHint => "Navidrome user",
        Password => "Password",
        Headers => "Headers",
        Value => "Value",
        RemoveHeader => "Remove header",
        AddHeader => "+ Add header",
        BasicUser => "Basic auth user",
        BasicPassword => "Basic auth password",
        Connect => "Connect",
        Paste => "Paste",
        PleaseFill => "Please fill in",
        DetailsMissing => "Some details are missing",
        WrongLogin => "Navidrome: wrong user or password",
        GateRefused => "The gateway refused: check the headers (X-Api-Key)",
        Unreachable => "Server unreachable",
        NotFound => "Not found",
        RequestFailed => "Request failed",
        SpeakersPrefix => "Speakers",
        EchoMissing => "Speakers: the server has no /klang-echo",
        EchoDown => "Speakers: the speaker service does not answer",
        WishPrefix => "Request",
        WishesPrefix => "Requests",
        CataloguePrefix => "Catalogue",
        PlayAll => "Play all",
        ShufflePlay => "Shuffle",
        ShuffleOn => "Shuffle on",
        ShuffleOff => "Shuffle off",
        Shuffled => "· shuffled",
        Mute => "Mute",
        Unmute => "Unmute",
        NothingPlaying => "Nothing playing",
        TapToPlay => "Tap a track to play it.",
        NowPlaying => "Now playing",
        SelectToPlay => "Pick an album or a track and press Select.",
        TvTypeHint => "Pick a field and press Select to type with the on-screen keyboard.",
        Done => "Done",
        UpNext => "Up next",
        Clear => "Clear",
        QueueEmpty => "Nothing in the queue",
        QueueEmptyHint => "Play an album or a playlist, or right-click a track and pick “Play next”.",
        QueueEndHint => "Nothing after this. Right-click a track: “Add to queue”.",
        PlayNext => "Play next",
        AddToQueue => "Add to queue",
        RemoveFromQueue => "Remove from queue",
        Heart => "Add heart",
        Unheart => "Remove heart",
        GoToAlbum => "Go to album",
        GoToArtist => "Go to artist",
        SaveToDevice => "Save to device",
        SaveToDeviceHint => "Save to this device (play offline)",
        RemoveFromDevice => "Remove from device",
        LookingForLyrics => "Looking for lyrics…",
        NoLyrics => "No lyrics found",
        NoLyricsHint => "Neither your server nor LRCLIB has lyrics for this song.",
        LyricsHint => "Play a song to see its lyrics here.",
        NothingOnDevice => "Nothing on this device yet",
        OfflineHint => "Tap the arrow on an album or playlist, or the “…” menu on a song. What’s here plays without a connection.",
        LoadingAlbums => "Loading albums…",
        LoadingArtists => "Loading artists…",
        LoadingPlaylists => "Loading playlists…",
        LoadingTracks => "Loading tracks…",
        LoadingFavorites => "Loading favorites…",
        LoadingCatalogue => "Loading the catalogue…",
        NoAlbums => "no albums",
        NoArtists => "no artists",
        NoPlaylists => "no playlists",
        NoTracks => "No tracks",
        NoHearts => "No hearts yet: tap the heart on a track.",
        WhatToHear => "What do you want to hear?",
        SearchEmptyHint => "Artists, albums or songs: from your library and everything else out there.",
        Searching => "Searching…",
        NothingFound => "Nothing found",
        TryOtherSearch => "Try a different search.",
        InCatalogue => "In the catalogue",
        MoreInCatalogue => "More in the catalogue",
        NotOnServer => "not on your server yet",
        NotOnServerOnRequest => "not on your server yet · fetched on request",
        Play => "Play",
        Get => "Get",
        GetAlbum => "Get album",
        GetAllAlbums => "Get all albums",
        Podcasts => "Podcasts",
        YourPodcasts => "Your podcasts",
        Subscribe => "Subscribe",
        Subscribed => "Subscribed",
        AutoEpisodes => "Fetch new episodes automatically",
        LoadingPodcast => "Loading episodes…",
        NoEpisodes => "No episodes in the feed",
        Requested => "requested…",
        Loading => "loading…",
        OnServer => "on the server",
        LidarrLoading => "Lidarr is fetching",
        LidarrAll => "Lidarr is fetching all albums",
        WishNotFound => "not found",
        TryAgain => "Try again",
        PlayOn => "Play on",
        PlayOnSpeaker => "Play on a speaker",
        PlayOnSpeakerAlexa => "Play on a speaker (Alexa, …)",
        ThisPhone => "This phone",
        ThisComputer => "This computer",
        BackHere => "Playing here again",
        NoSpeakers => "The server knows no speakers yet.",
        SignInFirst => "Sign in first",
        PlaySomethingFirst => "Play something first, then send it to a speaker",
        SignInWithAccount => "Sign in with server account",
        AccountHint => "Your server's sign-in opens in the browser, two-factor and all.",
        SignInWithPassword => "Sign in with Navidrome password",
        Or => "or",
        WaitingForBrowser => "Signing in in the browser…",
        Cancel => "Cancel",
        SignInAgain => "Please sign in again",
        SessionExpired => "The sign-in ran out or was revoked.",
        AccountPrefix => "Server account",
        AccountFailed => "Signing in with the server account didn't work",
        AccountDenied => "Sign-in declined",
        AccountStateMismatch => "The answer belongs to no sign-in from here (state)",
        AccountNoCode => "Answer without a code",
        AccountUnavailable => "The server offers no account sign-in",
        BrowserDone => "Signed in. Back to klang.",
        BrowserFailed => "Sign-in cancelled. Back to klang.",
        AccountTimeout => "No answer from the browser within 5 minutes",
        ShuffleArtist => "Shuffle play",
        GatheringSongs => "Gathering songs …",
        NoArtistSongs => "No songs of this artist on the server",
        Log => "Log",
        LogHint => "What loading and playing did, times in UTC. When something doesn't work: copy it and send it along.",
        LogEmpty => "Nothing logged yet.",
        Copy => "Copy",
        Copied => "Log copied",
        LogInFiles => "Also in the Files app: On My iPhone › klang › klang-log.txt",
        NotConnected => "No connection to the server",
    }
}

// Texts with a number or a name in them.

/// "3 Alben" or "1 Album".
pub fn albums(count: usize) -> String {
    match (de(), count) {
        (true, 1) => "1 Album".to_owned(),
        (true, _) => format!("{count} Alben"),
        (false, 1) => "1 album".to_owned(),
        (false, _) => format!("{count} albums"),
    }
}

/// "12 Titel" or "12 tracks".
pub fn tracks(count: usize) -> String {
    match (de(), count) {
        (true, _) => format!("{count} Titel"),
        (false, 1) => "1 track".to_owned(),
        (false, _) => format!("{count} tracks"),
    }
}

/// "24 Releases".
pub fn releases(count: usize) -> String {
    if de() { format!("{count} Releases") } else { format!("{count} releases") }
}

/// Fans in thousands: "812 Tsd. Fans".
pub fn fans(thousands: u64) -> String {
    if de() { format!("{thousands} Tsd. Fans") } else { format!("{thousands}k fans") }
}

/// "Bitte ausfüllen: Server, Passwort".
pub fn please_fill(fields: &str) -> String {
    format!("{}: {fields}", t(Key::PleaseFill))
}

pub fn up_next(title: &str) -> String {
    if de() { format!("Als Nächstes: {title}") } else { format!("Up next: {title}") }
}

pub fn queued(title: &str) -> String {
    if de() { format!("In der Warteschlange: {title}") } else { format!("Added to the queue: {title}") }
}

/// " · 3 werden geladen", after the size on the device.
pub fn downloading(count: usize) -> String {
    if de() { format!(" · {count} werden geladen") } else { format!(" · {count} downloading") }
}

pub fn failed(why: &str) -> String {
    if de() { format!("Fehlgeschlagen: {why}") } else { format!("Failed: {why}") }
}

pub fn device_file_error(error: &str) -> String {
    if de() { format!("Datei auf dem Gerät: {error}") } else { format!("File on this device: {error}") }
}

/// "Songtext: LRCLIB".
pub fn lyrics_from(source: &str) -> String {
    format!("{}: {source}", t(Key::Lyrics))
}

pub fn retry_in(why: &str, seconds: f64) -> String {
    if de() { format!("{why} · neuer Versuch in {seconds:.0} s") } else { format!("{why} · retrying in {seconds:.0} s") }
}

pub fn arrived(title: &str) -> String {
    if de() { format!("„{title}“ ist jetzt auf dem Server") } else { format!("“{title}” is on the server now") }
}

pub fn fetching_then_play(title: &str) -> String {
    if de() { format!("„{title}“ wird geladen und spielt dann") } else { format!("Fetching “{title}”, it plays once it’s there") }
}

pub fn casting_to(speaker: &str) -> String {
    if de() { format!("Spielt gleich auf {speaker}") } else { format!("Starting on {speaker}") }
}

pub fn playing_on(speaker: &str) -> String {
    if de() { format!("Spielt auf {speaker}") } else { format!("Playing on {speaker}") }
}

pub fn sending_to(speaker: &str) -> String {
    if de() { format!("Schicke an {speaker} …") } else { format!("Sending to {speaker} …") }
}

/// A song the player could not play, and why.
pub fn cannot_play(title: &str, undecodable: bool) -> String {
    match (de(), undecodable) {
        (true, true) => format!("„{title}“ lässt sich nicht abspielen (Format oder kaputte Datei)"),
        (true, false) => format!("„{title}“: kein Audio-Ausgang frei, nochmal auf Play tippen"),
        (false, true) => format!("Can't play “{title}” (format or broken file)"),
        (false, false) => format!("“{title}”: no audio output free, tap play again"),
    }
}

/// The song's download has not moved for a while; it keeps trying.
pub fn server_slow(why: &str) -> String {
    let why = if why.is_empty() { String::new() } else { format!(" ({why})") };
    if de() { format!("Der Server liefert gerade nichts, klang versucht es weiter{why}") } else { format!("The server sends nothing right now, klang keeps trying{why}") }
}

/// Under results searched as you type: Return searches the catalogue and podcasts too.
pub fn search_more() -> &'static str {
    match (de(), cfg!(any(target_os = "ios", target_os = "android"))) {
        (true, true) => "„Suchen“ auf der Tastatur sucht auch im Katalog und bei Podcasts.",
        (true, false) => "Die Eingabetaste sucht auch im Katalog und bei Podcasts.",
        (false, true) => "“Search” on the keyboard also looks in the catalogue and podcasts.",
        (false, false) => "Return also searches the catalogue and podcasts.",
    }
}

/// The speaker played to the end, or was stopped there.
pub fn speaker_stopped(speaker: &str) -> String {
    if de() { format!("{speaker} spielt nichts mehr") } else { format!("{speaker} stopped playing") }
}

/// The speaker (or the server in front of it) no longer answers.
pub fn speaker_lost(speaker: &str) -> String {
    if de() { format!("{speaker} antwortet nicht mehr") } else { format!("{speaker} stopped answering") }
}

pub fn connected(version: &str) -> String {
    if de() { format!("Verbunden · Navidrome {version}") } else { format!("Connected · Navidrome {version}") }
}

/// "2019 · im Katalog".
pub fn year_in_catalogue(year: &str) -> String {
    if de() { format!("{year} · im Katalog") } else { format!("{year} · in the catalogue") }
}

/// " · 3 schon auf dem Server", after an album's track count.
pub fn already_on_server(count: usize) -> String {
    if de() { format!(" · {count} schon auf dem Server") } else { format!(" · {count} already on the server") }
}

/// "Angemeldet als jerematix", in the settings.
pub fn signed_in_as(name: &str) -> String {
    if de() { format!("Angemeldet als {name}") } else { format!("Signed in as {name}") }
}

/// The heading over someone else's playlists: "Von Julia".
pub fn from_owner(owner: &str) -> String {
    let mut letters = owner.trim().chars();
    let name: String = letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default();
    if de() { format!("Von {name}") } else { format!("From {name}") }
}

/// A failed request to an extension: "Wunsch: HTTP 502".
pub fn prefixed(prefix: Key, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", t(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_and_a_lenient_setting() {
        TEST_LANG.with(|cell| cell.set(Some(Lang::De)));
        assert_eq!(t(Key::PlayAll), "Alles abspielen");
        assert_eq!(albums(1), "1 Album");
        TEST_LANG.with(|cell| cell.set(Some(Lang::En)));
        assert_eq!(t(Key::PlayAll), "Play all");
        assert_eq!(tracks(1), "1 track");
        let choice: Choice = serde_json::from_str("\"fr\"").unwrap();
        assert_eq!(choice, Choice::System);
        let choice: Choice = serde_json::from_str("\"de\"").unwrap();
        assert_eq!(choice, Choice::De);
        assert_eq!(from_owner("jeremy"), "From Jeremy");
        TEST_LANG.with(|cell| cell.set(Some(Lang::De)));
        assert_eq!(from_owner("élodie"), "Von Élodie");
    }
}

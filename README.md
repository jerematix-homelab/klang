# klang

A small, fast, native music client for **Navidrome** and any other
**Subsonic/OpenSubsonic** server. Written in Rust with egui: one window, no
browser engine, no web app, about 10 MB. The same code runs on macOS, on the
iPhone and on Android, and speaks English and German.

It exists because most Subsonic clients either cannot talk to a server that
sits behind an authenticating reverse proxy, or carry a whole Chromium with
them. klang sends the proxy's headers itself.

<p>
  <img src="docs/screenshots/desktop.jpg" alt="klang on macOS: the album grid" width="640">
  <img src="docs/screenshots/phone-albums.jpg" alt="klang on a phone: albums" width="180">
  <img src="docs/screenshots/phone-player.jpg" alt="klang on a phone: the player" width="180">
</p>

## Features

- Albums (a grid of covers), artists, playlists, search as you type
- Album, playlist and artist pages; artists lead with their best-known songs
  (the server's top list via Last.fm if configured, else Deezer's charts, else
  what was played most)
- Queue: playing from a list keeps the list; play next, add to queue, remove,
  reorder; shuffle; previous/next, seek, volume and mute
- Hearts: stored on the server (Subsonic `star`), so every client sees them
- Plays are counted on the server (Subsonic `scrobble`)
- Streams start after the first seconds are in; the next song loads ahead
- Offline: save albums, playlists or songs on the device and play them
  without a connection
- Lyrics: the server's own, else LRCLIB's; timed lines follow the music
- Lock screen and Control Center on the iPhone (Now Playing, remote buttons),
  playback in the background
- Pictures from outside when the server has none: artist photos from
  Navidrome's agents, then Deezer; album covers from Deezer, then iTunes
- The catalogue: search and artist pages also list what Deezer knows and your
  library lacks, to browse
- English and German, following the system language; switch it in the settings
- Two auth layers, because self-hosted servers usually sit behind a proxy:
  Subsonic token auth for Navidrome itself, plus any number of static headers
  (`X-Api-Key`, a Cloudflare Access pair, …) and/or HTTP Basic for the proxy
- Or one account for both, when the server offers it: sign in in the browser
  (OpenID Connect, two-factor included) on macOS and the iPhone (see below)
- Phone layout below 600 pt width: tabs, a mini player, a full-screen player,
  swipes
- TV layout on Android TV and Fire TV, for the remote alone (see below)
- With the optional server extensions (see below): fetch missing music to
  your server from the catalogue, a play history shared between devices, and
  playing on Alexa speakers

## Connect

Fill in the server URL, your Navidrome user and password. If a reverse proxy
asks for its own credentials first, unfold **Gateway (optional)** and add them:

| Field | Meaning |
| --- | --- |
| Server | `https://music.example.org` (no trailing slash needed) |
| User / Password | your Navidrome login |
| Gateway → Headers | name and value, sent on every request to the server; add as many rows as the proxy needs (`X-Api-Key` is only the placeholder) |
| Gateway → Basic auth | sent as `Authorization: Basic …` when set |

If the server offers account login (see below), the form leads with **Sign in
with OIDC** and the password form folds away underneath it.

The gate credentials go to your server only, never to the outside services
below. Settings are stored in `~/Library/Application Support/klang/settings.json`
on macOS and in the app's own storage on iOS and Android. Older settings files
with a single `api_key` are read as an `X-Api-Key` header row.

## Build

You need a Rust toolchain (`rustup`).

macOS:

```bash
cargo build --release
./target/release/klang
./scripts/make-app.sh            # a double-clickable /Applications/klang.app
```

The bundle is unsigned; run `xattr -cr /Applications/klang.app` if Gatekeeper
complains. `scripts/make-icon.py` draws the app icon into `assets/icon/`.

iPhone (needs Xcode, `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`):

```bash
./scripts/make-ios.sh sim        # Simulator build: target/ios/sim/klang.app
./scripts/make-ios.sh device     # a device build; needs KLANG_IOS_IDENTITY and KLANG_IOS_PROFILE
./scripts/install-iphone.sh      # build, sign with your Apple ID in Xcode (xcodegen) and install
./scripts/release-ios.sh "what to test"   # TestFlight: archive, upload, groups, beta review
```

`release-ios.sh` uses the shared `testflight` tool on Jeremy's Mac (App Store
Connect team API key, skill "testflight"); no Xcode sign-in. App Store Connect
assigns the build number; bump `MARKETING_VERSION` in `ios/project.yml` for a
new version.

Android (sideloaded APK; needs the Android SDK and NDK, `cargo install cargo-apk`
and `rustup target add aarch64-linux-android`):

```bash
export ANDROID_HOME=~/Library/Android/sdk
export ANDROID_NDK_ROOT=$(ls -d ~/Library/Android/sdk/ndk/* | tail -1)
export CARGO_APK_RELEASE_KEYSTORE=~/.android/klang-release.keystore
export CARGO_APK_RELEASE_KEYSTORE_PASSWORD=…
./scripts/make-apk.sh            # -> target/release/apk/klang.apk
```

`make-apk.sh` runs `cargo apk build --release --lib` and packs the APK once
more with the TV banner (`android:banner`), a field cargo-apk does not have.
Plain `cargo apk build --release --lib` works too; the TV launcher then shows
no tile for klang. Keep the keystore: an update installs over the old app only
with the same key.

### Android TV and Fire TV

The same APK runs on phones and TVs. On a TV (the system reports the
television UI mode or the leanback feature) klang switches to a layout for the
sofa: large type inside a 5 % safe margin, a rail on the left (albums, artists,
playlists, favorites, search, now playing, settings) and a full-screen player
with the lyrics. Everything works with the remote: the D-pad moves the focus
to the nearest control, Select presses it, Back goes back (and on the start
screen to the TV's home, the music plays on), play/pause, next, previous,
rewind and fast-forward control playback. `KLANG_TV=1 cargo run` shows the TV
layout on the desktop (arrows, Enter, Escape for Back, which closes the
window on the start screen).

Text fields (login, search) open klang's own on-screen keyboard on Select: the
system keyboard does not show for a NativeActivity on Android TV, it gets no
text field to type into. From a computer, typing into the focused field also
works: `adb shell input text 'https://music.example.org'`.

Install on a Fire TV: Settings → My Fire TV → Developer options → ADB
debugging on (tap "About → Fire TV Stick" seven times to see the developer
options), and note the IP address under About → Network. Then:

```bash
adb connect 192.168.0.42:5555          # the Fire TV's address; confirm on the TV
adb install -r target/release/apk/klang.apk
```

Without a computer: put the APK on a web server you control, install the
Downloader app from the Amazon Appstore, allow it under Developer options →
Install unknown apps, and open the APK's URL in Downloader. klang then appears
under Apps.

**Forks:** the bundle id / Android package `cloud.laudinger.klang` (in
`Cargo.toml`, `ios/project.yml`, `scripts/`) belongs to the original app.
Change it to your own reverse domain before you sign and ship a build.

`cargo test` renders the real UI headlessly into `target/preview/*.png`, in
German and English, which is how layout changes are checked without opening a
window. Against a real server, on request only:
`KLANG_BASE=… KLANG_USER=… KLANG_PASSWORD=… cargo test live_server -- --ignored`.

## Account login (optional)

Instead of a Navidrome password plus the gate's key, a server can offer one
account: its gate checks an OpenID Connect token and tells Navidrome who it
is. klang asks `GET {base}/_gate/sso` (no auth) once the server address is
filled in; only a 2xx JSON answer with `issuer` and `client_id` shows the
button. Anything else (404, an HTML page, a timeout) means no account login
there. Not on Android and Android TV yet: the password form stays there.

| Request | Answer |
| --- | --- |
| `GET {base}/_gate/sso` (no auth) | `{"issuer", "client_id", "scope"}`, e.g. `"scope": "openid profile groups offline_access"` |
| `GET {issuer}/.well-known/openid-configuration` | `authorization_endpoint`, `token_endpoint`, and `issuer` equal to the one above |
| `GET {base}/_gate/me` with the Bearer token | `{"user": "<Navidrome user>"}` |

The issuer runs Authorization Code with PKCE (S256) and `state` for a public
client (no secret, `token_endpoint_auth_method: none`), and hands out refresh
tokens (`offline_access`; rotating them on every refresh is fine). Register
these redirect URIs:

| Platform | Redirect URI |
| --- | --- |
| iPhone | `klang://oauth/callback` (ASWebAuthenticationSession, which reuses Safari's session; no URL scheme is registered for it) |
| macOS, Linux, Windows | `http://127.0.0.1:53683/callback` (a one-shot listener while the browser is open, 5 minutes at most) |

Signed in, every request to `{base}` carries `Authorization: Bearer <access
token>`: Subsonic `/rest/*` including streams, downloads and cover art,
`/klang-requests/*`, `/klang-echo/*` and `/_gate/me`. The gate headers and
Basic auth are not sent then. An app key (`X-App-Key`, set at the login or in
the settings) goes along with every request to the server, account or not; a
403 whose body says `app key required` asks for it without signing out. klang still sends Subsonic's `u` (the name from
`/_gate/me`, which may differ from the account's) and `t`/`s` so the URLs keep
their shape; Navidrome should go by the gate. A token that runs out within a minute is refreshed
before it is sent, and a 401 from the gate (`WWW-Authenticate: Bearer
error="invalid_token"`) gets one refresh and the request once more. A refused
refresh (`invalid_grant`, or 400/401 from the token endpoint) drops the tokens
and shows the login with "Please sign in again". The tokens are kept in the iOS Keychain or, on desktop, in
settings.json under `account`, a rotated refresh token at once; signing out
forgets them.

## Optional server extensions

klang works with a plain Navidrome. Two optional HTTP services, reachable on
the **same base URL** as Navidrome and behind the **same gate** (klang sends
the same headers and Basic auth), unlock more. klang probes both once after
login: a service counts as present only if its probe answers with a 2xx
status and a JSON array. Anything else (404, an HTML error page, a timeout)
means absent, and the features that need it are hidden.

All bodies are JSON. Ids are Navidrome's (Subsonic) ids unless noted.

### `klang-requests`: fetch missing music, shared history

Without it the catalogue only browses (no fetch buttons), and the history
falls back to Navidrome's recently played albums.

| Request | Body | Answer |
| --- | --- | --- |
| `GET {base}/klang-requests/` (the probe) | | array of requests, newest first |
| `POST {base}/klang-requests/track` | `{"artist", "title", "album"}` | one request |
| `POST {base}/klang-requests/artist` | `{"name"}`: fetch every album of the artist | one request |
| `GET {base}/klang-requests/history` | | array of places, newest first |
| `POST {base}/klang-requests/history` | one place | any 2xx |

A **request**: `{"id", "kind": "track" | "artist", "state": "queued" | "loading" | "done" | "failed", "detail", "artist", "title", "name"}`.
`detail` is a short reason shown next to a failed one; `name` is the artist of
an `artist` request. klang polls `GET /klang-requests/` every few seconds while
one of its requests is `queued` or `loading`, matches them by artist and
title, and once a track is `done` looks it up in Navidrome (by artist) to play
it. How the service gets the music (Lidarr, a downloader, a person) is up to
it; it only has to end up in Navidrome's library.

A **place**: `{"kind": "album" | "playlist" | "artist" | "favorites", "id", "name", "cover"}`,
where `cover` is a Navidrome cover art id (or klang's own picture key). klang
posts one whenever music starts from an album, playlist, artist page or the
favorites.

### `klang-echo`: play on speakers

Without it there is no speaker button. The service plays Navidrome songs on
speakers (for example Alexa devices) that stream from the server themselves;
klang only sends ids and commands.

| Request | Body | Answer |
| --- | --- | --- |
| `GET {base}/klang-echo/speakers` (the probe) | | `[{"id", "name", "kind"}]`, `kind` e.g. `"alexa"` |
| `POST {base}/klang-echo/play` | `{"device", "song_ids": [...], "offset_ms"}` | any 2xx |
| `POST {base}/klang-echo/control` | `{"device", "action": "pause" \| "resume" \| "volume", "volume"}` | any 2xx |
| `GET {base}/klang-echo/status?device={id}` | | `{"song_id", "position_ms", "playing"}` |

`device` is a speaker's `id`. `play` plays the songs in order, the first from
`offset_ms`. `volume` is 0.0–1.0 and only set with `"action": "volume"`
(otherwise `null`). `status` answers with an empty `song_id` when the speaker
is idle; klang asks every 3 seconds while it plays there. On errors, answer
with a non-2xx status and `{"error": "…"}`, which klang shows.

## Privacy

klang talks to your server and, without any account or key, to a few public
services: the Deezer API (catalogue search, artist pages, pictures and top
lists), the iTunes Search API (album covers your server lacks) and LRCLIB
(lyrics). Artist photos also come from the image URLs Navidrome's artist info
names (usually Last.fm). Those services get artist, album and song names,
never your server address or credentials. There is no analytics, no tracking and no account of ours.

## Fonts

The UI is set in [Inter](https://rsms.me/inter/) (regular and semibold, Latin
subsets), embedded from `assets/fonts/` under the SIL Open Font License
(`assets/fonts/OFL.txt`).

## Deutsch

klang ist ein schneller, nativer Musik-Client für Navidrome und andere
Subsonic-Server, für macOS, iPhone und Android. Die App spricht Deutsch und
Englisch und folgt der Systemsprache; in den Einstellungen lässt sich die
Sprache fest wählen. Zum Verbinden reichen Server-Adresse, Benutzer und
Passwort; steht ein Reverse-Proxy davor, kommen seine Header oder Basic-Auth
unter „Gateway (optional)“ dazu. Bietet der Server eine Anmeldung mit Konto an
(`/_gate/sso`, siehe „Account login“), meldet sich klang auf dem Mac und dem
iPhone im Browser mit diesem einen Konto an, Zwei-Faktor inklusive; Passwort
und Gateway-Schlüssel braucht es dann nicht. Die optionalen Server-Erweiterungen und das,
was die App nach außen schickt, sind oben beschrieben.

## License

MIT

## Self-hosting

No server yet? [`server/`](server/README.md) is a Docker Compose setup with
Navidrome, Lidarr and klang-server behind Caddy (automatic HTTPS), plus
optional Soulseek, YouTube and a private Alexa skill:
`cd server && cp .env.example .env && docker compose up -d`.

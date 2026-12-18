//! Headless preview harness: `cargo test` renders the real UI into PNGs.
//!
//! Runs real frames through `egui::Context::run` (no window, no GPU, no
//! network) and rasterizes the tessellated triangles into PNGs under
//! target/preview so the layout can be inspected.

use super::*;

type Textures = HashMap<egui::TextureId, egui::ColorImage>;

struct Shot {
    ctx: egui::Context,
    app: App,
    textures: Textures,
    time: f64,
    size: egui::Vec2,
    /// Player states the real audio thread cannot be put into from a test.
    playing: Option<bool>,
    loading: bool,
    /// Keys for the next frame, e.g. the remote's arrows.
    events: Vec<egui::Event>,
}

fn album(id: &str, name: &str, artist: &str, year: i64) -> Album {
    Album {
        id: id.into(),
        name: name.into(),
        artist: artist.into(),
        cover_art: format!("cover-{id}"),
        year: Some(year),
        song_count: 11,
    }
}

fn song(id: &str, title: &str, artist: &str, album_name: &str, track: u64, duration: u64) -> Song {
    Song {
        id: id.into(),
        title: title.into(),
        artist: artist.into(),
        album: album_name.into(),
        cover_art: "cover-al-1".into(),
        duration,
        track,
        starred: false,
        play_count: 0,
        album_id: "al-1".into(),
        artist_id: "a-1".into(),
    }
}

fn library() -> Vec<Album> {
    [
        ("al-1", "K.O.O.K", "Tocotronic", 1999),
        ("al-2", "Das Land", "Die Sterne", 2002),
        ("al-3", "III", "Moderat", 2016),
        ("al-4", "Mute", "Apparat", 2021),
        ("al-5", "Blau", "Kraftklub", 2014),
        ("al-6", "Wall of Eyes", "The Smile", 2024),
        ("al-7", "22, A Million", "Bon Iver", 2016),
        ("al-8", "Funeral", "Arcade Fire", 2004),
        ("al-9", "Von Dup bis Zynismus (Deluxe Edition)", "Die Fantastischen Vier", 2018),
        ("al-10", "Ænima", "Tool", 1996),
        ("al-11", "Schlager für Fortgeschrittene", "Tocotronic", 2020),
        ("al-12", "Lieder über Liebe", "AnnenMayKantereit", 2023),
    ]
    .into_iter()
    .map(|(id, name, artist, year)| album(id, name, artist, year))
    .collect()
}

fn tracks() -> Vec<Song> {
    [
        ("s-1", "Ich habe geträumt, ich war wach", 262),
        ("s-2", "K.O.O.K", 301),
        ("s-3", "Let There Be Snow", 214),
        ("s-4", "Free Hospital", 277),
        ("s-5", "Zurück ohne Antwort", 233),
        ("s-6", "Am Bunker von Larochelle", 188),
        ("s-7", "Papatya feat. Ælita, Tamara & Alice", 245),
        ("s-8", "Sonne", 312),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (id, title, duration))| song(id, title, "Tocotronic", "K.O.O.K", index as u64 + 1, duration))
    .collect()
}

fn artists() -> Vec<Artist> {
    [
        ("a-1", "Tocotronic", 14),
        ("a-2", "Die Sterne", 9),
        ("a-3", "Moderat", 3),
        ("a-4", "Apparat", 7),
        ("a-5", "Kraftklub", 6),
        ("a-6", "The Smile", 2),
        ("a-7", "Bon Iver", 1),
        ("a-8", "Arcade Fire", 8),
        ("a-9", "Die Fantastischen Vier", 17),
        ("a-10", "Tool", 5),
        ("a-11", "AnnenMayKantereit", 6),
        ("a-12", "Nilüfer Yanya", 4),
        ("a-13", "Édith Piaf", 22),
    ]
    .into_iter()
    .map(|(id, name, count)| Artist { id: id.into(), name: name.into(), album_count: count })
    .collect()
}

fn playlists() -> Vec<Playlist> {
    [
        ("p-1", "Fahrrad", 42),
        ("p-2", "Küche & Sonntag", 118),
        ("p-3", "Nachts wach", 27),
        ("p-4", "Zum Aufräumen", 9),
        ("p-5", "Regen in Hamburg", 63),
    ]
    .into_iter()
    .map(|(id, name, count)| Playlist {
        id: id.into(),
        name: name.into(),
        song_count: count,
        cover_art: format!("cover-{id}"),
        owner: String::new(),
    })
    .collect()
}

/// Julia's view of the server: two of her own, Jeremy's public ones, one of Zoe's.
fn shared_playlists() -> Vec<Playlist> {
    [
        ("p-11", "Yoga am Morgen", 21, "julia"),
        ("p-12", "Lieblingslieder 2026", 74, "Julia"),
        ("p-1", "Fahrrad", 42, "jeremy"),
        ("p-2", "Küche & Sonntag", 118, "jeremy"),
        ("p-3", "Nachts wach", 27, "jeremy"),
        ("p-5", "Regen in Hamburg", 63, "jeremy"),
        ("p-13", "Roadtrip Süden", 35, "zoe"),
    ]
    .into_iter()
    .map(|(id, name, count, owner)| Playlist {
        id: id.into(),
        name: name.into(),
        song_count: count,
        cover_art: format!("cover-{id}"),
        owner: owner.into(),
    })
    .collect()
}

impl Shot {
    /// The login of a server that offers account login (`/_gate/sso`).
    fn account_login(&mut self, size: egui::Vec2) -> &mut App {
        let app = self.scene(size);
        app.logged_in = false;
        app.sso = Some((app.settings.base.clone(), Some(crate::auth::Sso {
            issuer: "https://auth.example.org".into(),
            client_id: "klang".into(),
            scope: "openid profile groups offline_access".into(),
        })));
        app
    }

    /// Signed in with the server account as Julia.
    fn as_julia(&mut self) {
        self.app.settings.user = "julia".into();
        self.app.session = Arc::new(crate::auth::Session::new(Some(crate::auth::Account {
            name: "Julia".into(),
            expires_at: crate::auth::now() + 3600,
            ..Default::default()
        })));
    }
}

/// A synthetic band photo: a stage-lit backdrop with a figure in silhouette.
fn photo_png(seed: u32) -> Vec<u8> {
    use image::{ImageFormat, Rgb, RgbImage};
    let (w, h) = (640u32, 640u32);
    let hue = (seed * 67 % 360) as f32;
    let light = |k: f32| -> [f32; 3] {
        let h6 = hue / 60.0;
        let x = 1.0 - (h6 % 2.0 - 1.0).abs();
        let (r, g, b) = match h6 as u32 {
            0 => (1.0, x, 0.0),
            1 => (x, 1.0, 0.0),
            2 => (0.0, 1.0, x),
            3 => (0.0, x, 1.0),
            4 => (x, 0.0, 1.0),
            _ => (1.0, 0.0, x),
        };
        [r * k, g * k, b * k]
    };
    let image = RgbImage::from_fn(w, h, |x, y| {
        let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
        // A spot from the upper left, haze, and the figure: head and shoulders.
        let spot = (1.0 - ((u - 0.3).powi(2) + (v - 0.2).powi(2)).sqrt() * 1.6).max(0.0);
        let head = (u - 0.55).powi(2) / 0.012 + (v - 0.42).powi(2) / 0.018 < 1.0;
        let body = v > 0.58 && (u - 0.55).abs() < 0.08 + (v - 0.58) * 0.9;
        let rim = (u - 0.52).powi(2) / 0.014 + (v - 0.41).powi(2) / 0.02 < 1.0 && !head;
        let base = light(0.12 + 0.75 * spot);
        let px = if head || body {
            [base[0] * 0.08, base[1] * 0.08, base[2] * 0.08]
        } else if rim {
            light(0.9)
        } else {
            base
        };
        Rgb(px.map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8))
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A synthetic cover: two-tone gradient with a disc, hue from the seed.
fn cover_png(seed: u32) -> Vec<u8> {
    use image::{ImageFormat, Rgb, RgbImage};
    let size = 400u32;
    let hsv = |h: f32, s: f32, v: f32| -> [u8; 3] {
        let (c, x, m) = (v * s, v * s * (1.0 - (h / 60.0 % 2.0 - 1.0).abs()), v - v * s);
        let (r, g, b) = match h as u32 / 60 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        [((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8]
    };
    let hue = (seed * 53) % 360;
    let (dark, light) = (hsv(hue as f32, 0.6, 0.28), hsv(((hue + 45) % 360) as f32, 0.75, 0.92));
    // Three motifs so the grid reads like a real, varied library.
    let image = RgbImage::from_fn(size, size, |x, y| {
        let (u, v) = (x as f32 / size as f32, y as f32 / size as f32);
        let t = match seed % 3 {
            0 => {
                let disc = (u - 0.62).powi(2) + (v - 0.36).powi(2) < 0.05;
                if disc { 0.9 } else { u * 0.7 + v * 0.3 }
            }
            1 => {
                let r = ((u - 0.5).powi(2) + (v - 0.55).powi(2)).sqrt();
                if ((r * 14.0) as u32).is_multiple_of(2) && r < 0.42 { 0.85 } else { 0.15 + v * 0.3 }
            }
            _ => {
                let stripe = (((v + u * 0.25) * 9.0) as u32).is_multiple_of(3);
                if stripe { 0.9 } else { 0.2 + u * 0.4 }
            }
        };
        let mix = |k: usize| (dark[k] as f32 * (1.0 - t) + light[k] as f32 * t) as u8;
        Rgb([mix(0), mix(1), mix(2)])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

impl Shot {
    fn new(size: egui::Vec2) -> Self {
        // German, as the screenshots always were; `preview_english` switches.
        crate::i18n::TEST_LANG.with(|lang| lang.set(Some(crate::i18n::Lang::De)));
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(2.0);
        let (tx, rx) = channel();
        let app = App {
            settings: Settings {
                base: "https://music.example.org".into(),
                ..Default::default()
            },
            logged_in: true,
            reconnect_at: None,
            reconnect_tries: 0,
            trying_new_login: false,
            client: Some(Arc::new(Client::new(Settings::default()).unwrap())),
            // The owner's setup: both extensions answer.
            extensions: Extensions { requests: true, echo: true },
            upcoming_sent: String::new(),
            swipe: None,
            swipe_last: None,
            mini_rect: None,
            cover_rect: None,
            lyrics: None,
            lyric_line: None,
            offline: crate::offline::Offline::open(std::env::temp_dir().join(format!("klang-offline-test-{}", std::process::id()))),
            view: View::Albums,
            artists: Vec::new(),
            albums: Vec::new(),
            artist_albums: Vec::new(),
            artist_top: Vec::new(),
            artist_top_ready: true,
            page_height: 800.0,
            album: None,
            songs: Vec::new(),
            playlists: Vec::new(),
            search: String::new(),
            search_hit: SearchHit::default(),
            now_playing: None,
            queue: Vec::new(),
            streams: Vec::new(),
            recent: Vec::new(),
            catalogue: None,
            wishes: HashMap::new(),
            wishes_checked: 0.0,
            refresh_search_at: None,
            catalogue_artist: None,
            catalogue_album: None,
            catalogue_library: HashMap::new(),
            catalogue_tracklists: HashMap::new(),
            podcast_hits: Vec::new(),
            podcast_page: None,
            podcast_songs: Vec::new(),
            podcasts: Vec::new(),
            podcast_checked: 0.0,
            play_on_arrival: None,
            sheet: None,
            settings_open: false,
            focus_search: false,
            speakers_open: false,
            speakers: None,
            casting: None,
            player_rect: None,
            echo_paused: false,
            echo_now: None,
            echo_poll_at: 0.0,
            cast_at: 0.0,
            echo_failures: 0,
            echo_released: None,
            start_at: None,
            echo_wanted: None,
            echo_first: None,
            echo_settle_until: 0.0,
            notice: None,
            notice_at: None,
            typed_at: None,
            announced: None,
            scrobbled: None,
            hearts: HashSet::new(),
            shuffle: false,
            queue_source: Vec::new(),
            volume: 0.7,
            muted: false,
            back: Vec::new(),
            forward: Vec::new(),
            textures: Covers::default(),
            tints: HashMap::new(),
            pending_covers: HashSet::new(),
            failed_covers: HashSet::new(),
            cover_retry_at: HashMap::new(),
            cover_queue: Arc::default(),
            searched: String::new(),
            artist_shuffle: None,
            stall_told: None,
            tx,
            rx,
            player: Player::spawn(),
            loading: 0,
            status: None,
            login_error: None,
            show_gateway: false,
            session: Arc::new(crate::auth::Session::new(None)),
            sso: None,
            sso_asked: String::new(),
            sso_typed: (String::new(), 0.0),
            signing_in: None,
            show_password_form: false,
            ready: Ready::SETTLED,
            stream_pending: false,
            autoplay: None,
            playback: Playback::default(),
            tv: None,
        };
        Self {
            ctx,
            app,
            textures: HashMap::new(),
            time: 10.0,
            size,
            playing: None,
            loading: false,
            events: Vec::new(),
        }
    }

    /// Feed covers through the real message path so the decode + texture code runs.
    fn covers(&mut self, ids: &[&str]) {
        for (index, id) in ids.iter().enumerate() {
            let _ = self.app.tx.send(cover_msg((*id).to_owned(), &cover_png(index as u32 + 1)));
        }
    }

    fn frame(&mut self, pointer: Option<egui::Pos2>, click: Option<egui::Pos2>) -> Vec<egui::ClippedPrimitive> {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::default(), self.size)),
            time: Some(self.time),
            ..Default::default()
        };
        self.time += 0.05;
        input.events.append(&mut self.events);
        if let Some(tv) = &mut self.app.tv {
            tv.filter(&mut input);
        }
        if let Some(p) = pointer {
            input.events.push(egui::Event::PointerMoved(p));
        }
        if let Some(p) = click {
            input.events.push(egui::Event::PointerMoved(p));
            input.events.push(egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            });
            input.events.push(egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            });
        }
        let output = self.ctx.run(input, |ctx| {
            self.app.pump(ctx);
            self.app.playback = Playback::of(&self.app.player, self.app.stream_pending);
            self.app.playback.playing = self.playing.unwrap_or(false);
            if self.playing.is_some() {
                self.app.playback.active = true;
                self.app.playback.elapsed = 83;
                self.app.playback.position_ms = 83_000;
            }
            self.app.playback.loading = self.loading;
            if self.app.tv.is_some() {
                self.app.tv_input(ctx);
            }
            self.app.draw(ctx);
            self.app.tv_end_frame(ctx);
        });
        for (id, delta) in output.textures_delta.set {
            let egui::ImageData::Color(image) = delta.image;
            match (delta.pos, self.textures.get_mut(&id)) {
                // A partial update, e.g. new glyphs in the font atlas: patch it in.
                (Some([x, y]), Some(texture)) => {
                    let width = texture.size[0];
                    for row in 0..image.size[1] {
                        for column in 0..image.size[0] {
                            texture.pixels[(y + row) * width + x + column] =
                                image.pixels[row * image.size[0] + column];
                        }
                    }
                }
                _ => {
                    self.textures.insert(id, (*image).clone());
                }
            }
        }
        self.ctx.tessellate(output.shapes, self.ctx.pixels_per_point())
    }

    /// Raw texel as 0..1, the way the shader samples an sRGB-unaware texture.
    fn sample(texture: &egui::ColorImage, uv: egui::Pos2, nearest: bool) -> [f32; 4] {
        let (w, h) = (texture.size[0] as i32, texture.size[1] as i32);
        let texel = |x: i32, y: i32| {
            let x = x.clamp(0, w - 1) as usize;
            let y = y.clamp(0, h - 1) as usize;
            let c = texture.pixels[y * w as usize + x].to_array();
            std::array::from_fn(|k| c[k] as f32 / 255.0)
        };
        let (x, y) = (uv.x * w as f32 - 0.5, uv.y * h as f32 - 0.5);
        if nearest {
            return texel((x + 0.5).floor() as i32, (y + 0.5).floor() as i32);
        }
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (t00, t10) = (texel(x0 as i32, y0 as i32), texel(x0 as i32 + 1, y0 as i32));
        let (t01, t11) = (texel(x0 as i32, y0 as i32 + 1), texel(x0 as i32 + 1, y0 as i32 + 1));
        std::array::from_fn(|k| {
            (t00[k] * (1.0 - fx) + t10[k] * fx) * (1.0 - fy)
                + (t01[k] * (1.0 - fx) + t11[k] * fx) * fy
        })
    }

    fn to_linear(x: f32) -> f32 {
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    }

    fn to_srgb(x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.003_130_8 {
            x * 12.92
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        }
    }

    /// Mirrors the glow pipeline: tint * texel in gamma space, then the sRGB
    /// framebuffer linearizes and blends premultiplied, in linear light.
    fn paint(&self, primitives: &[egui::ClippedPrimitive], name: &str) {
        let scale = self.ctx.pixels_per_point();
        let (w, h) = ((self.size.x * scale) as usize, (self.size.y * scale) as usize);
        let mut canvas = vec![[0.0f32; 4]; w * h];
        for px in &mut canvas {
            px[3] = 1.0;
        }
        let screen = egui::Rect::from_min_size(egui::Pos2::default(), self.size);
        let mut triangles = 0usize;
        for prim in primitives {
            let egui::epaint::Primitive::Mesh(mesh) = &prim.primitive else { continue };
            let Some(texture) = self.textures.get(&mesh.texture_id) else { continue };
            let font = mesh.texture_id == egui::TextureId::Managed(0);
            let clip = prim.clip_rect.intersect(screen);
            for triangle in mesh.triangles() {
                triangles += 1;
                let [a, b, c] = triangle.map(|i| mesh.vertices[i as usize]);
                let (ax, ay) = (a.pos.x, a.pos.y);
                let (bx, by) = (b.pos.x, b.pos.y);
                let (cx, cy) = (c.pos.x, c.pos.y);
                let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
                if area.abs() < 1e-9 {
                    continue;
                }
                let inv = 1.0 / area;
                let x_min = ax.min(bx).min(cx).max(clip.left()).max(0.0);
                let x_max = ax.max(bx).max(cx).min(clip.right()).min(self.size.x);
                let y_min = ay.min(by).min(cy).max(clip.top()).max(0.0);
                let y_max = ay.max(by).max(cy).min(clip.bottom()).min(self.size.y);
                let i0 = (x_min * scale).floor() as usize;
                let i1 = ((x_max * scale).ceil() as usize).min(w);
                let j0 = (y_min * scale).floor() as usize;
                let j1 = ((y_max * scale).ceil() as usize).min(h);
                let tint = [a.color, b.color, c.color].map(|color| {
                    let c = color.to_array();
                    std::array::from_fn::<f32, 4, _>(|k| c[k] as f32 / 255.0)
                });
                let (ta, tb, tc) = (tint[0], tint[1], tint[2]);
                for j in j0..j1 {
                    let py = (j as f32 + 0.5) / scale;
                    for i in i0..i1 {
                        let px = (i as f32 + 0.5) / scale;
                        let wa = ((bx - px) * (cy - py) - (by - py) * (cx - px)) * inv;
                        let wb = ((cx - px) * (ay - py) - (cy - py) * (ax - px)) * inv;
                        let wc = 1.0 - wa - wb;
                        if wa < -0.001 || wb < -0.001 || wc < -0.001 {
                            continue;
                        }
                        let uv = egui::pos2(
                            wa * a.uv.x + wb * b.uv.x + wc * c.uv.x,
                            wa * a.uv.y + wb * b.uv.y + wc * c.uv.y,
                        );
                        let texel = Self::sample(texture, uv, font);
                        let frag = std::array::from_fn::<f32, 4, _>(|k| {
                            (wa * ta[k] + wb * tb[k] + wc * tc[k]) * texel[k]
                        });
                        let mut src = [0.0; 4];
                        for k in 0..3 {
                            src[k] = Self::to_linear(frag[k]);
                        }
                        src[3] = frag[3];
                        let keep = 1.0 - src[3];
                        let dst = &mut canvas[j * w + i];
                        for k in 0..4 {
                            dst[k] = src[k] + dst[k] * keep;
                        }
                    }
                }
            }
        }
        let image = image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
            let c = canvas[y as usize * w + x as usize];
            // The backend dithers by default (eframe `NativeOptions::dithering`);
            // without it a software render shows banding the GPU never produces.
            let (nx, ny) = (x as f32, y as f32);
            let noise = (52.9829189 * ((0.06711056 * nx + 0.00583715 * ny).fract())).fract();
            let dither = (noise - 0.5) * 0.95 / 255.0;
            let channel = |v: f32| ((Self::to_srgb(v) + dither) * 255.0 + 0.5) as u8;
            image::Rgba([channel(c[0]), channel(c[1]), channel(c[2]), 255])
        });
        std::fs::create_dir_all("target/preview").unwrap();
        image.save(format!("target/preview/{name}.png")).unwrap();
        eprintln!("preview {name}: {triangles} triangles");
    }
}

const FULL: egui::Vec2 = egui::vec2(1180.0, 760.0);
const MIN: egui::Vec2 = egui::vec2(820.0, 560.0);

impl Shot {
    /// A clean screen with the app logged in and every list answered.
    fn scene(&mut self, size: egui::Vec2) -> &mut App {
        self.ctx = egui::Context::default();
        install_style(&self.ctx);
        self.ctx.set_pixels_per_point(2.0);
        self.textures.clear();
        self.size = size;
        self.events.clear();
        let app = &mut self.app;
        app.tv = None;
        app.lyrics = None;
        app.view = View::Albums;
        app.logged_in = true;
        app.artists.clear();
        app.albums.clear();
        app.album = None;
        app.songs.clear();
        app.playlists.clear();
        app.search.clear();
        app.search_hit = SearchHit::default();
        app.now_playing = None;
        app.queue.clear();
        app.textures = Covers::default();
        app.tints.clear();
        app.pending_covers.clear();
        app.failed_covers.clear();
        app.status = Some("Server 0.58.0".into());
        app.login_error = None;
        app.show_gateway = false;
        // The fixture server was asked already and offers no account login.
        app.session = Arc::new(crate::auth::Session::new(None));
        app.sso_asked = app.settings.base.clone();
        app.sso = Some((app.settings.base.clone(), None));
        app.signing_in = None;
        app.show_password_form = false;
        app.settings.user.clear();
        app.back.clear();
        app.forward.clear();
        app.hearts.clear();
        app.speakers_open = false;
        app.settings_open = false;
        app.sheet = None;
        app.catalogue = None;
        app.recent.clear();
        app.wishes.clear();
        app.speakers = None;
        app.casting = None;
        app.shuffle = false;
        app.queue_source.clear();
        app.artist_albums.clear();
        app.artist_top.clear();
        app.artist_shuffle = None;
        app.searched.clear();
        app.podcast_hits.clear();
        app.loading = 0;
        app.stream_pending = false;
        app.autoplay = None;
        app.playback = Playback::default();
        app.ready = Ready::SETTLED;
        self.playing = None;
        self.loading = false;
        app
    }

    /// Artist photos for the first `with` of `artists`; the rest have none,
    /// as if no catalogue knew them, and fall back to their monogram.
    fn photos(&mut self, artists: &[Artist], with: usize) {
        for (index, artist) in artists.iter().enumerate() {
            let key = artist_image_key(artist);
            if index < with {
                let _ = self.app.tx.send(cover_msg(key, &photo_png(index as u32 + 3)));
            } else {
                self.app.pending_covers.insert(key.clone());
                self.app.failed_covers.insert(key);
            }
        }
    }

    /// Covers that should stay "still loading": no request is ever spawned for them.
    fn pending(&mut self, ids: &[&str]) {
        for id in ids {
            self.app.pending_covers.insert((*id).to_owned());
        }
    }

    /// Warm up, let hover animations settle, then rasterize the last frame.
    fn shot(&mut self, name: &str, pointer: Option<egui::Pos2>) {
        let status = self.app.status.clone();
        for _ in 0..15 {
            let _ = self.frame(pointer, None);
            // The fixture must be self-contained: nothing may reach the network layer.
            assert_eq!(self.app.status, status, "{name}: a message arrived while drawing");
            assert_eq!(self.app.loading, 0, "{name}: a request was spawned");
        }
        let primitives = self.frame(pointer, None);
        self.paint(&primitives, name);
    }
}

fn ids(items: &[String]) -> Vec<&str> {
    items.iter().map(String::as_str).collect()
}

fn album_ids(albums: &[Album]) -> Vec<String> {
    albums.iter().map(|album| album.cover_art.clone()).collect()
}

fn playlist_ids(playlists: &[Playlist]) -> Vec<String> {
    playlists.iter().map(|playlist| playlist.cover_art.clone()).collect()
}

#[test]
fn preview_login_and_albums() {
    let mut shot = Shot::new(FULL);
    shot.scene(FULL).logged_in = false;
    shot.shot("01-login", None);

    let app = shot.scene(FULL);
    app.logged_in = false;
    app.show_gateway = true;
    app.settings.headers = vec![
        Header { name: "X-Api-Key".into(), value: "secret-key".into() },
        Header { name: "CF-Access-Client-Id".into(), value: "client.access".into() },
    ];
    shot.shot("01b-login-headers", None);
    shot.app.settings.headers.clear();

    let app = shot.scene(MIN);
    app.logged_in = false;
    app.login_error =
        Some("ping: Wrong username or password. Bitte Server, Benutzer und Passwort prüfen.".to_owned());
    shot.shot("02-login-error-min", None);

    // The server offers account login: its button leads, the password waits folded.
    shot.account_login(FULL);
    shot.shot("01c-login-account", None);
    let (_keep, waiting) = channel();
    shot.account_login(FULL).signing_in = Some(waiting);
    shot.shot("01d-login-account-waiting", None);
    let app = shot.account_login(FULL);
    app.show_password_form = true;
    app.login_error = Some(crate::i18n::t(Key::SessionExpired).to_owned());
    shot.shot("01e-login-account-expired-password", None);

    shot.scene(FULL).ready.albums = false;
    shot.shot("03-albums-loading", None);
    shot.scene(FULL);
    shot.shot("04-albums-empty", None);

    let all = library();
    let (cached, loading) = all.split_at(7);
    shot.scene(FULL);
    shot.covers(&ids(&album_ids(cached)));
    shot.pending(&ids(&album_ids(loading)));
    shot.app.albums = all.clone();
    // A mini history in the sidebar: what was played from lately.
    let place = |kind: &str, id: &str, name: &str, cover: &str| api::Recent {
        kind: kind.into(),
        id: id.into(),
        name: name.into(),
        cover: cover.into(),
    };
    let tocotronic = &artists()[0];
    shot.app.recent = vec![
        place("album", "al-1", "K.O.O.K", "cover-al-1"),
        place("artist", &tocotronic.id, &tocotronic.name, &artist_image_key(tocotronic)),
        place("favorites", "favorites", "Lieblingssongs", ""),
        place("album", "al-3", "III", "cover-al-3"),
        place("playlist", "p-9", "Küche & Sonntag", "cover-al-2"),
        place("album", "al-6", "Wall of Eyes", "cover-al-6"),
    ];
    shot.photos(&artists()[..1], 1);
    shot.shot("05-albums", None);
    shot.shot("06-albums-hover", Some(egui::pos2(300.0, 200.0)));
    shot.shot("06b-albums-hover-play", Some(egui::pos2(384.0, 264.0)));

    shot.scene(MIN);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.albums = all.clone();
    shot.shot("07-albums-min", None);
}

#[test]
fn preview_browse() {
    let mut shot = Shot::new(FULL);
    shot.scene(FULL).artists = artists();
    shot.photos(&artists(), 9);
    shot.app.view = View::Artists;
    shot.shot("08-artists", Some(egui::pos2(300.0, 200.0)));

    shot.scene(FULL);
    let playlists = playlists();
    shot.covers(&ids(&playlist_ids(&playlists[..3])));
    shot.pending(&ids(&playlist_ids(&playlists[3..])));
    shot.app.playlists = playlists;
    shot.app.view = View::Playlists;
    shot.shot("09-playlists", None);

    // Others' public playlists: a section per owner; the sidebar lists only mine.
    shot.scene(FULL);
    let shared = shared_playlists();
    shot.covers(&ids(&playlist_ids(&shared)));
    shot.app.playlists = shared;
    shot.app.view = View::Playlists;
    shot.as_julia();
    shot.shot("09b-playlists-others", None);

    shot.scene(FULL);
    shot.app.artists = artists();
    shot.app.view = View::ArtistAlbums { id: "a-1".into(), name: "Tocotronic".into() };
    let albums = library()[..4].to_vec();
    shot.covers(&ids(&album_ids(&albums)));
    shot.app.artist_albums = albums;
    shot.app.back = vec![View::Artists];
    shot.photos(&artists()[..1], 1);
    shot.app.artist_top = tracks().into_iter().take(5).collect();
    shot.app.hearts = ["s-2".to_string()].into();
    shot.app.now_playing = Some(tracks()[1].clone());
    shot.app.queue = tracks();
    shot.playing = Some(true);
    shot.shot("10-artist-albums", None);

    shot.app.artist_top_ready = false;
    shot.shot("10b-artist-top-loading", None);
    shot.app.artist_top_ready = true;

    shot.scene(MIN);
    shot.app.view = View::ArtistAlbums { id: "a-13".into(), name: "Édith Piaf".into() };
    shot.app.ready.artist_albums = false;
    shot.photos(&[Artist { id: "a-13".into(), name: "Édith Piaf".into(), album_count: 0 }], 0);
    shot.shot("11-artist-loading-min", None);
}

#[test]
fn preview_tracks() {
    let mut shot = Shot::new(FULL);
    shot.scene(FULL);
    shot.covers(&ids(&album_ids(&library())));
    shot.app.albums = library();
    shot.app.view = View::Album { id: "al-1".into() };
    shot.app.back = vec![View::Albums];
    shot.app.album = Some(library()[0].clone());
    shot.app.songs = tracks();
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.app.hearts = ["s-2", "s-3", "s-6"].map(String::from).into();
    shot.app.shuffle = true;
    shot.playing = Some(true);
    shot.shot("12-album-view", Some(egui::pos2(500.0, 430.0)));

    shot.scene(FULL);
    shot.covers(&ids(&album_ids(&library())));
    shot.app.view = View::Favorites;
    shot.app.back = vec![View::Albums];
    let favorites: Vec<Song> = tracks().into_iter().step_by(2).collect();
    shot.app.hearts = favorites.iter().map(|song| song.id.clone()).collect();
    shot.app.songs = favorites;
    shot.shot("12b-favorites", None);

    shot.scene(FULL);
    shot.covers(&ids(&album_ids(&library())));
    shot.app.view = View::Queue;
    shot.app.back = vec![View::Albums];
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.app.hearts = ["s-6".to_string()].into();
    shot.playing = Some(true);
    shot.shot("12c-queue", None);

    shot.scene(FULL);
    shot.covers(&ids(&album_ids(&library())));
    shot.app.view = View::Album { id: "al-1".into() };
    shot.app.album = Some(library()[0].clone());
    shot.app.songs = tracks();
    shot.app.now_playing = Some(tracks()[0].clone());
    shot.app.queue = tracks();
    shot.app.speakers_open = true;
    shot.app.speakers = Some(Ok(vec![
        speakers::Speaker { id: "echo-1".into(), name: "Echo Küche".into(), kind: "alexa".into() },
        speakers::Speaker { id: "echo-2".into(), name: "Echo Wohnzimmer".into(), kind: "alexa".into() },
        speakers::Speaker { id: "sonos-1".into(), name: "Sonos Bad".into(), kind: "sonos".into() },
    ]));
    shot.app.casting = Some(speakers::Speaker { id: "echo-1".into(), name: "Echo Küche".into(), kind: "alexa".into() });
    shot.playing = Some(false);
    shot.shot("12d-speakers", None);
    shot.app.speakers_open = false;
    shot.app.notice = Some("Spielt gleich auf Echo Küche".into());
    shot.app.notice_at = Some(shot.time - 0.5);
    shot.shot("12f-toast", None);
    shot.app.notice = None;
    shot.app.notice_at = None;

    shot.scene(FULL);
    shot.covers(&ids(&album_ids(&library())));
    shot.app.albums = library();
    shot.app.settings_open = true;
    shot.app.settings.downloads = true;
    shot.shot("12e-settings", None);
    shot.app.settings.downloads = false;

    shot.scene(FULL);
    shot.pending(&["cover-p-1"]);
    shot.app.view = View::Playlist { id: "p-1".into(), name: "Fahrrad".into() };
    shot.app.ready.songs = false;
    shot.shot("13-playlist-loading", None);

    shot.scene(FULL);
    let playlists = playlists();
    shot.covers(&ids(&playlist_ids(&playlists)));
    shot.app.playlists = playlists;
    shot.app.view = View::Playlist { id: "p-2".into(), name: "Küche & Sonntag".into() };
    shot.app.songs = tracks();
    shot.shot("14-playlist-view", None);

    shot.scene(MIN);
    shot.covers(&ids(&album_ids(&library())));
    shot.app.albums = library();
    shot.app.view = View::Album { id: "al-9".into() };
    shot.app.album = Some(library()[8].clone());
    shot.app.songs = tracks();
    shot.shot("15-album-view-min", Some(egui::pos2(400.0, 390.0)));
}

#[test]
fn preview_search_and_status() {
    let mut shot = Shot::new(FULL);
    shot.scene(FULL);
    shot.app.view = View::Search;
    shot.app.ready.search = false;
    shot.app.search = "toc".into();
    shot.shot("16-search-loading", None);

    shot.scene(FULL);
    shot.app.view = View::Search;
    shot.app.search = "zzz".into();
    shot.shot("17-search-empty", None);

    shot.scene(FULL);
    shot.covers(&ids(&album_ids(&library())));
    shot.app.search = "die".into();
    shot.photos(&artists()[..2], 1);
    shot.app.view = View::Search;
    shot.app.search_hit = SearchHit {
        artists: artists()[..2].to_vec(),
        albums: library()[..4].to_vec(),
        songs: tracks(),
    };
    shot.app.now_playing = Some(tracks()[1].clone());
    shot.app.queue = tracks();
    shot.playing = Some(true);
    shot.shot("18-search-results", Some(egui::pos2(600.0, 560.0)));

    // The catalogue below the library: what can be fetched, and wishes on their way.
    shot.scene(FULL);
    shot.covers(&ids(&album_ids(&library())));
    shot.app.search = "milky chance".into();
    shot.app.settings.downloads = true;
    shot.app.view = View::Search;
    shot.app.searched = "milky chance".into();
    let stolen = Song { title: "Stolen Dance".into(), artist: "Milky Chance".into(), album: "Sadnecessary".into(), ..tracks()[0].clone() };
    shot.app.search_hit = SearchHit { artists: vec![], albums: vec![], songs: vec![stolen] };
    let track = |title: &str, album: &str, seconds: u64| api::CatalogueTrack {
        id: 0,
        album_id: 0,
        artist: "Milky Chance".into(),
        title: title.into(),
        album: album.into(),
        cover: format!("https://covers.example/{album}"),
        duration: seconds,
    };
    shot.app.catalogue = Some(api::CatalogueHit {
        artists: vec![api::CatalogueArtist { id: 1, name: "Milky Chance".into(), picture: "https://pictures.example/mc".into(), fans: 812_000 }],
        tracks: vec![
            track("Stolen Dance", "Sadnecessary", 313),
            track("Flashed Junk Mind", "Sadnecessary", 236),
            track("Cocoon", "Blossom", 211),
            track("Colorado", "Mind The Moon", 186),
            track("Synchronize", "Trip Tape II", 201),
        ],
    });
    for (index, url) in ["https://pictures.example/mc", "https://covers.example/Sadnecessary", "https://covers.example/Blossom", "https://covers.example/Mind The Moon", "https://covers.example/Trip Tape II"].iter().enumerate() {
        let _ = shot.app.tx.send(cover_msg(format!("url:{url}"), &if index == 0 { photo_png(5) } else { cover_png(index as u32 + 2) }));
    }
    let wish = |state: &str, kind: &str| api::Request { state: state.into(), kind: kind.into(), ..Default::default() };
    shot.app.wishes.insert(api::wish_key("Milky Chance", "Cocoon"), wish("loading", "track"));
    shot.app.wishes.insert(api::wish_key("Milky Chance", "Colorado"), wish("done", "track"));
    shot.app.wishes.insert(api::wish_key("Milky Chance", "Synchronize"), wish("failed", "track"));
    shot.shot("18b-search-catalogue", None);
    // A plain Navidrome without the extensions: the catalogue still browses,
    // but nothing offers to fetch, and there is no speaker button.
    shot.app.extensions = Extensions::default();
    shot.shot("18c-search-catalogue-plain", None);
    shot.app.extensions = Extensions { requests: true, echo: true };

    shot.scene(FULL);
    shot.covers(&ids(&album_ids(&library())));
    shot.app.albums = library();
    shot.app.status = Some("getAlbumList2: HTTP 502 Bad Gateway".into());
    shot.app.loading = 3;
    shot.shot("19-status-error", None);

    shot.scene(MIN);
    shot.covers(&ids(&album_ids(&library())));
    shot.app.albums = library();
    shot.app.now_playing = Some(tracks()[6].clone());
    shot.app.queue = tracks();
    shot.app.stream_pending = true;
    shot.loading = true;
    shot.shot("20-min-loading-song", None);
}

const PHONE: egui::Vec2 = egui::vec2(393.0, 852.0);

#[test]
fn preview_phone() {
    let mut shot = Shot::new(PHONE);
    let all = library();
    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.albums = all.clone();
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.app.hearts = ["s-3".to_string()].into();
    shot.playing = Some(true);
    shot.shot("30-phone-albums", None);

    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::Album { id: "al-1".into() };
    shot.app.back = vec![View::Albums];
    shot.app.album = Some(all[0].clone());
    shot.app.songs = tracks();
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.playing = Some(true);
    shot.shot("31-phone-album", None);

    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::NowPlaying;
    shot.app.back = vec![View::Albums];
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.app.hearts = ["s-3".to_string()].into();
    shot.app.shuffle = true;
    shot.playing = Some(true);
    shot.shot("32-phone-now-playing", None);

    shot.scene(PHONE);
    shot.app.artists = artists();
    shot.app.view = View::ArtistAlbums { id: "a-1".into(), name: "Tocotronic".into() };
    let albums = all[..4].to_vec();
    shot.covers(&ids(&album_ids(&albums)));
    shot.app.artist_albums = albums;
    shot.app.back = vec![View::Artists];
    shot.photos(&artists()[..1], 1);
    shot.app.artist_top = tracks().into_iter().take(5).collect();
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.playing = Some(true);
    shot.shot("32c-phone-artist", None);

    shot.scene(PHONE);
    shot.app.extensions = Extensions { requests: true, echo: true };
    let feed = "https://example.org/feed.xml".to_string();
    shot.app.view = View::Podcast { feed: feed.clone(), title: "Lage der Nation".into() };
    shot.app.back = vec![View::Search];
    shot.pending(&["url:https://example.org/show.jpg"]);
    let episode = |n: i64, title: &str, state: &str| api::Episode {
        guid: format!("g{n}"),
        title: title.into(),
        date: 1_795_900_000 - n * 7 * 86_400,
        duration: 5_400 + n as u64 * 300,
        state: state.into(),
    };
    shot.app.podcast_page = Some(api::PodcastPage {
        podcast: api::Podcast {
            feed: feed.clone(),
            title: "Lage der Nation".into(),
            author: "Philip Banse & Ulf Buermeyer".into(),
            picture: "https://example.org/show.jpg".into(),
        },
        description: "Der Politik-Podcast aus Berlin, jede Woche neu.".into(),
        subscribed: true,
        auto: true,
        episodes: vec![
            episode(0, "LdN504 Femizide, Rente, Bahn", "loading"),
            episode(1, "LdN503 Haushalt und Schuldenbremse", "done"),
            episode(2, "LdN502 Wehrpflicht", ""),
            episode(3, "LdN501 Klimageld", ""),
        ],
    });
    let mut done = tracks()[0].clone();
    done.title = "LdN503 Haushalt und Schuldenbremse".into();
    shot.app.podcast_songs = vec![done];
    shot.app.podcast_checked = 1e9;
    shot.shot("32d-phone-podcast", None);
    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::NowPlaying;
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.playing = Some(true);
    shot.app.extensions = Extensions::default();
    shot.shot("32b-phone-now-playing-plain", None);
    shot.app.extensions = Extensions { requests: true, echo: true };

    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::Queue;
    shot.app.back = vec![View::NowPlaying];
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.playing = Some(true);
    shot.shot("33-phone-queue", None);

    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.search = "die".into();
    shot.app.view = View::Search;
    shot.photos(&artists()[..2], 2);
    shot.app.search_hit = SearchHit { artists: artists()[..2].to_vec(), albums: all[..4].to_vec(), songs: tracks() };
    shot.shot("34-phone-search", None);

    let app = shot.scene(PHONE);
    app.logged_in = false;
    shot.shot("35-phone-login", None);

    shot.account_login(PHONE);
    shot.shot("35b-phone-login-account", None);

    shot.scene(PHONE);
    let shared = shared_playlists();
    shot.covers(&ids(&playlist_ids(&shared)));
    shot.app.playlists = shared;
    shot.app.view = View::Playlists;
    shot.as_julia();
    shot.shot("36b-phone-playlists-others", None);

    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.albums = all.clone();
    shot.app.recent = vec![
        api::Recent { kind: "album".into(), id: "al-1".into(), name: "K.O.O.K".into(), cover: "cover-al-1".into() },
        api::Recent { kind: "favorites".into(), id: "favorites".into(), name: "Lieblingssongs".into(), cover: String::new() },
        api::Recent { kind: "album".into(), id: "al-3".into(), name: "III".into(), cover: "cover-al-3".into() },
        api::Recent { kind: "album".into(), id: "al-6".into(), name: "Wall of Eyes".into(), cover: "cover-al-6".into() },
    ];
    shot.shot("36-phone-home", None);

    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::Album { id: "al-1".into() };
    shot.app.album = Some(all[0].clone());
    shot.app.songs = tracks();
    shot.app.sheet = Some((tracks()[3].clone(), false));
    shot.shot("37-phone-sheet", None);
}

/// The phone in English, where the longer words have the least room.
#[test]
fn preview_english() {
    let mut shot = Shot::new(PHONE);
    crate::i18n::TEST_LANG.with(|lang| lang.set(Some(crate::i18n::Lang::En)));
    let all = library();

    let app = shot.scene(PHONE);
    app.logged_in = false;
    app.show_gateway = true;
    app.login_error = Some(format!("{}: Server", crate::i18n::t(Key::PleaseFill)));
    shot.shot("40-en-phone-login", None);

    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.albums = all.clone();
    shot.app.recent = vec![
        api::Recent { kind: "favorites".into(), id: "favorites".into(), name: "Lieblingssongs".into(), cover: String::new() },
        api::Recent { kind: "album".into(), id: "al-1".into(), name: "K.O.O.K".into(), cover: "cover-al-1".into() },
    ];
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.playing = Some(true);
    shot.shot("41-en-phone-albums", None);

    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::Album { id: "al-1".into() };
    shot.app.album = Some(all[0].clone());
    shot.app.songs = tracks();
    shot.app.sheet = Some((tracks()[3].clone(), true));
    shot.shot("42-en-phone-sheet", None);

    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::NowPlaying;
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.playing = Some(true);
    shot.shot("43-en-phone-now-playing", None);

    shot.scene(PHONE);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::Queue;
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks()[..3].to_vec();
    shot.shot("44-en-phone-queue", None);

    shot.scene(PHONE);
    shot.app.view = View::Downloads;
    shot.shot("45-en-phone-offline-empty", None);

    shot.scene(PHONE);
    shot.app.settings_open = true;
    shot.shot("46-en-phone-settings", None);

    shot.scene(PHONE);
    shot.app.settings_open = true;
    shot.as_julia();
    shot.app.settings.user = "jules".into();
    shot.shot("46b-en-phone-settings-account", None);

    let app = shot.account_login(PHONE);
    app.show_password_form = true;
    shot.shot("40b-en-phone-login-account", None);

    shot.scene(PHONE);
    shot.app.search = "milky chance".into();
    shot.app.settings.downloads = true;
    shot.app.view = View::Search;
    shot.app.searched = "milky chance".into();
    let track = |title: &str, album: &str| api::CatalogueTrack {
        artist: "Milky Chance".into(),
        title: title.into(),
        album: album.into(),
        duration: 200,
        cover: "https://covers.example/x".into(),
        ..Default::default()
    };
    let _ = shot.app.tx.send(cover_msg("url:https://covers.example/x".into(), &cover_png(4)));
    let _ = shot.app.tx.send(cover_msg("url:https://pictures.example/mc".into(), &photo_png(5)));
    shot.app.catalogue = Some(api::CatalogueHit {
        artists: vec![api::CatalogueArtist { id: 1, name: "Milky Chance".into(), picture: "https://pictures.example/mc".into(), fans: 812_000 }],
        tracks: vec![track("Stolen Dance", "Sadnecessary"), track("Cocoon", "Blossom")],
    });
    let wish = |state: &str| api::Request { state: state.into(), kind: "track".into(), ..Default::default() };
    shot.app.wishes.insert(api::wish_key("Milky Chance", "Cocoon"), wish("loading"));
    shot.shot("47-en-phone-catalogue", None);
    shot.app.settings.downloads = false;

    shot.scene(FULL);
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::Album { id: "al-1".into() };
    shot.app.album = Some(all[0].clone());
    shot.app.songs = tracks();
    shot.app.now_playing = Some(tracks()[0].clone());
    shot.app.queue = tracks();
    shot.shot("48-en-album", None);
}

/// A 1080p TV: `tv::HEIGHT` points tall, 1920x1080 pixels in the PNG.
const TV_PIXELS: egui::Vec2 = egui::vec2(1920.0, 1080.0);

impl Shot {
    /// `scene` in TV mode, at the zoom `tv::fit_zoom` picks on a 1080p TV.
    fn tv_scene(&mut self) -> &mut App {
        let ppp = TV_PIXELS.y / tv::HEIGHT;
        self.scene(TV_PIXELS / ppp);
        self.ctx.set_pixels_per_point(ppp);
        self.app.tv = Some(tv::Tv::default());
        &mut self.app
    }

    /// Press `key` on the remote (one frame), after a frame to settle the focus.
    fn press(&mut self, keys: &[egui::Key]) {
        let _ = self.frame(None, None);
        for key in keys {
            for pressed in [true, false] {
                self.events.push(egui::Event::Key { key: *key, physical_key: None, pressed, repeat: false, modifiers: Default::default() });
            }
            let _ = self.frame(None, None);
        }
    }
}

#[test]
fn preview_tv() {
    use egui::Key::{ArrowDown, ArrowLeft, ArrowRight};
    let mut shot = Shot::new(TV_PIXELS);
    let all = library();

    // The album grid; the remote went right and down from the first cover.
    shot.tv_scene();
    shot.covers(&ids(&album_ids(&all)));
    shot.app.albums = all.clone();
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.playing = Some(true);
    shot.press(&[ArrowRight, ArrowDown]);
    shot.shot("40-tv-albums", None);
    // Left from the first column reaches the rail.
    shot.press(&[ArrowLeft, ArrowLeft]);
    shot.shot("40b-tv-albums-rail", None);

    shot.tv_scene();
    shot.app.artists = artists();
    shot.app.view = View::ArtistAlbums { id: "a-1".into(), name: "Tocotronic".into() };
    let albums = library()[..4].to_vec();
    shot.covers(&ids(&album_ids(&albums)));
    shot.app.artist_albums = albums;
    shot.app.back = vec![View::Artists];
    shot.photos(&artists()[..1], 1);
    shot.app.artist_top = tracks().into_iter().take(5).collect();
    shot.app.hearts = ["s-2".to_string()].into();
    shot.press(&[ArrowDown, ArrowDown]);
    shot.shot("41-tv-artist", None);

    shot.tv_scene();
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::Album { id: "al-1".into() };
    shot.app.back = vec![View::Albums];
    shot.app.album = Some(all[0].clone());
    shot.app.songs = tracks();
    shot.app.now_playing = Some(tracks()[2].clone());
    shot.app.queue = tracks();
    shot.playing = Some(true);
    shot.press(&[ArrowDown, ArrowDown, ArrowDown]);
    shot.shot("42-tv-album", None);

    shot.tv_scene();
    shot.covers(&ids(&album_ids(&all)));
    shot.app.view = View::NowPlaying;
    shot.app.back = vec![View::Albums];
    let song = tracks()[2].clone();
    let lines = ["Ich bin ein Lied", "das niemand singt", "", "Ich habe geträumt, ich war wach", "und die Stadt lag still", "im Schnee von gestern"];
    shot.app.lyrics = Some((
        song.id.clone(),
        Some(Lyrics {
            synced: lines.iter().enumerate().map(|(index, line)| (60_000 + index as u64 * 15_000, line.to_string())).collect(),
            plain: Vec::new(),
            source: "LRCLIB".into(),
        }),
    ));
    shot.app.now_playing = Some(song);
    shot.app.queue = tracks();
    shot.app.hearts = ["s-3".to_string()].into();
    shot.app.shuffle = true;
    shot.playing = Some(true);
    shot.shot("43-tv-now-playing", None);
    shot.press(&[ArrowRight, ArrowRight, ArrowRight]);
    shot.app.speakers_open = true;
    shot.app.speakers = Some(Ok(vec![Speaker { id: "e-1".into(), name: "Echo Küche".into(), kind: "alexa".into() }]));
    shot.shot("43b-tv-speakers", None);

    shot.tv_scene();
    shot.covers(&ids(&album_ids(&all)));
    shot.app.search = "die".into();
    shot.app.view = View::Search;
    shot.photos(&artists()[..2], 2);
    shot.app.search_hit = SearchHit { artists: artists()[..2].to_vec(), albums: all[..4].to_vec(), songs: tracks() };
    shot.shot("44-tv-search", None);

    shot.tv_scene().logged_in = false;
    shot.shot("45-tv-login", None);
    // Select on the field opens the keyboard; down, right, Select types a "w".
    shot.app.settings.base.clear();
    shot.press(&[egui::Key::Enter]);
    shot.press(&[ArrowDown, ArrowRight, egui::Key::Enter]);
    shot.shot("45b-tv-keyboard", None);
    assert_eq!(shot.app.settings.base, "w");
    // Back closes it, the focus is on the field again.
    shot.press(&[egui::Key::BrowserBack]);
    assert!(shot.app.tv.as_ref().is_some_and(|tv| tv.typing.is_none()));
    shot.app.settings.base = "https://music.example.org".into();

    shot.tv_scene();
    shot.covers(&ids(&album_ids(&all)));
    shot.app.albums = all.clone();
    shot.app.settings_open = true;
    shot.press(&[ArrowDown]);
    shot.shot("46-tv-settings", None);
}

impl Shot {
    /// Average milliseconds per frame: building the UI, and tessellating it.
    fn bench(&mut self, name: &str, frames: usize) {
        self.ctx.set_pixels_per_point(3.0);
        for _ in 0..20 {
            let _ = self.frame(None, None);
        }
        let (mut build, mut tess) = (0.0, 0.0);
        for index in 0..frames {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::default(), self.size)),
                time: Some(self.time),
                ..Default::default()
            };
            self.time += 0.04;
            let started = std::time::Instant::now();
            let output = self.ctx.run(input, |ctx| {
                self.app.pump(ctx);
                self.app.playback.playing = true;
                self.app.playback.active = true;
                self.app.draw(ctx);
            });
            let built = std::time::Instant::now();
            let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
            build += (built - started).as_secs_f64();
            tess += built.elapsed().as_secs_f64();
            if index == 0 {
                let triangles: usize = primitives.iter().map(|p| match &p.primitive { egui::epaint::Primitive::Mesh(m) => m.indices.len() / 3, _ => 0 }).sum();
                eprintln!("  {} primitives, {triangles} triangles", primitives.len());
            }
            std::hint::black_box(primitives);
        }
        let n = frames as f64;
        eprintln!("bench {name}: build {:.2} ms, tessellate {:.2} ms per frame", build / n * 1e3, tess / n * 1e3);
    }
}

/// `cargo test --release --lib bench_phone -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_phone() {
    let mut shot = Shot::new(PHONE);
    let all = library();
    for (name, view) in [("albums", View::Albums), ("album", View::Album { id: "al-1".into() }), ("now-playing", View::NowPlaying)] {
        shot.scene(PHONE);
        shot.covers(&ids(&album_ids(&all)));
        shot.app.albums = all.clone();
        shot.app.album = Some(all[0].clone());
        shot.app.songs = tracks();
        shot.app.view = view;
        shot.app.back = vec![View::Albums];
        shot.app.now_playing = Some(tracks()[2].clone());
        shot.app.queue = tracks();
        shot.playing = Some(true);
        shot.bench(name, 200);
    }
}

/// The App Store's 6.9" screenshots (1320x2868) in both languages, with
/// invented artists only, as klang looks on a plain Navidrome:
/// `cargo test --release store_screenshots -- --ignored` -> target/preview/store-*.png
#[test]
#[ignore]
fn store_screenshots() {
    const STORE: egui::Vec2 = egui::vec2(440.0, 956.0);
    let albums: Vec<Album> = [
        ("st-1", "Night Ferry", "Paper Harbour", 2024),
        ("st-2", "Glass Orchard", "Mira Solen", 2022),
        ("st-3", "Low Tide Radio", "The Quiet Lanes", 2019),
        ("st-4", "Copper Sky", "Juno Vale", 2023),
        ("st-5", "Northbound", "Paper Harbour", 2021),
        ("st-6", "Small Hours", "Otto Lind", 2020),
        ("st-7", "Field Notes", "Elm & Ember", 2018),
        ("st-8", "Parallel Rooms", "Mira Solen", 2025),
    ]
    .into_iter()
    .map(|(id, name, artist, year)| album(id, name, artist, year))
    .collect();
    let songs: Vec<Song> = [
        ("Harbour Lights", 224),
        ("Slow Departure", 251),
        ("Night Ferry", 287),
        ("Salt on the Window", 198),
        ("Second Deck", 232),
        ("Lanterns", 265),
        ("Radio Silence", 209),
        ("Morning Pier", 318),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (title, duration))| {
        let mut one = song(&format!("ss-{index}"), title, "Paper Harbour", "Night Ferry", index as u64 + 1, duration);
        one.cover_art = "cover-st-1".into();
        one.album_id = "st-1".into();
        one.artist_id = "sa-1".into();
        one
    })
    .collect();
    let band = Artist { id: "sa-1".into(), name: "Paper Harbour".into(), album_count: 2 };

    let mut shot = Shot::new(STORE);
    for (lang, tag) in [(crate::i18n::Lang::En, "en"), (crate::i18n::Lang::De, "de")] {
        crate::i18n::TEST_LANG.with(|cell| cell.set(Some(lang)));
        for name in ["1-albums", "2-player", "3-lyrics", "4-artist", "5-album"] {
            shot.scene(STORE);
            shot.ctx.set_pixels_per_point(3.0);
            shot.app.extensions = Extensions::default();
            shot.covers(&ids(&album_ids(&albums)));
            shot.app.now_playing = Some(songs[2].clone());
            shot.app.queue = songs.clone();
            shot.app.hearts = ["ss-2".to_string(), "ss-5".to_string()].into();
            shot.playing = Some(true);
            match name {
                "1-albums" => {
                    shot.app.albums = albums.clone();
                    shot.app.recent = [0usize, 3, 1, 5]
                        .map(|i| api::Recent {
                            kind: "album".into(),
                            id: albums[i].id.clone(),
                            name: albums[i].name.clone(),
                            cover: albums[i].cover_art.clone(),
                        })
                        .to_vec();
                }
                "2-player" => {
                    shot.app.view = View::NowPlaying;
                    shot.app.back = vec![View::Albums];
                }
                "3-lyrics" => {
                    shot.app.view = View::Lyrics;
                    shot.app.back = vec![View::NowPlaying];
                    let lines = [
                        "The last boat leaves at ten",
                        "with all its windows lit",
                        "we count the harbour lights",
                        "and lose a few of it",
                        "Oh, night ferry",
                        "carry us slow",
                        "there is no hurry",
                        "where we go",
                    ];
                    let synced = lines.iter().enumerate().map(|(i, line)| (i as u64 * 20_000, line.to_string())).collect();
                    shot.app.lyrics =
                        Some(("ss-2".into(), Some(Lyrics { synced, plain: Vec::new(), source: "Navidrome".into() })));
                }
                "4-artist" => {
                    shot.app.artists = vec![band.clone()];
                    shot.app.view = View::ArtistAlbums { id: band.id.clone(), name: band.name.clone() };
                    shot.app.back = vec![View::Artists];
                    shot.photos(&[band.clone()], 1);
                    shot.app.artist_albums = vec![albums[0].clone(), albums[4].clone()];
                    shot.app.artist_top = songs.iter().take(5).cloned().collect();
                }
                _ => {
                    shot.app.view = View::Album { id: "st-1".into() };
                    shot.app.back = vec![View::Albums];
                    shot.app.album = Some(albums[0].clone());
                    shot.app.songs = songs.clone();
                }
            }
            shot.shot(&format!("store-{tag}-{name}"), None);
        }
    }
}

/// Away from home, with music still on the Echo there: "this phone" takes it
/// back for good, and a speaker that stops answering or only "plays" in the
/// server's memory is let go by itself. No network: no client, no cast.
#[test]
fn speakers_let_go_of_the_phone() {
    let mut shot = Shot::new(PHONE);
    shot.scene(PHONE);
    let ctx = shot.ctx.clone();
    let app = &mut shot.app;
    app.client = None;
    let echo = Speaker { id: "echo-kitchen".into(), name: "Küche".into(), kind: "alexa".into() };
    let playing = song("s1", "Stolen Dance", "Milky Chance", "Sadnecessary", 1, 300);
    let session = |position: u64, on: bool| vec![(echo.clone(), playing.clone(), position, on)];
    let follow = |app: &mut App| {
        app.casting = Some(echo.clone());
        app.now_playing = Some(playing.clone());
        app.echo_paused = false;
        app.echo_now = Some(("s1".into(), 60_000, ctx.input(|i| i.time)));
        app.playback.position_ms = 60_000;
    };
    let pump = |app: &mut App, message: Msg| {
        app.tx.send(message).unwrap();
        app.pump(&ctx);
    };

    // A few unanswered questions are a hiccup; then the phone stops waiting,
    // and play here goes on from where the Echo was.
    follow(app);
    for _ in 1..GIVE_UP_AFTER {
        pump(app, Msg::EchoStatus(Err("timed out".into())));
    }
    assert!(app.casting.is_some());
    pump(app, Msg::EchoStatus(Err("timed out".into())));
    assert!(app.casting.is_none());
    assert_eq!(app.start_at, Some(("s1".into(), 60)));
    assert_eq!(app.notice.as_deref(), Some("Küche antwortet nicht mehr"));

    // Ten minutes into a five-minute song: the Echo went offline, it does not play.
    app.start_at = None;
    follow(app);
    pump(app, Msg::EchoStatus(Ok(Some((playing.clone(), 600_000, true)))));
    assert!(app.casting.is_none());
    pump(app, Msg::EchoSessions(session(600_000, true)));
    assert!(app.casting.is_none(), "a stale session is not followed");

    // Right after sending, the Echo is still starting: idle is no reason to leave.
    follow(app);
    app.echo_now = None;
    app.cast_at = ctx.input(|i| i.time);
    pump(app, Msg::EchoStatus(Ok(None)));
    assert!(app.casting.is_some());

    // "This phone": the song goes on here, at the Echo's position.
    follow(app);
    app.take_back(&ctx);
    assert!(app.casting.is_none());
    assert_eq!(app.start_at, Some(("s1".into(), 60)));
    assert!(app.stream_pending, "the song starts here");
    app.stream_pending = false;

    // The Echo did not hear the pause and plays on: not followed again...
    pump(app, Msg::EchoSessions(session(70_000, true)));
    assert!(app.casting.is_none());
    // ...until it was quiet once; after that it counts as any speaker.
    pump(app, Msg::EchoSessions(session(70_000, false)));
    assert_eq!(app.echo_released, None);
    pump(app, Msg::EchoSessions(session(80_000, true)));
    assert_eq!(app.casting.as_ref().map(|speaker| speaker.id.as_str()), Some("echo-kitchen"));
}

/// A song picked while an Echo plays shows at once (loading) and stays,
/// although the Echo reports the song before for the seconds Alexa takes to
/// start it; a pause from here is not undone by a report from before it.
#[test]
fn a_song_picked_for_the_speaker_shows_at_once() {
    let mut shot = Shot::new(PHONE);
    shot.scene(PHONE);
    let ctx = shot.ctx.clone();
    let app = &mut shot.app;
    app.client = None;
    let echo = Speaker { id: "alle_alexen".into(), name: "Alle Alexen".into(), kind: "alexa".into() };
    let before = song("s1", "Stolen Dance", "Milky Chance", "Sadnecessary", 1, 300);
    let picked = song("s2", "Flashed Junk Mind", "Milky Chance", "Sadnecessary", 2, 240);
    let next = song("s3", "Down by the River", "Milky Chance", "Sadnecessary", 3, 240);
    app.casting = Some(echo);
    app.now_playing = Some(before.clone());
    app.echo_now = Some(("s1".into(), 60_000, 0.0));
    let pump = |app: &mut App, message: Msg| {
        app.tx.send(message).unwrap();
        app.pump(&ctx);
    };
    let shown = |app: &App| app.now_playing.as_ref().map(|song| song.id.clone()).unwrap_or_default();

    app.play(&ctx, &picked);
    assert_eq!(shown(app), "s2");
    app.follow_speaker(&ctx);
    assert!(app.playback.loading && !app.playback.playing, "the pick shows as loading");

    // Alexa has not started it yet: the old song is reported, the pick stays.
    pump(app, Msg::EchoStatus(Ok(Some((before.clone(), 63_000, true)))));
    assert_eq!(shown(app), "s2");
    pump(app, Msg::EchoStatus(Ok(None)));
    assert!(app.casting.is_some(), "a gap between the songs does not end the cast");

    // Now it plays there: from here on the speaker's reports count again.
    pump(app, Msg::EchoStatus(Ok(Some((picked.clone(), 1_000, true)))));
    app.follow_speaker(&ctx);
    assert!(!app.playback.loading && app.playback.playing);
    pump(app, Msg::EchoStatus(Ok(Some((next.clone(), 0, true)))));
    assert_eq!(shown(app), "s3", "the Echo moved on by itself");

    // Pause here: a report from just before the pause does not undo it.
    app.toggle_play(&ctx);
    assert!(app.echo_paused);
    pump(app, Msg::EchoStatus(Ok(Some((next.clone(), 2_000, true)))));
    assert!(app.echo_paused, "the pause showed as playing again");

    // Past the wait the speaker counts again, whatever it says.
    app.echo_settle_until = 0.0;
    pump(app, Msg::EchoStatus(Ok(Some((next, 3_000, true)))));
    assert!(!app.echo_paused);
}

/// Next and previous on the speaker show the song they go to at once
/// (loading), not the old one for the seconds Alexa takes to skip.
#[test]
fn skipping_on_the_speaker_shows_the_song_at_once() {
    let mut shot = Shot::new(PHONE);
    shot.scene(PHONE);
    let ctx = shot.ctx.clone();
    let app = &mut shot.app;
    app.client = None;
    let songs: Vec<Song> = (1..=3).map(|n| song(&format!("s{n}"), &format!("Song {n}"), "Milky Chance", "Sadnecessary", n, 240)).collect();
    app.queue = songs.clone();
    app.casting = Some(Speaker { id: "alle_alexen".into(), name: "Alle Alexen".into(), kind: "alexa".into() });
    let pump = |app: &mut App, song: &Song, position: u64| {
        app.tx.send(Msg::EchoStatus(Ok(Some((song.clone(), position, true))))).unwrap();
        app.pump(&ctx);
    };
    let shown = |app: &App| app.now_playing.as_ref().map(|song| song.id.clone()).unwrap_or_default();

    app.play(&ctx, &songs[0]);
    pump(app, &songs[0], 1_000);

    // Next: song 2 at once, loading, although the Echo still reports song 1.
    app.step(&ctx, 1);
    assert_eq!(shown(app), "s2");
    app.follow_speaker(&ctx);
    assert!(app.playback.loading && app.playback.position_ms == 0);
    pump(app, &songs[0], 3_000);
    assert_eq!(shown(app), "s2");
    pump(app, &songs[1], 500);
    app.follow_speaker(&ctx);
    assert!(!app.playback.loading && app.playback.playing);

    // Previous: song 1 at once.
    app.step(&ctx, -1);
    assert_eq!(shown(app), "s1");
    pump(app, &songs[1], 4_000);
    assert_eq!(shown(app), "s1");
    pump(app, &songs[0], 200);
    app.follow_speaker(&ctx);
    assert!(!app.playback.loading);

    // Previous on the first song sent starts it over: same song, from 0.
    app.step(&ctx, -1);
    assert_eq!(shown(app), "s1");
    app.follow_speaker(&ctx);
    assert!(app.playback.position_ms < 1_000 && !app.playback.loading);

    // Past the end of the app's queue the Echo goes on with the artist:
    // loading until it says which song.
    app.echo_settle_until = 0.0;
    pump(app, &songs[2], 230_000);
    app.step(&ctx, 1);
    assert_eq!(shown(app), "s3");
    app.follow_speaker(&ctx);
    assert!(app.playback.loading);
    pump(app, &songs[2], 236_000);
    assert!(app.echo_wanted.is_some(), "still the old song");
    let artist = song("s9", "Stolen Dance", "Milky Chance", "Sadnecessary", 9, 300);
    pump(app, &artist, 1_000);
    assert_eq!(shown(app), "s9");
}

// Julia's first start (18 Dec 2026): covers, the search, the artist's shuffle.

fn test_client(base: String) -> Arc<Client> {
    Arc::new(Client::new(Settings { base, user: "julia".into(), password: "x".into(), ..Default::default() }).unwrap())
}

/// Pump the app until `done` holds (the server's answers come on threads).
fn pump_until(app: &mut App, ctx: &egui::Context, what: &str, done: impl Fn(&App) -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !done(app) {
        assert!(std::time::Instant::now() < until, "timed out waiting for {what}");
        app.pump(ctx);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// At Julia's first start klang asked for 321 covers within two seconds;
/// Navidrome answered most "429 Too Many Requests", and klang kept each of
/// those on disk as "this album has no cover", for a week. Now a few go at
/// a time, a busy server is asked again after a pause, and only a real
/// "there is none" is remembered.
#[test]
fn covers_come_a_few_at_a_time_and_a_busy_server_is_asked_again() {
    use crate::test_http::{serve, Request, Response};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let busy_answers = 8;
    let (inflight, peak, served, asked_known) =
        (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let png = cover_png(3);
    let base = {
        let (inflight, peak, served, asked_known) = (inflight.clone(), peak.clone(), served.clone(), asked_known.clone());
        serve(Arc::new(move |request: &Request| {
            let now = inflight.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(30));
            let id = request.query("id").unwrap_or_default();
            let response = if id == "known-none" {
                asked_known.fetch_add(1, Ordering::SeqCst);
                Response::new(404, "")
            } else if id == "missing" {
                Response::new(404, "Artwork not found")
            } else if served.fetch_add(1, Ordering::SeqCst) < busy_answers {
                Response::new(429, "Request throttle capacity exceeded")
            } else {
                Response::new(200, png.clone())
            };
            inflight.fetch_sub(1, Ordering::SeqCst);
            response
        }))
    };
    let client = test_client(base);
    let dir = std::env::temp_dir().join(format!("klang-cover-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // An empty file is what a 429 left behind before: asked again.
    std::fs::write(dir.join("old-empty"), b"").unwrap();
    // A real "none" from today: not asked again.
    std::fs::write(dir.join("known-none"), NO_COVER).unwrap();

    let mut ids: Vec<String> = (0..30).map(|i| format!("c-{i}")).collect();
    ids.extend(["missing", "old-empty", "known-none"].map(String::from));
    let queue = Arc::new(CoverQueue::default());
    let (tx, rx) = channel();
    for id in &ids {
        let (client, tx, id, path) = (client.clone(), tx.clone(), id.clone(), dir.join(id));
        queue.push(move |queue| {
            let message = fetch_cover(&client, queue, &id, &path);
            let _ = tx.send((id, message));
        });
    }
    let mut results = HashMap::new();
    for _ in &ids {
        let (id, message) = rx.recv_timeout(std::time::Duration::from_secs(30)).expect("every cover gets an answer");
        let kind = match message {
            Msg::CoverImage(..) => "image",
            Msg::CoverFailed(_) => "none",
            Msg::CoverLater(_) => "later",
            _ => "other",
        };
        results.insert(id, kind);
    }

    assert!(peak.load(Ordering::SeqCst) <= COVER_FETCHERS, "{} covers at once", peak.load(Ordering::SeqCst));
    assert!(queue.peak() <= COVER_FETCHERS);
    assert!(served.load(Ordering::SeqCst) > busy_answers, "the busy answers were asked again");
    for i in 0..30 {
        let id = format!("c-{i}");
        assert_eq!(results[&id], "image", "{id} after the server was busy");
        let kept = std::fs::read(dir.join(&id)).unwrap();
        assert!(decode_cover(&kept).is_some(), "{id}: the picture is kept, not \"none\"");
    }
    assert_eq!(results["old-empty"], "image", "an empty file from a 429 is asked again");
    assert_eq!(results["missing"], "none");
    assert_eq!(std::fs::read(dir.join("missing")).unwrap(), NO_COVER, "a real \"none\" is remembered");
    assert_eq!(results["known-none"], "none");
    assert_eq!(asked_known.load(Ordering::SeqCst), 0, "a fresh \"none\" is not asked again");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A cover the server stayed too busy for is not "none": the tile asks
/// again after a while, and not every frame before that.
#[test]
fn a_cover_the_server_was_too_busy_for_is_asked_again_later() {
    use crate::test_http::{serve, Request, Response};
    let mut shot = Shot::new(FULL);
    shot.scene(FULL);
    let ctx = shot.ctx.clone();
    let app = &mut shot.app;
    // Busy for good: the job that starts below backs off and gives up, writing nothing.
    app.client = Some(test_client(serve(Arc::new(|_: &Request| Response::new(503, "busy")))));
    app.pending_covers.insert("cover-x".into());
    app.loading = 1;
    let _ = app.tx.send(Msg::CoverLater("cover-x".into()));
    app.pump(&ctx);
    assert!(!app.pending_covers.contains("cover-x"));
    assert!(!app.failed_covers.contains("cover-x"), "busy is not \"none\"");
    assert!(app.cover_retry_at.contains_key("cover-x"));

    app.ensure_cover(&ctx, "cover-x");
    assert!(!app.pending_covers.contains("cover-x"), "asked again at once");
    assert_eq!(app.loading, 0);

    app.cover_retry_at.insert("cover-x".into(), -1.0);
    app.ensure_cover(&ctx, "cover-x");
    assert!(app.pending_covers.contains("cover-x"), "asked again once the pause is over");
    assert!(!app.cover_retry_at.contains_key("cover-x"));
}

/// "Manchmal schickt die Suche schon ab, obwohl ich das nicht wollte": on the
/// iPhone a pause of a third of a second in the search field opened the
/// results page from wherever she was, mid-word, and asked the catalogue
/// and the podcast directory. Typing now only looks in the library, and only
/// when the search page is open; Return searches everything.
#[test]
fn typing_searches_only_the_library_and_stays_on_the_page() {
    use crate::test_http::{serve, Request, Response};
    let mut shot = Shot::new(PHONE);
    shot.scene(PHONE);
    let ctx = shot.ctx.clone();
    let app = &mut shot.app;
    app.client = Some(test_client(serve(Arc::new(|_: &Request| Response::new(404, "")))));
    app.settings.downloads = true;
    app.extensions.requests = true;

    app.view = View::Albums;
    app.search = "toco".into();
    app.typed_at = Some(-1.0);
    app.after_typing(&ctx);
    assert!(matches!(app.view, View::Albums), "typing left the page");
    assert_eq!(app.loading, 0, "typing asked the server");
    assert!(app.searched.is_empty());

    app.view = View::Search;
    app.typed_at = Some(-1.0);
    app.after_typing(&ctx);
    assert_eq!(app.loading, 1, "on the search page typing looks in the library, nothing else");
    assert!(app.searched.is_empty());
    assert_eq!(app.search_sections(), vec![SearchSection::MoreOnReturn]);

    // Return: the results page with everything. (No catalogue or podcast
    // directory here: those are outside, on the internet.)
    app.settings.downloads = false;
    app.extensions.requests = false;
    app.view = View::Albums;
    app.loading = 0;
    app.run_search(&ctx);
    assert!(matches!(app.view, View::Search));
    assert_eq!(app.searched, "toco");
    assert_eq!(app.loading, 1);
}

/// "Es sollte immer erst Musik und dann Podcasts kommen, außer die existieren
/// schon": the library, then podcasts she has, then music to fetch, then new
/// podcasts. Typed further but not sent: only the library, and a hint.
#[test]
fn search_shows_music_before_new_podcasts() {
    // Tall, to see every section at once.
    let tall = egui::vec2(1180.0, 2300.0);
    let mut shot = Shot::new(tall);
    shot.scene(tall);
    shot.covers(&ids(&album_ids(&library())));
    shot.photos(&artists()[..1], 1);
    let podcast = |feed: &str, title: &str| api::Podcast { feed: feed.into(), title: title.into(), author: "Milky Chance".into(), picture: String::new() };
    let mine = podcast("https://feeds.example/mine", "Milky Chance Talks");
    let renamed = podcast("https://feeds.example/renamed-old", "Sadnecessary Radio");
    let new = podcast("https://feeds.example/new", "Milky Chance Daily");
    let app = &mut shot.app;
    app.view = View::Search;
    app.search = "milky chance".into();
    app.searched = "milky chance".into();
    app.settings.downloads = true;
    app.search_hit = SearchHit { artists: artists()[..1].to_vec(), albums: library()[..2].to_vec(), songs: tracks()[..2].to_vec() };
    app.podcasts = vec![mine.clone(), api::Podcast { feed: "https://feeds.example/renamed".into(), ..renamed.clone() }];
    app.podcast_hits = vec![new.clone(), mine.clone(), renamed.clone()];
    app.catalogue = Some(api::CatalogueHit {
        artists: vec![],
        tracks: vec![api::CatalogueTrack { artist: "Milky Chance".into(), title: "Cocoon".into(), album: "Blossom".into(), duration: 211, ..Default::default() }],
    });
    assert_eq!(
        app.search_sections(),
        vec![
            SearchSection::Artists,
            SearchSection::Albums,
            SearchSection::Songs,
            SearchSection::Podcasts(vec![mine.clone(), renamed.clone()]),
            SearchSection::Catalogue,
            SearchSection::NewPodcasts(vec![new.clone()]),
        ]
    );
    for podcast in [&mine, &renamed, &new] {
        let key = format!("{URL_PICTURE}{}", podcast.picture);
        app.pending_covers.insert(key.clone());
        app.failed_covers.insert(key);
    }
    shot.shot("18d-search-music-before-podcasts", None);
    let app = &mut shot.app;
    app.search = "milky chance d".into();
    assert_eq!(
        app.search_sections(),
        vec![SearchSection::Artists, SearchSection::Albums, SearchSection::Songs, SearchSection::MoreOnReturn]
    );
}

/// "Zufällig abspielen" on an artist's page: every song of every album and
/// single of theirs, shuffled, as one queue.
#[test]
fn artist_shuffle_plays_all_their_songs() {
    use crate::test_http::{serve, Request, Response};
    let base = serve(Arc::new(|request: &Request| {
        let id = request.query("id").unwrap_or_default();
        match request.path() {
            "/rest/getArtist.view" => {
                Response::json(r#"{"subsonic-response":{"status":"ok","artist":{"id":"a-1","album":[{"id":"al-1"},{"id":"al-2"},{"id":"al-3"}]}}}"#)
            }
            "/rest/getAlbum.view" => Response::json(&format!(
                r#"{{"subsonic-response":{{"status":"ok","album":{{"id":"{id}","song":[{{"id":"{id}-s1","title":"One","duration":200}},{{"id":"{id}-s2","title":"Two","duration":200}}]}}}}}}"#
            )),
            // Nothing is ever played here: the song stays "loading".
            _ => {
                std::thread::sleep(std::time::Duration::from_secs(2));
                Response::new(404, "")
            }
        }
    }));
    let mut shot = Shot::new(PHONE);
    shot.scene(PHONE);
    let ctx = shot.ctx.clone();
    let app = &mut shot.app;
    let artist = artists()[0].clone();

    // Without a connection it says so instead of waiting forever.
    app.client = None;
    app.shuffle_artist(&ctx, &artist);
    assert_eq!(app.artist_shuffle, None);
    assert_eq!(app.status.as_deref(), Some(t(Key::NotConnected)));

    app.status = None;
    app.client = Some(test_client(base));
    app.shuffle_artist(&ctx, &artist);
    assert_eq!(app.artist_shuffle.as_deref(), Some("a-1"));
    pump_until(app, &ctx, "the artist's songs", |app| app.artist_shuffle.is_none());
    assert_eq!(app.status, None);
    assert!(app.shuffle);
    let mut queued: Vec<&str> = app.queue.iter().map(|song| song.id.as_str()).collect();
    queued.sort();
    assert_eq!(queued, ["al-1-s1", "al-1-s2", "al-2-s1", "al-2-s2", "al-3-s1", "al-3-s2"]);
    let now = app.now_playing.clone().expect("one of them plays");
    assert_eq!(app.queue[0].id, now.id, "the queue starts with the song that plays");
    assert!(app.stream_pending);
    app.player.stop();
}

/// The artist page with its shuffle button, and while it gathers the songs.
#[test]
fn preview_artist_shuffle() {
    let mut shot = Shot::new(PHONE);
    shot.scene(PHONE);
    let band = artists()[0].clone();
    shot.covers(&ids(&album_ids(&library())));
    shot.photos(&[band.clone()], 1);
    shot.app.artists = artists();
    shot.app.view = View::ArtistAlbums { id: band.id.clone(), name: band.name.clone() };
    shot.app.back = vec![View::Artists];
    shot.app.artist_albums = library()[..4].to_vec();
    shot.app.artist_top = tracks().into_iter().take(5).collect();
    shot.shot("49-phone-artist-shuffle", None);
    shot.app.artist_shuffle = Some(band.id.clone());
    shot.shot("49b-phone-artist-shuffle-gathering", None);

    shot.scene(FULL);
    shot.covers(&ids(&album_ids(&library())));
    shot.photos(&[band.clone()], 1);
    shot.app.artists = artists();
    shot.app.view = View::ArtistAlbums { id: band.id.clone(), name: band.name.clone() };
    shot.app.artist_albums = library()[..4].to_vec();
    shot.app.artist_top = tracks().into_iter().take(5).collect();
    shot.shot("49c-artist-shuffle", None);
}

/// The log, for "it does not play" without a cable to the phone.
#[test]
fn preview_log() {
    let mut shot = Shot::new(PHONE);
    shot.scene(PHONE);
    diag::note("klang 0.3.0 starts");
    diag::note("play \"Sway\" (mf-1a2b3c)");
    diag::note("stream mf-1a2b3c: 24 pieces, 23 MB in 6.8 s");
    shot.app.view = View::Log;
    shot.app.back = vec![View::Albums];
    shot.shot("50-phone-log", None);
}

/// A song picked without a connection says so, once, and starts when the
/// connection is back; it used to wait in silence.
#[test]
fn a_song_picked_without_a_connection_says_so() {
    let mut shot = Shot::new(PHONE);
    shot.scene(PHONE);
    let ctx = shot.ctx.clone();
    let app = &mut shot.app;
    app.client = None;
    let picked = tracks()[0].clone();
    app.play(&ctx, &picked);
    assert_eq!(app.status.as_deref(), Some(t(Key::NotConnected)));
    assert!(app.stream_pending, "it still starts once the server is back");
    assert_eq!(app.now_playing.as_ref().map(|song| song.id.as_str()), Some(picked.id.as_str()));
    app.status = None;
    app.start_when_ready(&ctx);
    assert_eq!(app.status, None, "said once");
}

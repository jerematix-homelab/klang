//! klang - a fast native music client for Navidrome/Subsonic.
//!
//! The library holds the whole app; `main.rs` starts it on the desktop, the
//! Android and iOS shells start the same `App` in a phone layout.
//!
//! Everything is one window: library on the left, content in the middle,
//! player at the bottom. Network and audio work happen on threads so the UI
//! never blocks.

mod api;
mod diag;
mod auth;
mod i18n;
#[cfg(target_os = "ios")]
mod now_playing;
mod offline;
#[cfg(target_os = "ios")]
mod native_text;
mod player;
mod speakers;
mod tv;

#[cfg(test)]
mod preview_tests;
#[cfg(test)]
mod test_http;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use api::{
    format_duration, same_release, wish_key, Album, Artist, CatalogueAlbumPage, CatalogueArtist, CatalogueArtistPage, CatalogueHit,
    CatalogueTrack, Client, Extensions, Header, Lyrics,
    Playlist, Recent, Request, SearchHit, Settings, Song,
};
use i18n::{t, Key};
use player::{Download, Item, Player};
use speakers::{Control, Echos, Speaker};

// ---------------------------------------------------------------------------
// Design tokens: one palette, one type scale, one spacing scale.
// ---------------------------------------------------------------------------

/// The one accent: wordmark, play buttons, the playing track.
const ACCENT: egui::Color32 = egui::Color32::from_rgb(255, 140, 90);
/// Content area and the toolbar above it.
const BG: egui::Color32 = egui::Color32::from_rgb(24, 23, 28);
/// Sidebar and player bar.
const PANEL: egui::Color32 = egui::Color32::from_rgb(12, 11, 14);
/// Raised surfaces: tiles, selected navigation, text fields at rest.
const ELEVATED: egui::Color32 = egui::Color32::from_rgb(33, 31, 37);
/// One step up: hovered and focused controls.
const SURFACE: egui::Color32 = egui::Color32::from_rgb(46, 43, 50);
/// Primary text.
const TEXT: egui::Color32 = egui::Color32::from_rgb(245, 242, 240);
/// Secondary text: artists, durations, section labels.
const TEXT_WEAK: egui::Color32 = egui::Color32::from_rgb(168, 163, 170);
/// Text and icons drawn on the accent.
const ON_ACCENT: egui::Color32 = PANEL;
/// Failed requests.
const DANGER: egui::Color32 = egui::Color32::from_rgb(255, 108, 108);

/// Type scale in points.
const TEXT_CAPTION: f32 = 11.0;
const TEXT_SMALL: f32 = 12.5;
const TEXT_BODY: f32 = 14.0;
const TEXT_TITLE: f32 = 16.0;
const TEXT_HEADING: f32 = 26.0;
const TEXT_DISPLAY: f32 = 32.0;

/// Spacing scale in points.
const SPACE_XS: f32 = 4.0;
const SPACE_S: f32 = 8.0;
const SPACE_M: f32 = 12.0;
const SPACE_L: f32 = 16.0;
const SPACE_XL: f32 = 24.0;

const SIDEBAR_WIDTH: f32 = 232.0;
const TOP_BAR_HEIGHT: f32 = 56.0;
const PLAYER_BAR_HEIGHT: f32 = 84.0;
/// Height of buttons and text fields.
const CONTROL: f32 = 36.0;
/// Side of the icon inside a button or a navigation row.
const ICON: f32 = 18.0;
const NAV_ROW: f32 = 40.0;
const ROW_HEIGHT: f32 = 40.0;
const HEADER_ROW: f32 = 32.0;
const INDEX_WIDTH: f32 = 44.0;
const DURATION_WIDTH: f32 = 48.0;
const HEART_WIDTH: f32 = 28.0;
const MORE_WIDTH: f32 = 36.0;
/// Track rows on a phone: taller, for a thumb.
const ROW_HEIGHT_TOUCH: f32 = 52.0;
const SEARCH_WIDTH: f32 = 320.0;
const PLAY_BUTTON: f32 = 40.0;
const COVER_THUMB: f32 = 56.0;
const COVER_PLAY: f32 = 44.0;
const HEADER_COVER: f32 = 192.0;
const HEADER_AVATAR: f32 = 104.0;
/// The photo across the top of an artist page, and the name over it.
const ARTIST_HERO: f32 = 300.0;
const ARTIST_NAME: f32 = 56.0;
const LOGIN_WIDTH: f32 = 384.0;

const RADIUS_S: egui::CornerRadius = egui::CornerRadius::same(6);
const RADIUS_M: egui::CornerRadius = egui::CornerRadius::same(8);
const RADIUS_L: egui::CornerRadius = egui::CornerRadius::same(12);
const RADIUS_XL: egui::CornerRadius = egui::CornerRadius::same(16);
const PILL: egui::CornerRadius = egui::CornerRadius::same(20);
/// Buttons and the search field share the inputs' family of radii.
const BUTTON_RADIUS: egui::CornerRadius = egui::CornerRadius::same(10);

/// Hairlines between panels and under column headers.
fn border() -> egui::Color32 {
    TEXT.gamma_multiply(0.12)
}

/// Hovered rows and navigation entries.
fn hover_fill() -> egui::Color32 {
    TEXT.gamma_multiply(0.06)
}

/// Placeholder art and muted numbers, one step quieter than `TEXT_WEAK`.
fn text_faint() -> egui::Color32 {
    TEXT_WEAK.gamma_multiply(0.75)
}

/// The accent laid over a dark surface, e.g. behind the playing row.
fn accent_tint(strength: f32) -> egui::Color32 {
    ACCENT.gamma_multiply(strength)
}

fn accent_hover() -> egui::Color32 {
    ACCENT.lerp_to_gamma(TEXT, 0.2)
}

fn accent_pressed() -> egui::Color32 {
    ACCENT.lerp_to_gamma(PANEL, 0.2)
}

/// A stable colour for `seed`, so the same playlist or artist always wears the same one.
fn hue_of(seed: &str) -> egui::Color32 {
    let hash = seed
        .bytes()
        .fold(2166136261u32, |hash, byte| (hash ^ byte as u32).wrapping_mul(16777619));
    egui::ecolor::Hsva::new((hash % 360) as f32 / 360.0, 0.5, 0.85, 1.0).into()
}

fn font(size: f32) -> egui::FontId {
    egui::FontId::proportional(size)
}

/// The semibold cut, for titles and the wordmark.
fn strong(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(STRONG.into()))
}

const STRONG: &str = "strong";

/// Inter regular and semibold (OFL, assets/fonts), with egui's fonts behind
/// them for whatever Inter does not cover.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let faces: [(&str, &'static [u8]); 4] = [
        ("inter", include_bytes!("../assets/fonts/Inter-400.ttf")),
        ("inter-ext", include_bytes!("../assets/fonts/Inter-400-ext.ttf")),
        ("inter-strong", include_bytes!("../assets/fonts/Inter-600.ttf")),
        ("inter-strong-ext", include_bytes!("../assets/fonts/Inter-600-ext.ttf")),
    ];
    for (name, bytes) in faces {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(egui::FontData::from_static(bytes)));
    }
    let fallback = fonts.families[&egui::FontFamily::Proportional].clone();
    let family = |faces: [&str; 2]| {
        faces.iter().map(|face| face.to_string()).chain(fallback.iter().cloned()).collect::<Vec<_>>()
    };
    fonts
        .families
        .insert(egui::FontFamily::Proportional, family(["inter", "inter-ext"]));
    fonts.families.insert(
        egui::FontFamily::Name(STRONG.into()),
        family(["inter-strong", "inter-strong-ext"]),
    );
    ctx.set_fonts(fonts);
}

/// A line `width` points thick.
fn stroke(width: f32, color: egui::Color32) -> egui::Stroke {
    egui::Stroke::new(width, color)
}

/// The app theme: the palette above, the type scale, compact controls.
fn install_style(ctx: &egui::Context) {
    install_fonts(ctx);
    let mut style = egui::Style::default();
    let visuals = &mut style.visuals;
    visuals.override_text_color = Some(TEXT);
    visuals.weak_text_color = Some(TEXT_WEAK);
    visuals.panel_fill = BG;
    visuals.window_fill = ELEVATED;
    visuals.window_stroke = stroke(1.0, border());
    visuals.faint_bg_color = hover_fill();
    visuals.extreme_bg_color = SURFACE;
    visuals.hyperlink_color = ACCENT;
    visuals.error_fg_color = DANGER;
    visuals.text_cursor.stroke = stroke(2.0, ACCENT);
    visuals.selection.bg_fill = accent_tint(0.35);
    visuals.selection.stroke = stroke(1.0, ACCENT);
    visuals.image_loading_spinners = false;

    let widgets = &mut visuals.widgets;
    let resting = stroke(1.0, border());
    let hovered = stroke(1.0, TEXT.gamma_multiply(0.2));
    let focused = stroke(1.0, ACCENT);
    for (state, fill, outline) in [
        (&mut widgets.noninteractive, ELEVATED, resting),
        (&mut widgets.inactive, ELEVATED, resting),
        (&mut widgets.hovered, SURFACE, hovered),
        (&mut widgets.active, SURFACE, focused),
        (&mut widgets.open, SURFACE, resting),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = outline;
        state.fg_stroke = stroke(1.0, TEXT);
        state.corner_radius = RADIUS_M;
        state.expansion = 0.0;
    }

    style.spacing.item_spacing = egui::vec2(SPACE_S, SPACE_S);
    style.spacing.button_padding = egui::vec2(SPACE_M, SPACE_S);
    style.spacing.interact_size = egui::vec2(CONTROL, CONTROL);
    style.spacing.scroll.floating_width = 6.0;
    style.spacing.scroll.handle_min_length = 40.0;
    style.interaction.selectable_labels = false;
    style.text_styles = [
        (egui::TextStyle::Small, font(TEXT_SMALL)),
        (egui::TextStyle::Body, font(TEXT_BODY)),
        (egui::TextStyle::Button, font(TEXT_BODY)),
        (egui::TextStyle::Heading, font(TEXT_HEADING)),
        (egui::TextStyle::Monospace, egui::FontId::monospace(TEXT_SMALL)),
    ]
    .into();
    ctx.set_style(style);
}

// ---------------------------------------------------------------------------
// Icons and small building blocks shared by every screen.
// ---------------------------------------------------------------------------

/// Icons are drawn as shapes, so they stay sharp at any size.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Icon {
    /// The klang mark: three sound bars.
    Mark,
    Play,
    Pause,
    Previous,
    Next,
    Close,
    /// Filled heart; `HeartOutline` is the empty one.
    Heart,
    HeartOutline,
    Shuffle,
    /// A gear: settings.
    Settings,
    /// An arrow into a tray: fetch to the server.
    Download,
    /// Lines with a note: the queue.
    Queue,
    /// A speech bubble with lines: the song's words.
    Lyrics,
    /// A speaker with waves into a box: play on another device.
    Cast,
    Back,
    Forward,
    Volume,
    Reload,
    Search,
    Albums,
    Artists,
    Playlists,
    Note,
    Clock,
}

/// Paint `icon` centered in a square with side `size`.
fn paint_icon(p: &egui::Painter, icon: Icon, center: egui::Pos2, size: f32, color: egui::Color32) {
    let at = |dx: f32, dy: f32| center + egui::vec2(dx * size, dy * size);
    let bar = |center: egui::Pos2, width: f32, height: f32, radius: f32| {
        let rect = egui::Rect::from_center_size(center, egui::vec2(width * size, height * size));
        let radius = (radius * size).round().clamp(1.0, 100.0) as u8;
        p.rect_filled(rect, egui::CornerRadius::same(radius), color);
    };
    let line = |a: egui::Pos2, b: egui::Pos2, stroke: egui::Stroke| {
        p.add(egui::Shape::line(vec![a, b], stroke));
    };
    let cap = |at: egui::Pos2, radius: f32| p.circle_filled(at, radius, color);
    let solid = |points: Vec<egui::Pos2>| {
        p.add(egui::Shape::convex_polygon(points, color, egui::epaint::PathStroke::NONE));
    };
    let stroke = egui::Stroke::new(0.1 * size, color);
    let round = stroke.width / 2.0;
    match icon {
        Icon::Mark => {
            // A struck note: one sharp attack, then the ring decays.
            for (dx, height) in [(-0.4, 0.42), (-0.2, 1.0), (0.0, 0.74), (0.2, 0.5), (0.4, 0.3)] {
                bar(at(dx, 0.0), 0.12, height, 0.06);
            }
        }
        Icon::Play => solid(vec![at(-0.24, -0.36), at(-0.24, 0.36), at(0.4, 0.0)]),
        Icon::Pause => {
            for dx in [-0.17, 0.17] {
                bar(at(dx, 0.0), 0.24, 0.7, 0.07);
            }
        }
        Icon::Heart | Icon::HeartOutline => {
            // The classic parametric heart, centered and scaled into the square.
            let outline: Vec<egui::Pos2> = (0..48)
                .map(|step| {
                    let t = std::f32::consts::TAU * step as f32 / 48.0;
                    let x = 16.0 * t.sin().powi(3);
                    let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
                    at(x / 38.0, -y / 38.0 - 0.03)
                })
                .collect();
            if icon == Icon::Heart {
                // A fan from the middle: the heart is star-shaped around it.
                let mut mesh = egui::Mesh::default();
                mesh.colored_vertex(at(0.0, 0.0), color);
                for point in &outline {
                    mesh.colored_vertex(*point, color);
                }
                let count = outline.len() as u32;
                for index in 0..count {
                    mesh.add_triangle(0, 1 + index, 1 + (index + 1) % count);
                }
                p.add(egui::Shape::mesh(mesh));
            } else {
                // Two arcs and a point: the formula's curve has a cusp that
                // strokes badly, so the outline is drawn by hand.
                let arc = |cx: f32, from: f32, to: f32| -> Vec<egui::Pos2> {
                    (0..=14)
                        .map(|step| {
                            let angle = egui::lerp(from..=to, step as f32 / 14.0).to_radians();
                            at(cx + 0.2 * angle.cos(), -0.12 + 0.2 * angle.sin())
                        })
                        .collect()
                };
                let mut points = vec![at(0.0, 0.38)];
                points.extend(arc(-0.18, 140.0, 360.0 - 20.0 + 20.0));
                points.extend(arc(0.18, 180.0, 400.0));
                points.push(at(0.0, 0.38));
                p.add(egui::Shape::line(points, egui::Stroke::new(0.085 * size, color)));
            }
        }
        Icon::Settings => {
            // A gear like the system's: one outline with eight rounded-off
            // teeth around a round hole, at the same stroke as the other icons.
            let teeth = 8;
            let (outer, inner) = (0.43, 0.32);
            let mut points = Vec::new();
            let steps = teeth * 12;
            for step in 0..steps {
                let t = step as f32 / steps as f32;
                // Where in the tooth period we are: 0..1.
                let phase = (t * teeth as f32).fract();
                // Flat top for 36 %, ramps of 14 % on each side, the rest the root.
                let height = match phase {
                    x if x < 0.14 => x / 0.14,
                    x if x < 0.50 => 1.0,
                    x if x < 0.64 => 1.0 - (x - 0.50) / 0.14,
                    _ => 0.0,
                };
                let radius = inner + (outer - inner) * height;
                let angle = std::f32::consts::TAU * t;
                points.push(at(radius * angle.cos(), radius * angle.sin()));
            }
            p.add(egui::Shape::closed_line(points, egui::Stroke::new(0.08 * size, color)));
            p.circle_stroke(center, 0.13 * size, egui::Stroke::new(0.08 * size, color));
        }
        Icon::Download => {
            let s = egui::Stroke::new(0.11 * size, color);
            line(at(0.0, -0.42), at(0.0, 0.12), s);
            p.add(egui::Shape::line(vec![at(-0.24, -0.08), at(0.0, 0.16), at(0.24, -0.08)], s));
            p.add(egui::Shape::line(vec![at(-0.4, 0.18), at(-0.4, 0.4), at(0.4, 0.4), at(0.4, 0.18)], s));
        }
        Icon::Lyrics => {
            // A rounded bubble with a tail and three lines of text.
            let s = egui::Stroke::new(0.085 * size, color);
            let bubble = egui::Rect::from_min_max(at(-0.42, -0.36), at(0.42, 0.24));
            p.rect_stroke(bubble, egui::CornerRadius::same((0.14 * size) as u8), s, egui::StrokeKind::Middle);
            p.add(egui::Shape::line(vec![at(-0.2, 0.24), at(-0.3, 0.42), at(0.0, 0.24)], s));
            for (dy, half) in [(-0.17, 0.24), (-0.05, 0.24), (0.07, 0.14)] {
                line(at(-0.24, dy), at(-0.24 + 2.0 * half, dy), egui::Stroke::new(0.07 * size, color));
            }
        }
        Icon::Queue => {
            for dy in [-0.3, -0.08, 0.14] {
                let (a, b) = (at(-0.4, dy), at(0.2, dy));
                line(a, b, stroke);
                cap(a, round);
                cap(b, round);
            }
            let (a, b) = (at(-0.4, 0.36), at(-0.02, 0.36));
            line(a, b, stroke);
            cap(a, round);
            cap(b, round);
            p.circle_filled(at(0.26, 0.36), 0.1 * size, color);
            line(at(0.35, 0.36), at(0.35, -0.02), egui::Stroke::new(0.07 * size, color));
        }
        Icon::Cast => {
            // A screen outline with signal arcs from its lower left corner.
            let s = egui::Stroke::new(0.08 * size, color);
            p.add(egui::Shape::line(vec![at(-0.42, -0.1), at(-0.42, -0.34), at(0.42, -0.34), at(0.42, 0.34), at(0.06, 0.34)], s));
            for radius in [0.14, 0.28, 0.42] {
                let points = (0..=10)
                    .map(|step| {
                        let angle = egui::lerp(-std::f32::consts::FRAC_PI_2..=0.0, step as f32 / 10.0);
                        at(-0.42 + radius * angle.cos(), 0.36 + radius * angle.sin())
                    })
                    .collect();
                p.add(egui::Shape::line(points, s));
            }
        }
        Icon::Shuffle => {
            // Two crossing paths with arrowheads on the right.
            let s = egui::Stroke::new(0.085 * size, color);
            p.add(egui::Shape::line(vec![at(-0.4, -0.22), at(-0.15, -0.22), at(0.15, 0.22), at(0.36, 0.22)], s));
            p.add(egui::Shape::line(vec![at(-0.4, 0.22), at(-0.15, 0.22), at(0.15, -0.22), at(0.36, -0.22)], s));
            for dy in [-0.22, 0.22] {
                solid(vec![at(0.44, dy), at(0.3, dy - 0.12), at(0.3, dy + 0.12)]);
            }
        }
        Icon::Close => {
            line(at(-0.25, -0.25), at(0.25, 0.25), stroke);
            line(at(-0.25, 0.25), at(0.25, -0.25), stroke);
        }
        Icon::Back | Icon::Forward => {
            let dir = if icon == Icon::Back { 1.0 } else { -1.0 };
            p.add(egui::Shape::line(
                vec![at(0.12 * dir, -0.3), at(-0.18 * dir, 0.0), at(0.12 * dir, 0.3)],
                stroke,
            ));
        }
        Icon::Volume => {
            solid(vec![at(-0.42, -0.14), at(-0.24, -0.14), at(-0.02, -0.36), at(-0.02, 0.36), at(-0.24, 0.14), at(-0.42, 0.14)]);
            for radius in [0.2, 0.36] {
                let points = (0..=12)
                    .map(|step| {
                        let angle = egui::lerp(-0.8..=0.8, step as f32 / 12.0);
                        at(0.02 + radius * angle.cos(), radius * angle.sin())
                    })
                    .collect();
                p.add(egui::Shape::line(points, egui::Stroke::new(0.08 * size, color)));
            }
        }
        Icon::Previous => {
            solid(vec![at(0.32, -0.32), at(0.32, 0.32), at(-0.18, 0.0)]);
            bar(at(-0.27, 0.0), 0.12, 0.64, 0.05);
        }
        Icon::Next => {
            solid(vec![at(-0.32, -0.32), at(-0.32, 0.32), at(0.18, 0.0)]);
            bar(at(0.27, 0.0), 0.12, 0.64, 0.05);
        }
        Icon::Reload => {
            // Clockwise arrow with its gap at the top right.
            let (radius, from, to) = (0.31, -0.25, 5.0);
            let on_arc = |angle: f32| at(radius * angle.cos(), radius * angle.sin());
            let points = (0..=24)
                .map(|step| on_arc(egui::lerp(from..=to, step as f32 / 24.0)))
                .collect();
            p.add(egui::Shape::line(points, stroke));
            cap(on_arc(from), round);
            // Arrowhead at the other end, pointing along the arc.
            let end = on_arc(to);
            let ahead = egui::vec2(-to.sin(), to.cos());
            let outward = egui::vec2(to.cos(), to.sin());
            solid(vec![
                end + ahead * (0.24 * size),
                end + outward * (0.17 * size),
                end - outward * (0.17 * size),
            ]);
        }
        Icon::Search => {
            let lens = at(-0.05, -0.05);
            let rim = lens + egui::vec2(1.0, 1.0) * (0.26 * size * std::f32::consts::FRAC_1_SQRT_2);
            let grip = at(0.35, 0.35);
            p.circle_stroke(lens, 0.26 * size, stroke);
            line(rim, grip, stroke);
            cap(rim, round);
            cap(grip, round);
        }
        Icon::Albums => {
            for (dx, dy) in [(-0.21, -0.21), (0.21, -0.21), (-0.21, 0.21), (0.21, 0.21)] {
                bar(at(dx, dy), 0.34, 0.34, 0.07);
            }
        }
        Icon::Artists => {
            p.circle_filled(at(0.0, -0.2), 0.16 * size, color);
            // Shoulders: the upper half of a disc.
            let shoulders = at(0.0, 0.38);
            let points = (0..=16)
                .map(|step| {
                    let angle = std::f32::consts::PI + std::f32::consts::PI * step as f32 / 16.0;
                    shoulders + 0.3 * size * egui::vec2(angle.cos(), angle.sin())
                })
                .collect();
            solid(points);
        }
        Icon::Playlists => {
            for dy in [-0.27, 0.0, 0.27] {
                let (a, b) = (at(-0.34, dy), at(0.34, dy));
                line(a, b, stroke);
                cap(a, round);
                cap(b, round);
            }
        }
        Icon::Note => {
            // Two beamed eighth notes.
            for (dx, dy) in [(-0.13, 0.27), (0.27, 0.2)] {
                p.add(egui::Shape::ellipse_filled(
                    at(dx, dy),
                    egui::vec2(0.13, 0.1) * size,
                    color,
                ));
            }
            let stem = egui::Stroke::new(0.07 * size, color);
            let beam = egui::Stroke::new(0.11 * size, color);
            line(at(-0.06, 0.24), at(-0.06, -0.3), stem);
            line(at(0.34, 0.17), at(0.34, -0.37), stem);
            line(at(-0.06, -0.3), at(0.34, -0.37), beam);
        }
        Icon::Clock => {
            p.circle_stroke(center, 0.32 * size, egui::Stroke::new(0.09 * size, color));
            line(center, at(0.0, -0.17), stroke);
            line(center, at(0.13, 0.05), stroke);
        }
    }
}

fn logo_word(p: &egui::Painter, tile: f32) -> Arc<egui::Galley> {
    p.layout_no_wrap("klang".to_owned(), strong(tile * 0.78), TEXT)
}

/// How wide `paint_logo` draws with a `tile` points square.
fn logo_width(p: &egui::Painter, tile: f32) -> f32 {
    tile * 1.4 + logo_word(p, tile).size().x
}

/// Whether the window is in front and not minimized: only then do the bars
/// dance (a window behind others is not worth redrawing 20 times a second).
/// Phones and TVs that tell nothing count as in front.
fn window_active(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().focused != Some(false) && i.viewport().minimized != Some(true))
}

/// The time the dancing bars move with, or `None` for still bars: while
/// paused, and while the window is in the background.
fn dance_time(ctx: &egui::Context, playing: bool) -> Option<f64> {
    (playing && window_active(ctx)).then(|| ctx.input(|i| i.time))
}

/// The klang logo: the mark on an accent tile, the wordmark beside it.
/// The mark's five bars; with a `time` they bounce like a level meter, each
/// at its own pace, without one they stand in the mark's shape.
fn paint_dancing(p: &egui::Painter, center: egui::Pos2, size: f32, color: egui::Color32, time: Option<f64>) {
    let shape = [0.42, 1.0, 0.74, 0.5, 0.3];
    // Slow enough to read as motion at the ~30 frames a second they are drawn with.
    let pace = [2.6, 3.7, 3.1, 4.4, 2.9];
    // Every edge on a whole device pixel: a bar whose top and bottom fall
    // between pixels is smeared by antialiasing, a little differently each
    // frame, so it shimmers and its middle seems to wander.
    let ppp = p.ctx().pixels_per_point();
    let snap = |v: f32| (v * ppp).round() / ppp;
    let mid = snap(center.y);
    let width = snap(0.12 * size).max(2.0 / ppp);
    let radius = egui::CornerRadius::same((width / 2.0).floor().max(1.0) as u8);
    for (index, (rest, speed)) in shape.iter().zip(pace).enumerate() {
        let height = match time {
            Some(t) => {
                // Smooth sines (no `abs`, whose kink at zero made the bars jerk).
                let t = t as f32;
                let phase = index as f32 * 1.7;
                let wave = 0.6 * (t * speed + phase).sin() + 0.4 * (t * speed * 1.63 + phase * 2.1).sin();
                0.25 + 0.75 * (0.5 + 0.5 * wave)
            }
            None => *rest,
        };
        // Half the height in whole pixels keeps every bar centred on the same line.
        let half = ((height * size / 2.0 * ppp).round() / ppp).max(width / 2.0);
        let left = snap(center.x + (index as f32 - 2.0) * 0.2 * size - width / 2.0);
        let bar = egui::Rect::from_min_max(egui::pos2(left, mid - half), egui::pos2(left + width, mid + half));
        p.rect_filled(bar, radius, color);
    }
}

fn paint_logo(p: &egui::Painter, left_center: egui::Pos2, tile: f32) {
    paint_logo_dancing(p, left_center, tile, None);
}

/// The logo, its bars moving with the music while something plays.
fn paint_logo_dancing(p: &egui::Painter, left_center: egui::Pos2, tile: f32, time: Option<f64>) {
    let rect = egui::Rect::from_min_size(
        left_center - egui::vec2(0.0, tile / 2.0),
        egui::vec2(tile, tile),
    );
    p.rect_filled(rect, egui::CornerRadius::same((tile * 0.28) as u8), ACCENT);
    paint_dancing(p, rect.center(), tile * 0.62, ON_ACCENT, time);
    let word = logo_word(p, tile);
    p.galley(
        egui::pos2(rect.right() + tile * 0.4, left_center.y - word.size().y / 2.0),
        word,
        TEXT,
    );
}

/// A soft round light in the accent that fades out over `radius`.
fn glow(p: &egui::Painter, center: egui::Pos2, radius: f32, strength: f32) {
    // The font texture has a white pixel, so it doubles as "no texture".
    let clear = egui::epaint::Vertex {
        pos: center,
        uv: egui::epaint::WHITE_UV,
        color: egui::Color32::TRANSPARENT,
    };
    let fade = |reach: f32| accent_tint(strength * (1.0 - reach).powi(2));
    let on_ring = |reach: f32, step: i32, color: egui::Color32| {
        let angle = std::f32::consts::TAU * step as f32 / 120.0;
        egui::epaint::Vertex {
            pos: center + radius * reach * egui::vec2(angle.cos(), angle.sin()),
            color,
            ..clear
        }
    };
    let mut mesh = egui::Mesh::with_texture(egui::TextureId::Managed(0));
    // Rings follow a curve instead of a straight line, so the rim has no hard edge.
    for ring in 0..24 {
        let (inner, outer) = (ring as f32 / 24.0, (ring + 1) as f32 / 24.0);
        for step in 0..120 {
            let base = mesh.vertices.len() as u32;
            let (a, b) = (fade(inner), fade(outer));
            mesh.vertices.extend([
                on_ring(inner, step, a),
                on_ring(outer, step, b),
                on_ring(outer, step + 1, b),
                on_ring(inner, step + 1, a),
            ]);
            mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    p.add(egui::Shape::mesh(mesh));
}

/// A panel or card background.
fn surface(fill: egui::Color32, margin: egui::Margin) -> egui::Frame {
    egui::Frame {
        fill,
        inner_margin: margin,
        ..Default::default()
    }
}

/// Reserve `size` in `ui` and hand out a child that fills exactly that rect.
fn zone(ui: &mut egui::Ui, size: egui::Vec2, layout: egui::Layout) -> egui::Ui {
    let (_, rect) = ui.allocate_space(size);
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout))
}

/// A toolbar split into a left zone, a middle zone `center` points wide and a
/// right zone as wide as the left one, so the middle sits in the center
/// whatever the sides hold.
struct Bar {
    left: egui::Ui,
    middle: egui::Ui,
    right: egui::Ui,
}

impl Bar {
    fn new(ui: &mut egui::Ui, height: f32, center: f32) -> Self {
        let width = ui.available_width();
        let side = ((width - center) / 2.0).max(0.0);
        let mut row = zone(
            ui,
            egui::vec2(width, height),
            egui::Layout::left_to_right(egui::Align::Center),
        );
        // The zones touch; any gap between them would push the right one out.
        row.spacing_mut().item_spacing.x = 0.0;
        let mut split = |width, layout| zone(&mut row, egui::vec2(width, height), layout);
        Self {
            left: split(side, egui::Layout::left_to_right(egui::Align::Center)),
            middle: split(width - 2.0 * side, egui::Layout::left_to_right(egui::Align::Center)),
            right: split(side, egui::Layout::right_to_left(egui::Align::Center)),
        }
    }
}

/// One line of `text`, cut with an ellipsis where it is wider than `width`.
fn text_line(
    ui: &egui::Ui,
    text: &str,
    width: f32,
    font: egui::FontId,
    color: egui::Color32,
    halign: egui::Align,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap.max_width = width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.halign = halign;
    ui.painter().layout_job(job)
}

/// Paint `galley` vertically centered in `rect`, on the side its alignment asks for.
/// A right-aligned galley hangs left of its origin, so it is anchored at the right edge.
fn galley_in(p: &egui::Painter, rect: egui::Rect, galley: Arc<egui::Galley>, color: egui::Color32) {
    let top = rect.center().y - galley.size().y / 2.0;
    let x = match galley.job.halign {
        egui::Align::Min => rect.left(),
        egui::Align::Center => rect.center().x,
        egui::Align::Max => rect.right(),
    };
    p.galley(egui::pos2(x, top), galley, color);
}

/// A title over a quieter second line, each cut to `width` and centered in its row.
fn stacked_lines(ui: &mut egui::Ui, first: &str, second: &str, width: f32) {
    let first_line = text_line(ui, first, width, font(TEXT_BODY), TEXT, egui::Align::Min);
    let second_line = text_line(ui, second, width, font(TEXT_SMALL), TEXT_WEAK, egui::Align::Min);
    let height = first_line.size().y + SPACE_XS + second_line.size().y;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let p = ui.painter();
    p.galley(rect.min, first_line, TEXT);
    p.galley(
        egui::pos2(rect.left(), rect.bottom() - second_line.size().y),
        second_line,
        TEXT_WEAK,
    );
}

/// The first letter of `name`, uppercased, for artist avatars.
fn initial(name: &str) -> String {
    name.chars()
        .next()
        .and_then(|letter| letter.to_uppercase().next())
        .unwrap_or('?')
        .to_string()
}

/// Whether the server turned the credentials down, as opposed to not being
/// reachable: only then does klang send anyone back to the login.
fn is_rejection(raw: &str) -> bool {
    let lower = raw.to_lowercase();
    lower.contains("wrong username") || lower.contains("code 40") || lower.contains("http 401") || lower.contains("http 403")
}

/// A failed request in words a listener understands; the raw text stays on hover.
fn human_error(raw: &str) -> &'static str {
    let lower = raw.to_lowercase();
    if raw == t(Key::SessionExpired) {
        t(Key::SignInAgain)
    } else if lower.starts_with(&t(Key::AccountPrefix).to_lowercase()) {
        t(Key::AccountFailed)
    } else if lower.starts_with(&t(Key::PleaseFill).to_lowercase()) {
        t(Key::DetailsMissing)
    } else if lower.contains("wrong username") || lower.contains("code 40") {
        t(Key::WrongLogin)
    } else if lower.contains("http 401") || lower.contains("http 403") {
        // The gate answers before Navidrome when its header or Basic is missing.
        t(Key::GateRefused)
    } else if lower.contains("http 5") || lower.contains("connect") || lower.contains("timed out") || lower.contains("dns") {
        t(Key::Unreachable)
    } else if lower.contains("http 404") {
        t(Key::NotFound)
    } else {
        t(Key::RequestFailed)
    }
}

/// Below this window width klang lays itself out for a phone.
const PHONE_WIDTH: f32 = 600.0;
/// Content narrower than this drops the artist and album columns.
const NARROW: f32 = 520.0;
const PHONE_BAR: f32 = 52.0;
const PHONE_TABS: f32 = 58.0;
const PHONE_MINI: f32 = 60.0;

fn is_phone(ctx: &egui::Context) -> bool {
    ctx.screen_rect().width() < PHONE_WIDTH
}

/// Room for the status bar and the home indicator on an iPhone, which egui
/// draws under; nothing elsewhere.
fn safe_top() -> f32 {
    if cfg!(target_os = "ios") { 56.0 } else if cfg!(target_os = "android") { 34.0 } else { 0.0 }
}

fn safe_bottom() -> f32 {
    if cfg!(target_os = "ios") { 30.0 } else if cfg!(target_os = "android") { 18.0 } else { 0.0 }
}

/// Recent places listed in the sidebar.
const RECENT_SHOWN: usize = 8;

/// Songs under t(Key::Popular) on an artist page.
const TOP_SONGS: usize = 5;
/// Songs a play from t(Key::Popular) queues: the shown ones, then the
/// artist's other songs in the library.
const TOP_QUEUE: usize = 200;

/// How many song downloads stay in memory.
const STREAM_CACHE: usize = 4;
/// Seconds of a song that have to be in before it starts.
const HEAD_START: u64 = 8;

/// The pause in typing after which the library is searched (search page only).
const TYPING_PAUSE: f64 = 0.4;

/// How long a song may wait for data before the listener hears why.
const STALL_NOTICE: std::time::Duration = std::time::Duration::from_secs(15);

/// Status questions to a speaker in a row without an answer before this
/// device stops waiting for it (about ten seconds at one every three).
const GIVE_UP_AFTER: u32 = 3;

/// How long a song sent to a speaker may take to start there (Alexa takes
/// three to five seconds); until then the speaker still reports the one before.
const SPEAKER_STARTS_WITHIN: f64 = 20.0;

/// How long a pause or play from here takes to reach the speaker.
const SPEAKER_OBEYS_WITHIN: f64 = 5.0;

/// What this device waits for the speaker to play after a command from here.
#[derive(Clone, Debug, PartialEq)]
enum Wanted {
    /// This song: picked here.
    Song(String),
    /// Any song but this one: skipped from here (the next one may be past
    /// the app's queue, where the Echo goes on with the artist).
    Away(String),
}

impl Wanted {
    fn met_by(&self, id: &str) -> bool {
        match self {
            Wanted::Song(wanted) => wanted == id,
            Wanted::Away(left) => left != id,
        }
    }
}

/// Texture keys for pictures that come from a catalogue instead of the server.
const CATALOGUE: &str = "cat:";
const ARTIST_IMAGE: &str = "artist:";
const URL_PICTURE: &str = "url:";
const SEP: char = '\u{1f}';

/// Albums the server has no cover for get one looked up by artist and name;
/// "[Unknown Album]" names nothing that could be looked up.
fn catalogue_covers(albums: &mut [Album]) {
    for album in albums.iter_mut() {
        if album.cover_art.is_empty() && !album.name.is_empty() && !album.name.starts_with('[') {
            album.cover_art = format!("{CATALOGUE}{}{SEP}{}", album.artist, album.name);
        }
    }
}

/// The texture key of an artist's picture.
fn artist_image_key(artist: &Artist) -> String {
    format!("{ARTIST_IMAGE}{}{SEP}{}", artist.id, artist.name)
}

/// A random number from the clock and a counter; good enough to shuffle a queue.
fn random() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static STATE: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos() as u64);
    let mut x = STATE.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed) ^ nanos;
    // splitmix64
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// `first`, then every other song of `songs` in random order.
fn shuffled_after(first: &Song, songs: &[Song]) -> Vec<Song> {
    let mut rest: Vec<Song> = songs.iter().filter(|song| song.id != first.id).cloned().collect();
    for index in (1..rest.len()).rev() {
        let other = (random() % (index as u64 + 1)) as usize;
        rest.swap(index, other);
    }
    std::iter::once(first.clone()).chain(rest).collect()
}

/// "45 min" or "1 h 12 min" for a run of tracks.
fn minutes(seconds: u64) -> String {
    let minutes = seconds / 60;
    if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} h {:02} min", minutes / 60, minutes % 60)
    }
}

/// "12 Titel · 45 min" ("12 tracks · 45 min") for a list of tracks.
fn track_meta(songs: &[Song]) -> String {
    let total: u64 = songs.iter().map(|song| song.duration).sum();
    format!("{} · {}", i18n::tracks(songs.len()), minutes(total))
}

/// Keyboard-focus ring, so a button reached with Tab is visible.
fn focus_ring(ui: &egui::Ui, rect: egui::Rect, radius: egui::CornerRadius, response: &egui::Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            radius,
            stroke(2.0, ACCENT),
            egui::StrokeKind::Inside,
        );
    }
}

/// A square icon button that lights up under the pointer, e.g. reload.
fn icon_button(ui: &mut egui::Ui, icon: Icon, tooltip: &str) -> egui::Response {
    icon_button_if(ui, icon, tooltip, true)
}

/// `icon_button` that is greyed out and ignores clicks unless `enabled`.
fn icon_button_if(ui: &mut egui::Ui, icon: Icon, tooltip: &str, enabled: bool) -> egui::Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(CONTROL, CONTROL), sense);
    let hovered = enabled && response.hovered();
    if hovered {
        ui.painter().rect_filled(rect, RADIUS_M, hover_fill());
    }
    let color = match (enabled, hovered) {
        (false, _) => SURFACE,
        (_, true) => TEXT,
        _ => TEXT_WEAK,
    };
    paint_icon(ui.painter(), icon, rect.center(), ICON, color);
    focus_ring(ui, rect, RADIUS_M, &response);
    response.on_hover_text(tooltip)
}

/// Back or forward: a round button with its own surface, so it reads as a
/// button even at rest; grey and inert when there is nowhere to go.
fn history_button(ui: &mut egui::Ui, icon: Icon, tooltip: &str, enabled: bool) -> egui::Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(CONTROL, CONTROL), sense);
    let hovered = enabled && response.hovered();
    let p = ui.painter();
    if enabled {
        p.circle_filled(rect.center(), CONTROL / 2.0 - 2.0, if hovered { SURFACE } else { ELEVATED });
    }
    let color = match (enabled, hovered) {
        (false, _) => SURFACE,
        (_, true) => TEXT,
        _ => TEXT_WEAK,
    };
    paint_icon(p, icon, rect.center(), ICON, color);
    focus_ring(ui, rect, PILL, &response);
    response.on_hover_text(tooltip)
}

/// What a tap on a catalogue row asked for.
#[derive(PartialEq)]
enum CatalogueTap {
    None,
    /// The button: fetch it to the server (or play, when `present`).
    Action,
    /// The row itself: open it / play it.
    Open,
}

/// A part of the search page (see `App::search_sections`).
#[derive(Clone, Debug, PartialEq)]
enum SearchSection {
    Artists,
    Albums,
    Songs,
    /// Podcasts found that are subscribed already.
    Podcasts(Vec<api::Podcast>),
    /// Music the catalogue has and the library lacks.
    Catalogue,
    /// Podcasts found that are not subscribed.
    NewPodcasts(Vec<api::Podcast>),
    /// Searched as typed: a hint that Return looks further.
    MoreOnReturn,
}

impl SearchSection {
    fn has_results(&self) -> bool {
        !matches!(self, SearchSection::MoreOnReturn)
    }
}

/// Podcast results split into those already subscribed (by feed, or by
/// name) and new ones, each in the directory's order.
fn podcasts_by_subscription(hits: &[api::Podcast], subscribed: &[api::Podcast]) -> (Vec<api::Podcast>, Vec<api::Podcast>) {
    hits.iter().cloned().partition(|hit| {
        subscribed.iter().any(|mine| mine.feed == hit.feed || (!mine.title.is_empty() && mine.title.eq_ignore_ascii_case(&hit.title)))
    })
}

/// A catalogue result: picture, title over subtitle, album and length (when
/// there is room) and on the right the action, or how far the wish got.
/// `present`: already on the server, so the button plays instead. Without
/// `can_wish` (no `klang-requests` on the server) a missing one has no button.
/// On a phone the button shrinks to its icon and the album column goes.
#[allow(clippy::too_many_arguments)]
fn catalogue_row(
    ui: &mut egui::Ui,
    picture: Option<egui::TextureId>,
    round: bool,
    title: &str,
    subtitle: &str,
    album: &str,
    duration: u64,
    wish: Option<&Request>,
    action: &str,
    present: bool,
    can_wish: bool,
) -> CatalogueTap {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 56.0), egui::Sense::click());
    let compact = rect.width() < NARROW;
    let p = ui.painter();
    if response.hovered() {
        p.rect_filled(rect, RADIUS_S, hover_fill());
    }
    let thumb = egui::Rect::from_min_size(rect.left_top() + egui::vec2(SPACE_S, 8.0), egui::vec2(40.0, 40.0));
    let radius = if round { egui::CornerRadius::same(20) } else { RADIUS_S };
    match picture {
        Some(texture) => {
            egui::Image::new(egui::load::SizedTexture::new(texture, thumb.size()))
                .corner_radius(radius)
                .paint_at(ui, thumb);
        }
        None => {
            p.rect_filled(thumb, radius, ELEVATED);
        }
    }
    let button_width = if compact { 40.0 } else { 150.0 };
    let left = thumb.right() + SPACE_M;
    let right = rect.right() - button_width - SPACE_M;
    let wide_columns = !compact && !album.is_empty();
    let text_width = ((right - left) * if wide_columns { 0.55 } else { 1.0 }).max(40.0);
    let subtitle = if compact && duration > 0 { format!("{subtitle} · {}", format_duration(duration)) } else { subtitle.to_owned() };
    let first = text_line(ui, title, text_width, strong(TEXT_BODY - 0.5), TEXT, egui::Align::Min);
    let second = text_line(ui, &subtitle, text_width, font(TEXT_SMALL), TEXT_WEAK, egui::Align::Min);
    let top = rect.center().y - (first.size().y + 2.0 + second.size().y) / 2.0;
    let first_height = first.size().y;
    p.galley(egui::pos2(left, top), first, TEXT);
    p.galley(egui::pos2(left, top + first_height + 2.0), second, TEXT_WEAK);
    if wide_columns {
        let column = egui::Rect::from_min_max(egui::pos2(left + text_width + SPACE_L, rect.top()), egui::pos2(right - 56.0, rect.bottom()));
        let galley = text_line(ui, album, column.width().max(10.0), font(TEXT_SMALL), TEXT_WEAK, egui::Align::Min);
        galley_in(p, column, galley, TEXT_WEAK);
        let time = egui::Rect::from_min_max(egui::pos2(right - 52.0, rect.top()), egui::pos2(right, rect.bottom()));
        let galley = text_line(ui, &format_duration(duration), 52.0, font(TEXT_SMALL), TEXT_WEAK, egui::Align::Max);
        galley_in(p, time, galley, TEXT_WEAK);
    }
    let opened = if response.clicked() { CatalogueTap::Open } else { CatalogueTap::None };
    // The action, or the wish's progress in its place.
    let slot = if compact {
        egui::Rect::from_center_size(egui::pos2(rect.right() - SPACE_S - 20.0, rect.center().y), egui::vec2(40.0, 40.0))
    } else {
        egui::Rect::from_min_max(egui::pos2(rect.right() - button_width, rect.top() + 12.0), egui::pos2(rect.right() - SPACE_S, rect.bottom() - 12.0))
    };
    if present {
        let tap = ui.interact(slot, response.id.with("play"), egui::Sense::click());
        if !compact {
            ui.painter().rect_filled(slot, BUTTON_RADIUS, if tap.hovered() { SURFACE } else { ELEVATED });
        }
        let icon_at = if compact { slot.center() } else { slot.left_center() + egui::vec2(SPACE_M + 7.0, 0.0) };
        paint_icon(ui.painter(), Icon::Play, icon_at, 15.0, TEXT);
        if !compact {
            let text = egui::Rect::from_min_max(egui::pos2(icon_at.x + 14.0, slot.top()), slot.max);
            galley_in(ui.painter(), text, text_line(ui, t(Key::Play), text.width(), strong(TEXT_SMALL), TEXT, egui::Align::Min), TEXT);
        }
        return if tap.clicked() { CatalogueTap::Action } else { opened };
    }
    if !can_wish {
        return opened;
    }
    match wish {
        Some(wish) if wish.pending() => {
            let spinner = if compact { slot.shrink(12.0) } else { egui::Rect::from_center_size(slot.left_center() + egui::vec2(10.0, 0.0), egui::vec2(16.0, 16.0)) };
            egui::Spinner::new().size(16.0).color(ACCENT).paint_at(ui, spinner);
            if !compact {
                let label = if wish.state == "loading" { t(Key::Loading) } else { t(Key::Requested) };
                let text = egui::Rect::from_min_max(egui::pos2(slot.left() + 26.0, slot.top()), slot.max);
                galley_in(ui.painter(), text, text_line(ui, label, text.width(), font(TEXT_SMALL), TEXT_WEAK, egui::Align::Min), TEXT_WEAK);
            }
            opened
        }
        Some(wish) if wish.state == "done" => {
            let tick = if compact { slot.center() } else { slot.left_center() + egui::vec2(8.0, 0.0) };
            p.add(egui::Shape::line(
                vec![tick + egui::vec2(-5.0, 0.0), tick + egui::vec2(-1.5, 3.5), tick + egui::vec2(5.0, -4.0)],
                stroke(2.0, ACCENT),
            ));
            if !compact {
                let label = if wish.kind == "artist" { t(Key::LidarrLoading) } else { t(Key::OnServer) };
                let text = egui::Rect::from_min_max(egui::pos2(slot.left() + 22.0, slot.top()), slot.max);
                galley_in(p, text, text_line(ui, label, text.width(), strong(TEXT_SMALL), ACCENT, egui::Align::Min), ACCENT);
            }
            opened
        }
        Some(wish) if wish.state == "failed" => {
            let tap = ui.interact(slot, response.id.with("retry"), egui::Sense::click());
            if compact {
                paint_icon(ui.painter(), Icon::Reload, slot.center(), 16.0, DANGER);
            } else {
                let label = format!("{}{}", t(Key::WishNotFound), if wish.detail.is_empty() { String::new() } else { format!(" · {}", wish.detail) });
                galley_in(p, slot, text_line(ui, &label, slot.width(), font(TEXT_SMALL), DANGER, egui::Align::Min), DANGER);
            }
            if tap.on_hover_text(t(Key::TryAgain)).clicked() { CatalogueTap::Action } else { opened }
        }
        _ => {
            let tap = ui.interact(slot, response.id.with("wish"), egui::Sense::click());
            let fill = if tap.hovered() { accent_tint(0.3) } else { accent_tint(0.16) };
            ui.painter().rect_filled(slot, if compact { egui::CornerRadius::same(20) } else { BUTTON_RADIUS }, fill);
            if compact {
                paint_icon(ui.painter(), Icon::Download, slot.center(), 16.0, ACCENT);
            } else {
                let icon_at = slot.left_center() + egui::vec2(SPACE_M + 7.0, 0.0);
                paint_icon(ui.painter(), Icon::Download, icon_at, 15.0, ACCENT);
                let text = egui::Rect::from_min_max(egui::pos2(icon_at.x + 14.0, slot.top()), slot.max);
                galley_in(ui.painter(), text, text_line(ui, action, text.width(), strong(TEXT_SMALL), ACCENT, egui::Align::Min), ACCENT);
            }
            if tap.on_hover_text(action).clicked() { CatalogueTap::Action } else { opened }
        }
    }
}

/// The view a recent place opens.
fn recent_view(item: &Recent) -> Option<View> {
    match item.kind.as_str() {
        "album" => Some(View::Album { id: item.id.clone() }),
        "playlist" => Some(View::Playlist { id: item.id.clone(), name: item.name.clone() }),
        "artist" => Some(View::ArtistAlbums { id: item.id.clone(), name: item.name.clone() }),
        "favorites" => Some(View::Favorites),
        _ => None,
    }
}

fn recent_view_key(item: &Recent) -> String {
    match item.kind.as_str() {
        "album" => format!("album/{}", item.id),
        "playlist" => format!("playlist/{}", item.id),
        "artist" => format!("artist/{}", item.id),
        "favorites" => "favorites".to_owned(),
        _ => String::new(),
    }
}

/// One recent place in the sidebar: its picture (round for an artist, a heart
/// tile for the favourites), its name, and what it is.
fn recent_entry(ui: &mut egui::Ui, picture: Option<egui::TextureId>, item: &Recent, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), egui::Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, RADIUS_M, accent_tint(0.14));
    } else if response.hovered() {
        p.rect_filled(rect, RADIUS_M, hover_fill());
    }
    let thumb = egui::Rect::from_min_size(rect.left_top() + egui::vec2(SPACE_S, 6.0), egui::vec2(32.0, 32.0));
    let round = item.kind == "artist";
    let radius = if round { egui::CornerRadius::same(16) } else { RADIUS_S };
    match (picture, item.kind.as_str()) {
        (_, "favorites") => {
            p.rect_filled(thumb, radius, accent_tint(0.25));
            paint_icon(p, Icon::Heart, thumb.center(), 16.0, ACCENT);
        }
        (Some(texture), _) => {
            egui::Image::new(egui::load::SizedTexture::new(texture, thumb.size()))
                .corner_radius(radius)
                .paint_at(ui, thumb);
        }
        (None, _) => {
            p.rect_filled(thumb, radius, ELEVATED);
            paint_icon(p, Icon::Mark, thumb.center(), 14.0, TEXT.gamma_multiply(0.2));
        }
    }
    let kind = match item.kind.as_str() {
        "album" => "Album",
        "playlist" => "Playlist",
        "artist" => t(Key::Artist),
        _ => t(Key::YourHearts),
    };
    let left = thumb.right() + SPACE_S + 2.0;
    let width = (rect.right() - SPACE_S - left).max(10.0);
    let color = if selected { ACCENT } else { TEXT };
    let shown = if item.kind == "favorites" { t(Key::Favorites) } else { item.name.as_str() };
    let name = text_line(ui, shown, width, font(TEXT_SMALL + 0.5), color, egui::Align::Min);
    let what = text_line(ui, kind, width, font(TEXT_CAPTION), TEXT_WEAK, egui::Align::Min);
    let top = rect.center().y - (name.size().y + what.size().y) / 2.0;
    let height = name.size().y;
    p.galley(egui::pos2(left, top), name, color);
    p.galley(egui::pos2(left, top + height), what, TEXT_WEAK);
    response.clicked()
}

/// The speaker button while music plays on a speaker: lit in the accent.
fn lit_cast(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().rect_filled(rect, RADIUS_M, accent_tint(0.18));
    paint_icon(ui.painter(), Icon::Cast, rect.center(), ICON, ACCENT);
}

/// One choice in the speaker picker: name, kind, a mark on the active one.
fn speaker_row(ui: &mut egui::Ui, name: &str, kind: &str, active: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), egui::Sense::click());
    let p = ui.painter();
    if response.hovered() {
        p.rect_filled(rect, RADIUS_M, hover_fill());
    }
    let color = if active { ACCENT } else { TEXT };
    paint_icon(p, Icon::Cast, rect.left_center() + egui::vec2(SPACE_M + ICON / 2.0, 0.0), ICON, color);
    let left = rect.left() + SPACE_M * 2.0 + ICON;
    let title = text_line(ui, name, rect.right() - left - SPACE_M, strong(TEXT_BODY - 0.5), color, egui::Align::Min);
    let second = text_line(ui, kind, rect.right() - left - SPACE_M, font(TEXT_SMALL), TEXT_WEAK, egui::Align::Min);
    let top = rect.center().y - (title.size().y + second.size().y) / 2.0;
    let height = title.size().y;
    p.galley(egui::pos2(left, top), title, color);
    p.galley(egui::pos2(left, top + height), second, TEXT_WEAK);
    response
}

/// A small text action, e.g. t(Key::AddHeader).
fn quiet_link(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let response = ui.add(
        egui::Label::new(egui::RichText::new(label).size(TEXT_SMALL).color(ACCENT)).sense(egui::Sense::click()),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// The one filled button of the app: the accent, `width` points wide.
fn accent_button(ui: &mut egui::Ui, icon: Option<Icon>, label: &str, width: f32) -> egui::Response {
    let text = ui
        .painter()
        .layout_no_wrap(label.to_owned(), strong(TEXT_BODY), ON_ACCENT);
    let icon_width = if icon.is_some() { ICON + SPACE_S } else { 0.0 };
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, CONTROL), egui::Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        accent_pressed()
    } else if response.hovered() {
        accent_hover()
    } else {
        ACCENT
    };
    let p = ui.painter();
    p.rect_filled(rect, BUTTON_RADIUS, fill);
    let left = rect.center().x - (icon_width + text.size().x) / 2.0;
    if let Some(icon) = icon {
        paint_icon(p, icon, egui::pos2(left + ICON / 2.0, rect.center().y), ICON, ON_ACCENT);
    }
    let text_rect = egui::Rect::from_min_size(egui::pos2(left + icon_width, rect.top()), rect.size());
    galley_in(p, text_rect, text, ON_ACCENT);
    focus_ring(ui, rect, BUTTON_RADIUS, &response);
    response
}

/// The second way beside the accent button: outlined, same size.
fn outline_button(ui: &mut egui::Ui, label: &str, width: f32) -> egui::Response {
    let text = ui.painter().layout_no_wrap(label.to_owned(), strong(TEXT_BODY), TEXT);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, CONTROL), egui::Sense::click());
    let fill = if response.hovered() || response.is_pointer_button_down_on() { hover_fill() } else { egui::Color32::TRANSPARENT };
    let p = ui.painter();
    p.rect_filled(rect, BUTTON_RADIUS, fill);
    p.rect_stroke(rect, BUTTON_RADIUS, stroke(1.0, border()), egui::StrokeKind::Inside);
    let text_rect = egui::Rect::from_min_size(egui::pos2(rect.center().x - text.size().x / 2.0, rect.top()), rect.size());
    galley_in(p, text_rect, text, TEXT);
    focus_ring(ui, rect, BUTTON_RADIUS, &response);
    response
}

/// The accent button while what it started is under way: faint, not clickable.
fn waiting_button(ui: &mut egui::Ui, label: &str, width: f32) {
    let text = ui.painter().layout_no_wrap(label.to_owned(), strong(TEXT_BODY), TEXT_WEAK);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, CONTROL), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, BUTTON_RADIUS, accent_tint(0.18));
    let text_rect = egui::Rect::from_min_size(egui::pos2(rect.center().x - text.size().x / 2.0, rect.top()), rect.size());
    galley_in(p, text_rect, text, TEXT_WEAK);
}

/// A chevron and a label that fold part of a form open or shut; `true` when clicked.
fn fold_toggle(ui: &mut egui::Ui, label: &str, open: bool) -> bool {
    let label = ui.painter().layout_no_wrap(label.to_owned(), font(TEXT_SMALL), TEXT);
    let (rect, toggle) = ui.allocate_exact_size(egui::vec2(ICON + SPACE_XS + label.size().x, ICON), egui::Sense::click());
    let color = if open || toggle.hovered() { TEXT } else { TEXT_WEAK };
    let chevron = rect.left_center() + egui::vec2(ICON / 2.0 - 2.0, 0.0);
    let (a, b, c) = if open {
        (egui::vec2(-4.0, -2.0), egui::vec2(0.0, 2.5), egui::vec2(4.0, -2.0))
    } else {
        (egui::vec2(-2.0, -4.0), egui::vec2(2.5, 0.0), egui::vec2(-2.0, 4.0))
    };
    ui.painter().add(egui::Shape::line(vec![chevron + a, chevron + b, chevron + c], stroke(1.5, color)));
    let text_rect = egui::Rect::from_min_max(egui::pos2(rect.left() + ICON + SPACE_XS, rect.top()), rect.max);
    galley_in(ui.painter(), text_rect, label, color);
    toggle.clicked()
}

/// "——  oder  ——" between two ways to sign in.
fn or_divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), TEXT_SMALL + 4.0), egui::Sense::hover());
    let text = ui.painter().layout_no_wrap(t(Key::Or).to_owned(), font(TEXT_SMALL), text_faint());
    let (gap, y) = (text.size().x / 2.0 + SPACE_S, rect.center().y);
    let p = ui.painter();
    p.line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.center().x - gap, y)], stroke(1.0, border()));
    p.line_segment([egui::pos2(rect.center().x + gap, y), egui::pos2(rect.right(), y)], stroke(1.0, border()));
    p.galley(rect.center() - text.size() / 2.0, text, text_faint());
}

/// Small uppercase label above a group of entries or results.
fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(
        egui::RichText::new(text.to_uppercase())
            .font(strong(TEXT_CAPTION))
            .extra_letter_spacing(0.6)
            .color(text_faint()),
    ));
}

/// A heading inside a view, e.g. t(Key::Popular) on an artist page.
fn section_heading(ui: &mut egui::Ui, title: &str) {
    ui.add(egui::Label::new(egui::RichText::new(title).font(strong(TEXT_TITLE + 4.0)).color(TEXT)));
    ui.add_space(SPACE_S);
}

/// The title of a view with an optional count beside it, e.g. "Alben  12".
fn view_heading(ui: &mut egui::Ui, title: &str, count: Option<String>) {
    // Bottom-aligned in a row one heading tall, so the count sits on the title's baseline.
    let row = egui::vec2(ui.available_width(), TEXT_HEADING * 1.3);
    ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Max), |ui| {
        ui.spacing_mut().item_spacing.x = SPACE_S;
        ui.add(egui::Label::new(
            egui::RichText::new(title)
                .font(strong(TEXT_HEADING))
                .color(TEXT),
        ));
        if let Some(count) = count {
            ui.add(egui::Label::new(
                egui::RichText::new(count).size(TEXT_TITLE).color(text_faint()),
            ));
        }
    });
    ui.add_space(SPACE_L);
}

/// One line of the sidebar; returns `true` when it was clicked.
/// `icon` leads a library entry; a playlist gets a dot in its own colour instead.
fn nav_entry(ui: &mut egui::Ui, icon: Option<Icon>, dot: Option<egui::Color32>, label: &str, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), NAV_ROW),
        egui::Sense::click(),
    );
    let hovered = response.hovered();
    let color = if selected {
        ACCENT
    } else if hovered {
        TEXT
    } else {
        TEXT_WEAK
    };
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, RADIUS_M, accent_tint(0.14));
    } else if hovered {
        p.rect_filled(rect, RADIUS_M, hover_fill());
    }
    let mut left = rect.left() + SPACE_M;
    if let Some(icon) = icon {
        paint_icon(
            p,
            icon,
            egui::pos2(left + ICON / 2.0, rect.center().y),
            ICON,
            color,
        );
        left += ICON + SPACE_M;
    }
    if let Some(dot) = dot {
        p.circle_filled(egui::pos2(left + 3.0, rect.center().y), 3.5, dot);
        left += 6.0 + SPACE_M;
    }
    let text = egui::Rect::from_min_max(
        egui::pos2(left, rect.top()),
        egui::pos2(rect.right() - SPACE_M, rect.bottom()),
    );
    let galley = text_line(ui, label, text.width(), font(TEXT_BODY), color, egui::Align::Min);
    galley_in(p, text, galley, color);
    response.clicked()
}

/// How wide a tile is when tiles around `ideal` points wide, `gap` apart, fill `width`.
fn tile_width(width: f32, gap: f32, ideal: f32, max: f32) -> f32 {
    let columns = ((width + gap) / (ideal + gap)).round().max(1.0);
    ((width - gap * (columns - 1.0)) / columns)
        .floor()
        .min(max)
        .max(0.0)
}

/// Icon, title and hint in the middle of the space a list left empty.
fn empty_state(ui: &mut egui::Ui, icon: Icon, title: &str, hint: &str) {
    let (_, rect) = ui.allocate_space(ui.available_size());
    let center = rect.center() - egui::vec2(0.0, SPACE_XL);
    let p = ui.painter();
    let badge = center - egui::vec2(0.0, 52.0);
    p.circle_filled(badge, 32.0, ELEVATED);
    paint_icon(p, icon, badge, 32.0, TEXT_WEAK);
    // Title and hint wrap to the width there is, centered line by line.
    let wrap = (rect.width() - SPACE_XL * 2.0).clamp(120.0, 420.0);
    let centered = |text: &str, font_id: egui::FontId, color: egui::Color32| {
        let mut job = egui::text::LayoutJob::simple(text.to_owned(), font_id, color, wrap);
        job.halign = egui::Align::Center;
        p.layout_job(job)
    };
    let mut y = center.y - 12.0;
    if !title.is_empty() {
        let galley = centered(title, font(TEXT_TITLE), TEXT);
        let height = galley.size().y;
        p.galley(egui::pos2(center.x, y), galley, TEXT);
        y += height + SPACE_S;
    }
    if !hint.is_empty() {
        let galley = centered(hint, font(TEXT_BODY), TEXT_WEAK);
        p.galley(egui::pos2(center.x, y), galley, TEXT_WEAK);
    }
}

/// Spinner and label in the middle of the space a list is about to fill.
fn loading_state(ui: &mut egui::Ui, text: &str) {
    let (_, rect) = ui.allocate_space(ui.available_size());
    let center = rect.center() - egui::vec2(0.0, SPACE_XL);
    let spinner = egui::Rect::from_center_size(center - egui::vec2(0.0, 26.0), egui::vec2(28.0, 28.0));
    egui::Spinner::new().size(28.0).color(ACCENT).paint_at(ui, spinner);
    ui.painter().text(
        center + egui::vec2(0.0, 10.0),
        egui::Align2::CENTER_CENTER,
        text,
        font(TEXT_BODY),
        TEXT_WEAK,
    );
}

/// The "loading" or "nothing here" block of a list that has no rows yet.
fn list_state(ui: &mut egui::Ui, ready: bool, icon: Icon, loading: &str, empty: &str) {
    if ready {
        empty_state(ui, icon, empty, "");
    } else {
        loading_state(ui, loading);
    }
}

/// A round avatar with the first letter of `name` on it.
/// A picture cut to a circle, e.g. an artist's photo.
fn paint_round_picture(ui: &egui::Ui, texture: egui::TextureId, center: egui::Pos2, radius: f32) {
    let rect = egui::Rect::from_center_size(center, egui::vec2(radius * 2.0, radius * 2.0));
    egui::Image::new(egui::load::SizedTexture::new(texture, rect.size()))
        .corner_radius(egui::CornerRadius::same(radius.min(255.0) as u8))
        .paint_at(ui, rect);
}

fn paint_avatar(p: &egui::Painter, center: egui::Pos2, radius: f32, name: &str) {
    let hue = hue_of(name);
    p.circle_filled(center, radius, ELEVATED);
    p.circle_filled(center, radius, hue.gamma_multiply(0.16));
    let letter = p.layout_no_wrap(initial(name), strong(radius * 0.8), hue);
    p.galley(center - letter.size() / 2.0, letter, hue);
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum View {
    Albums,
    Artists,
    Playlists,
    Search,
    Favorites,
    /// The playing song's words, timed lines following the music.
    Lyrics,
    /// Songs kept on the device, to play offline.
    Downloads,
    Queue,
    /// The phone's full-screen player.
    NowPlaying,
    ArtistAlbums { id: String, name: String },
    /// An artist from the catalogue (Deezer), browsed like one in the library.
    CatalogueArtist { id: u64, name: String },
    /// An album from the catalogue with every track.
    CatalogueAlbum { id: u64, title: String },
    Album { id: String },
    Playlist { id: String, name: String },
    /// A podcast's episodes, by its feed.
    Podcast { feed: String, title: String },
    /// What loading and playing did lately (see `diag`), to read or copy.
    Log,
}

enum Msg {
    Version(String),
    /// Which optional server extensions answered.
    Extensions(Extensions),
    CatalogueArtistPage(u64, Result<CatalogueArtistPage, String>),
    /// The catalogue's page for a library artist, by the library's name.
    ArtistCatalogue(String, Option<CatalogueArtistPage>),
    /// Catalogue albums' songs as (artist, title), by album id.
    CatalogueTracklists(Vec<(u64, Vec<(String, String)>)>),
    CatalogueAlbumPage(u64, Result<CatalogueAlbumPage, String>),
    /// The library's songs by this artist, to mark what is already here.
    LibraryOf(Vec<Song>),
    /// A song's words (or none), by song id.
    Lyrics(String, Lyrics),
    /// A wished song arrived on the server and was asked to play then.
    Arrived(Option<Song>),
    Artists(Vec<Artist>),
    Albums(Vec<Album>),
    /// The albums of the artist page, kept apart from the library grid.
    ArtistAlbums(Vec<Album>),
    /// The best-known songs of the artist named, from the library.
    ArtistTop(String, Vec<Song>),
    /// A request whose answer needs nothing done, e.g. a scrobble.
    Done,
    /// The server turned the login down: back to the form, with the reason.
    LoginFailed(String),
    /// Whether the server at this address offers account login (`/_gate/sso`).
    Sso(String, Option<auth::Sso>),
    /// The places played from lately.
    History(Vec<Recent>),
    /// Catalogue results for a query.
    Catalogue(String, CatalogueHit),
    /// Podcasts found for the search named.
    PodcastHits(String, Vec<api::Podcast>),
    PodcastPage(String, Result<api::PodcastPage, String>),
    /// The downloaded episodes of the show named, as library songs.
    PodcastSongs(String, Vec<Song>),
    Podcasts(Vec<api::Podcast>),
    /// A wish was sent (or not), filed under its key.
    Wished(String, Result<Request, String>),
    /// The server's wishes as they stand now.
    Wishes(Vec<Request>),
    /// The Echos the server knows, or why they could not be listed.
    Speakers(Result<Vec<Speaker>, String>),
    /// The queue went to this speaker, or did not.
    Cast(Result<Speaker, String>),
    /// What the speaker plays now: song id, milliseconds in, playing; None
    /// when it is idle; an error when it could not be asked.
    EchoStatus(Result<Option<(Song, u64, bool)>, String>),
    /// Speakers klang plays on right now, also when started by voice.
    EchoSessions(Vec<(Speaker, Song, u64, bool)>),
    AlbumTracks(Box<Album>, Vec<Song>),
    Playlists(Vec<Playlist>),
    PlaylistTracks(Vec<Song>),
    /// The hearted songs, for the favourites view and to seed `hearts`.
    Favorites(Vec<Song>),
    /// A heart change reached the server.
    HeartSaved,
    /// A heart change the server refused: undo it locally.
    HeartFailed(String, bool, String),
    /// Results with the query they answer, so a stale one can be dropped.
    Search(String, SearchHit),
    /// A cover already decoded off the UI thread, with its average colour.
    CoverImage(String, egui::ColorImage, Option<egui::Color32>),
    /// A cover could not be fetched; its tile keeps the placeholder, no error shown.
    CoverFailed(String),
    /// A cover the server was too busy for (or the connection dropped): asked
    /// again in a while, not remembered as missing.
    CoverLater(String),
    /// All songs of an artist's albums, by artist id, to shuffle.
    ArtistSongs(String, Result<Vec<Song>, String>),
    Error(String),
}

/// What the player is doing, read once per frame so bar and rows agree.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Playback {
    /// The stream of the chosen song is still on its way.
    loading: bool,
    /// A track is loaded, playing or paused.
    active: bool,
    /// Sound is coming out.
    playing: bool,
    /// Seconds into the current track.
    elapsed: u64,
    position_ms: u64,
}

impl Playback {
    fn of(player: &Player, stream_pending: bool) -> Self {
        let state = player.state();
        Self {
            loading: (stream_pending && !state.active) || state.loading,
            active: state.active,
            playing: state.active && !state.paused,
            elapsed: state.elapsed,
            position_ms: state.position_ms,
        }
    }
}

/// Which lists have answered since they were last requested.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Ready {
    albums: bool,
    artist_albums: bool,
    artists: bool,
    playlists: bool,
    songs: bool,
    search: bool,
}

impl Ready {
    /// A request failed: stop the spinners, the error is on screen instead.
    const SETTLED: Self = Self {
        albums: true,
        artist_albums: true,
        artists: true,
        playlists: true,
        songs: true,
        search: true,
    };
}

/// What a click on a track row asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowAction {
    None,
    Play,
    Heart,
    /// Open the action sheet (phone: "⋯" or a long press).
    Sheet,
    PlayNext,
    Enqueue,
    Remove,
}

/// What a click on a grid tile asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TileAction {
    None,
    Open,
    Play,
}

/// Which optional columns a track list shows next to number, title and duration.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Columns {
    artist: bool,
    album: bool,
}

impl Columns {
    const BOTH: Self = Self {
        artist: true,
        album: true,
    };
}

/// Left edge and width of each cell of a track row, in points from the row's left.
#[derive(Clone, Copy)]
struct Cells {
    title: (f32, f32),
    heart: (f32, f32),
    /// The "⋯" button that opens the action sheet, on a phone's width.
    more: Option<(f32, f32)>,
    artist: Option<(f32, f32)>,
    album: Option<(f32, f32)>,
    duration: (f32, f32),
}

/// Lay the cells of a track row out from right to left; the title takes what is left.
fn cells(width: f32, columns: Columns) -> Cells {
    // On a narrow (touch) width a "⋯" sits at the end, where hover menus cannot.
    let more = (width < NARROW).then(|| (width - MORE_WIDTH, MORE_WIDTH));
    let end_of_row = more.map_or(width - SPACE_M, |(x, _)| x);
    let duration = (end_of_row - DURATION_WIDTH, DURATION_WIDTH);
    let heart = (duration.0 - SPACE_S - HEART_WIDTH, HEART_WIDTH);
    let mut end = heart.0 - SPACE_M;
    let mut take = |cell_width: f32| {
        end -= cell_width;
        let cell = (end, cell_width);
        end -= SPACE_L;
        cell
    };
    let album = columns
        .album
        .then(|| take((width * 0.26).clamp(96.0, 280.0)));
    let artist = columns
        .artist
        .then(|| take((width * 0.22).clamp(88.0, 240.0)));
    Cells {
        title: (INDEX_WIDTH, (end - INDEX_WIDTH).max(0.0)),
        heart,
        more,
        artist,
        album,
        duration,
    }
}

/// Column captions above a track list.
fn song_header(ui: &mut egui::Ui, cells: &Cells) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), HEADER_ROW),
        egui::Sense::hover(),
    );
    let p = ui.painter();
    let cell = |(x, width): (f32, f32)| {
        egui::Rect::from_min_size(
            egui::pos2(rect.left() + x, rect.top()),
            egui::vec2(width, rect.height()),
        )
    };
    let caption = |text: &str, rect: egui::Rect, halign: egui::Align| {
        let galley = text_line(ui, &text.to_uppercase(), rect.width(), strong(TEXT_CAPTION - 0.5), text_faint(), halign);
        galley_in(p, rect, galley, text_faint());
    };
    caption("#", cell((0.0, INDEX_WIDTH - SPACE_M)), egui::Align::Max);
    caption(t(Key::Title), cell(cells.title), egui::Align::Min);
    for (column, label) in [(cells.artist, t(Key::Artist)), (cells.album, "Album")] {
        if let Some(column) = column {
            caption(label, cell(column), egui::Align::Min);
        }
    }
    paint_icon(
        p,
        Icon::Clock,
        cell(cells.duration).right_center() - egui::vec2(7.0, 0.0),
        16.0,
        TEXT_WEAK,
    );
    p.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        stroke(1.0, border()),
    );
}

/// The cover's colour washing down from the top of a detail view, over
/// `height` points of header, fading out below it.
fn header_glow(ui: &egui::Ui, tint: egui::Color32, height: f32) {
    let clip = ui.clip_rect();
    let top = ui.cursor().top() - SPACE_XL;
    let glow = egui::Rect::from_min_max(
        egui::pos2(clip.left(), top),
        egui::pos2(clip.right(), top + height + SPACE_XL * 3.0),
    );
    let strong_tint = tint.gamma_multiply(0.45);
    let mut mesh = egui::Mesh::default();
    for (corner, color) in [
        (glow.left_top(), strong_tint),
        (glow.right_top(), strong_tint),
        (glow.right_bottom(), egui::Color32::TRANSPARENT),
        (glow.left_bottom(), egui::Color32::TRANSPARENT),
    ] {
        mesh.colored_vertex(corner, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// One artist: avatar, name and album count; returns `true` when clicked.
fn artist_row(ui: &mut egui::Ui, artist: &Artist, width: f32, picture: Option<egui::TextureId>) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, ROW_HEIGHT + SPACE_M),
        egui::Sense::click(),
    );
    let hovered = response.hovered();
    let p = ui.painter();
    if hovered {
        p.rect_filled(rect, RADIUS_M, hover_fill());
    }
    let center = rect.left_center() + egui::vec2(SPACE_S + 20.0, 0.0);
    match picture {
        Some(texture) => paint_round_picture(ui, texture, center, 20.0),
        None => paint_avatar(p, center, 20.0, &artist.name),
    }
    // Name over album count, beside the avatar.
    let left = rect.left() + SPACE_S + 40.0 + SPACE_M;
    let width = rect.right() - SPACE_M - left;
    let name = text_line(ui, &artist.name, width, strong(TEXT_BODY - 0.5), TEXT, egui::Align::Min);
    let count = text_line(ui, &i18n::albums(artist.album_count), width, font(TEXT_SMALL), TEXT_WEAK, egui::Align::Min);
    let top = rect.center().y - (name.size().y + 2.0 + count.size().y) / 2.0;
    let name_height = name.size().y;
    p.galley(egui::pos2(left, top), name, TEXT);
    p.galley(egui::pos2(left, top + name_height + 2.0), count, TEXT_WEAK);
    response.clicked()
}

/// A floating panel at `anchor` (below it, or above with `above`), the
/// app's one look for menus. Returns `true` when it should close: Escape, or
/// a tap anywhere outside it, which does nothing else.
fn popover(ctx: &egui::Context, id: &str, anchor: egui::Rect, above: bool, width: f32, add: impl FnOnce(&mut egui::Ui)) -> bool {
    let (pivot, at) = if above {
        (egui::Align2::RIGHT_BOTTOM, anchor.right_top() - egui::vec2(0.0, SPACE_S))
    } else {
        (egui::Align2::RIGHT_TOP, anchor.right_bottom() + egui::vec2(0.0, SPACE_S))
    };
    // Never wider than the screen, with a margin on each side.
    let width = width.min(ctx.screen_rect().width() - 2.0 * (SPACE_M + 16.0));
    // An invisible layer over the page catches the tap that closes the menu,
    // so it only closes it and does not also open what lies under it.
    let shade = egui::Area::new(egui::Id::new(("popover-shade", id)))
        .order(egui::Order::Middle)
        .fixed_pos(egui::Pos2::ZERO)
        .show(ctx, |ui| {
            let screen = ctx.screen_rect();
            ui.allocate_rect(screen, egui::Sense::click_and_drag())
        })
        .inner;
    let tapped_outside = shade.clicked() || shade.drag_started() || shade.secondary_clicked();
    let shown = egui::Area::new(egui::Id::new(("popover", id)))
        .order(egui::Order::Foreground)
        .pivot(pivot)
        .fixed_pos(at)
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame {
                fill: ELEVATED,
                stroke: stroke(1.0, border()),
                corner_radius: RADIUS_XL,
                inner_margin: egui::Margin::same(16),
                shadow: egui::Shadow { offset: [0, 12], blur: 32, spread: 0, color: egui::Color32::from_black_alpha(120) },
                ..Default::default()
            }
            .show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 6.0;
                add(ui);
            });
        });
    let _ = shown;
    tapped_outside || ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// Text input of the login form; returns `true` when Enter was pressed in it.
/// On the iPhone a native text field takes over while it is edited.
fn login_input(ui: &mut egui::Ui, value: &mut String, secret: bool, hint: &str) -> bool {
    let width = ui.available_width();
    let id = ui.next_auto_id();
    #[cfg(target_os = "ios")]
    let native = native_text::editing(id);
    #[cfg(not(target_os = "ios"))]
    let native = false;
    let mut blank = String::new();
    let shown_hint = if native && !value.is_empty() { "" } else { hint };
    let edit = egui::TextEdit::singleline(if native { &mut blank } else { &mut *value })
        .id(id)
        .password(secret)
        // Faint, so an example never passes for something already filled in.
        .hint_text(egui::RichText::new(shown_hint).color(TEXT_WEAK.gamma_multiply(0.45)))
        .desired_width(width)
        .min_size(egui::vec2(width, CONTROL))
        .margin(egui::Margin::symmetric(SPACE_M as i8, 9))
        .interactive(!cfg!(target_os = "ios"));
    let response = ui.add(edit);
    #[cfg(target_os = "ios")]
    {
        let tapped = ui.interact(response.rect, id.with("tap"), egui::Sense::click()).clicked();
        let kind = if secret {
            native_text::Kind::Password
        } else if hint.starts_with("http") {
            native_text::Kind::Url
        } else if hint == t(Key::UserHint) {
            native_text::Kind::Username
        } else {
            native_text::Kind::Plain
        };
        let rect = response.rect.shrink2(egui::vec2(SPACE_M, 0.0));
        return native_text::edit(ui.ctx(), id, rect, value, kind, tapped).submitted;
    }
    #[cfg(not(target_os = "ios"))]
    {
        tv::take_typed(ui, id, value, secret);
        let submitted = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        paste_offer(ui, &response, value);
        submitted
    }
}

/// Android: egui's text fields have no paste menu there, so the field last
/// tapped gets an t(Key::Paste) link under it that inserts the system clipboard.
/// It stays after the field loses focus, because tapping it takes the focus.
#[cfg(target_os = "android")]
fn paste_offer(ui: &mut egui::Ui, field: &egui::Response, value: &mut String) {
    // A TV has no clipboard to speak of, and a link that comes and goes with
    // the focus would shift the form under the D-pad.
    if tv::ON.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let key = egui::Id::new("klang-paste-target");
    if field.has_focus() {
        ui.ctx().data_mut(|d| d.insert_temp(key, field.id));
    }
    if ui.ctx().data(|d| d.get_temp::<egui::Id>(key)) != Some(field.id) {
        return;
    }
    if quiet_link(ui, t(Key::Paste)).clicked() {
        if let Some(text) = system_clipboard() {
            value.push_str(text.trim());
        }
        field.request_focus();
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn paste_offer(_ui: &mut egui::Ui, _field: &egui::Response, _value: &mut String) {}

/// Run `work` with the JNI environment and the activity (NativeActivity's),
/// e.g. to ask a system service; a Java exception comes back as `None`.
#[cfg(target_os = "android")]
fn with_activity<T>(
    work: impl FnOnce(&mut jni::JNIEnv, &jni::objects::JObject) -> jni::errors::Result<T>,
) -> Option<T> {
    use jni::objects::JObject;
    let app = ANDROID_APP.get()?;
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut _) }.ok()?;
    // Permanently: a guard would detach the app's own thread when dropped.
    let mut env = vm.attach_current_thread_permanently().ok()?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
    let result = work(&mut env, &activity);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    // The activity reference belongs to NativeActivity: never delete it.
    std::mem::forget(activity);
    result.ok()
}

/// Put `text` on the system clipboard (egui's own reaches no clipboard on the iPhone).
fn copy_text(ctx: &egui::Context, text: String) {
    #[cfg(target_os = "ios")]
    {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        let _ = ctx;
        let c = std::ffi::CString::new(text.replace('\0', "")).unwrap_or_default();
        unsafe {
            let board: *mut AnyObject = msg_send![class!(UIPasteboard), generalPasteboard];
            if board.is_null() {
                return;
            }
            let string: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()];
            let _: () = msg_send![board, setString: string];
        }
    }
    #[cfg(not(target_os = "ios"))]
    ctx.copy_text(text);
}

/// The text on the system clipboard, if there is any (ClipboardManager over JNI).
#[cfg(target_os = "android")]
fn system_clipboard() -> Option<String> {
    use jni::objects::JString;
    with_activity(|env, activity| -> jni::errors::Result<Option<String>> {
        let service = env.new_string("clipboard")?;
        let manager = env
            .call_method(activity, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[(&service).into()])?
            .l()?;
        let clip = env.call_method(&manager, "getPrimaryClip", "()Landroid/content/ClipData;", &[])?.l()?;
        if clip.is_null() {
            return Ok(None);
        }
        let item = env
            .call_method(&clip, "getItemAt", "(I)Landroid/content/ClipData$Item;", &[0.into()])?
            .l()?;
        let chars = env
            .call_method(&item, "coerceToText", "(Landroid/content/Context;)Ljava/lang/CharSequence;", &[activity.into()])?
            .l()?;
        if chars.is_null() {
            return Ok(None);
        }
        let string = JString::from(env.call_method(&chars, "toString", "()Ljava/lang/String;", &[])?.l()?);
        let text: String = env.get_string(&string)?.into();
        Ok(Some(text))
    })
    .flatten()
}

/// Header rows (name and value, a × to remove, t(Key::AddHeader)), for
/// the gate in front of a server. `offer_row` puts an empty row up when there
/// is none. Returns `true` when Enter was pressed in a field.
fn header_editor(ui: &mut egui::Ui, headers: &mut Vec<Header>, caption: &str, offer_row: bool) -> bool {
    let mut submit = false;
    if offer_row && headers.is_empty() {
        headers.push(Header::default());
    }
    ui.add(egui::Label::new(egui::RichText::new(caption).size(TEXT_SMALL).color(TEXT_WEAK)));
    let mut remove = None;
    let rows = headers.len();
    for (index, header) in headers.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_S;
            let full = ui.available_width() - CONTROL - SPACE_S * 2.0;
            let name_width = (full * 0.4).floor();
            ui.allocate_ui_with_layout(egui::vec2(name_width, CONTROL), egui::Layout::top_down(egui::Align::Min), |ui| {
                submit |= login_input(ui, &mut header.name, false, "X-Api-Key");
            });
            ui.allocate_ui_with_layout(egui::vec2(full - name_width, CONTROL), egui::Layout::top_down(egui::Align::Min), |ui| {
                submit |= login_input(ui, &mut header.value, true, t(Key::Value));
            });
            // The last empty row has nothing to remove.
            let removable = rows > 1 || !header.name.is_empty() || !header.value.is_empty();
            if removable && icon_button(ui, Icon::Close, t(Key::RemoveHeader)).clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        headers.remove(index);
    }
    if quiet_link(ui, t(Key::AddHeader)).clicked() {
        headers.push(Header::default());
    }
    submit
}

/// A caption over a full-width text field, one block of the login form.
fn login_field(ui: &mut egui::Ui, label: &str, value: &mut String, secret: bool, hint: &str) -> bool {
    ui.add(egui::Label::new(
        egui::RichText::new(label).size(TEXT_SMALL).color(TEXT_WEAK),
    ));
    let submitted = login_input(ui, value, secret, hint);
    ui.add_space(SPACE_S);
    submitted
}

struct App {
    settings: Settings,
    logged_in: bool,
    /// When to ask the server again after it could not be reached (egui time).
    reconnect_at: Option<f64>,
    /// How many tries in a row failed, for the back-off.
    reconnect_tries: u32,
    /// The login form was just sent: an unreachable server is an error to
    /// show there, not an outage to wait out.
    trying_new_login: bool,
    client: Option<Arc<Client>>,
    /// The optional extensions beside the server, as probed after the login.
    extensions: Extensions,
    /// Songs on the device.
    offline: Arc<offline::Offline>,
    /// The ids last handed to the player as "what comes next".
    upcoming_sent: String,
    /// Where and when the finger went down, for swipes.
    swipe: Option<(egui::Pos2, f64)>,
    swipe_last: Option<egui::Pos2>,
    /// The mini player and the big cover, as drawn last frame: they take swipes.
    mini_rect: Option<egui::Rect>,
    cover_rect: Option<egui::Rect>,
    /// The words of the song with this id, once asked for.
    lyrics: Option<(String, Option<Lyrics>)>,
    /// The timed line shown last, to scroll only when it changes.
    lyric_line: Option<usize>,
    view: View,
    artists: Vec<Artist>,
    albums: Vec<Album>,
    artist_albums: Vec<Album>,
    /// t(Key::Popular) on the artist page.
    artist_top: Vec<Song>,
    /// The top songs above are known (from the disk cache or the server), so
    /// the page shows them and not placeholder rows.
    artist_top_ready: bool,
    /// Height of the page under the top bar, for views that fit it (the phone's player).
    page_height: f32,
    album: Option<Album>,
    songs: Vec<Song>,
    playlists: Vec<Playlist>,
    search: String,
    search_hit: SearchHit,
    now_playing: Option<Song>,
    /// Song downloads, running or done, oldest first, at most `STREAM_CACHE`.
    streams: Vec<(String, Arc<Download>)>,
    /// Places played from lately, newest first, as the server keeps them.
    recent: Vec<Recent>,
    /// The catalogue's answer to the current search.
    catalogue: Option<CatalogueHit>,
    /// Wishes sent from this window, by `wish_key`; when they were last checked;
    /// when the search should run again because something arrived.
    wishes: HashMap<String, Request>,
    wishes_checked: f64,
    refresh_search_at: Option<f64>,
    catalogue_artist: Option<CatalogueArtistPage>,
    catalogue_album: Option<CatalogueAlbumPage>,
    /// Library songs of the catalogue page's artist, by wish key.
    catalogue_library: HashMap<String, Song>,
    /// Songs of catalogue albums as (artist, title), by album id, to tell an
    /// album the server has song by song (in playlists) from a missing one.
    catalogue_tracklists: HashMap<u64, Vec<(String, String)>>,
    podcast_hits: Vec<api::Podcast>,
    podcast_page: Option<api::PodcastPage>,
    podcast_songs: Vec<Song>,
    /// Subscribed podcasts, shown with the playlists.
    podcasts: Vec<api::Podcast>,
    podcast_checked: f64,
    /// The wish key of a song to play as soon as it is on the server.
    play_on_arrival: Option<String>,
    /// The action sheet on a phone: for this song, and whether it sits in the queue.
    sheet: Option<(Song, bool)>,
    /// The settings popup is open.
    settings_open: bool,
    /// The search field takes the keyboard on the next frame (the phone's search tab).
    focus_search: bool,
    /// The speaker picker is open; the speakers it found; where music plays now.
    speakers_open: bool,
    speakers: Option<Result<Vec<Speaker>, String>>,
    casting: Option<Speaker>,
    /// The desktop player bar, for the speaker band above it.
    player_rect: Option<egui::Rect>,
    /// The Echo was paused from here (the play button shows Play then).
    echo_paused: bool,
    /// The speaker's last report (song id, ms in) and when it came; when to ask next.
    echo_now: Option<(String, u64, f64)>,
    echo_poll_at: f64,
    /// When the music was sent to the speaker: it takes a few seconds to start.
    cast_at: f64,
    /// Status questions in a row that got no answer; at `GIVE_UP_AFTER` this
    /// device stops waiting for the speaker.
    echo_failures: u32,
    /// The speaker the music was taken back from ("this phone"): not followed
    /// again while it plays on, only once it was quiet or is chosen again.
    echo_released: Option<String>,
    /// Where a song taken back from a speaker goes on here (song id, seconds).
    start_at: Option<(String, u64)>,
    /// What was just picked or skipped to on the speaker, shown (loading)
    /// until it plays there.
    echo_wanted: Option<Wanted>,
    /// The first song sent to the speaker: "previous" there starts it over.
    echo_first: Option<String>,
    /// Until then the speaker's reports may be from before a pick, pause or
    /// play from here, and do not undo what this device shows.
    echo_settle_until: f64,
    /// A short confirmation in the top bar, e.g. "Als Nächstes: …", and when it appeared.
    notice: Option<String>,
    notice_at: Option<f64>,
    /// When the search text last changed, while a search for it is still due.
    typed_at: Option<f64>,
    /// The song the server was told is playing, and the one counted as heard.
    announced: Option<String>,
    scrobbled: Option<String>,
    /// Songs hearted on the server, by id.
    hearts: HashSet<String>,
    /// Play the queue in a shuffled order.
    shuffle: bool,
    /// The queue in its original order, to return to when shuffle goes off.
    queue_source: Vec<Song>,
    /// Loudness 0..1, and whether it is muted.
    volume: f32,
    muted: bool,
    /// Views to go back to, the latest last.
    back: Vec<View>,
    /// Views left by going back, for going forward again.
    forward: Vec<View>,
    /// The list the current track was started from; next and previous walk it.
    queue: Vec<Song>,
    textures: Covers,
    /// The average colour of each loaded cover, for the glow behind a detail header.
    tints: HashMap<String, egui::Color32>,
    pending_covers: HashSet<String>,
    /// Covers the server could not deliver; they keep a still placeholder.
    failed_covers: HashSet<String>,
    /// Covers to ask for again from then on (the server was busy).
    cover_retry_at: HashMap<String, f64>,
    /// Covers are fetched a few at a time (see `CoverQueue`).
    cover_queue: Arc<CoverQueue>,
    /// The query the catalogue and podcasts were last searched for: typing
    /// searches only the library, Return everything.
    searched: String,
    /// The artist (id) whose songs are being gathered to play shuffled.
    artist_shuffle: Option<String>,
    /// The song whose stalled download was already reported.
    stall_told: Option<String>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    player: Player,
    loading: usize,
    status: Option<String>,
    login_error: Option<String>,
    /// The optional gateway fields of the login form are unfolded.
    show_gateway: bool,
    /// The account's tokens when signed in with the server's account (the
    /// settings' `account` lives here while the app runs, refreshed tokens included).
    session: Arc<auth::Session>,
    /// Whether the server at this address offers account login, as last asked.
    sso: Option<(String, Option<auth::Sso>)>,
    /// The address last asked about, and the one in the field and since when
    /// (it is asked about once typing paused).
    sso_asked: String,
    sso_typed: (String, f64),
    /// A sign-in in the browser is under way; its outcome arrives here.
    signing_in: Option<Receiver<Result<auth::SignedIn, auth::Failure>>>,
    /// The Navidrome password form is unfolded under the account button.
    show_password_form: bool,
    ready: Ready,
    /// The stream of the chosen song has not arrived yet.
    stream_pending: bool,
    /// Album whose first track starts as soon as its track list arrives.
    autoplay: Option<String>,
    /// The player's state at the start of this frame.
    playback: Playback,
    /// TV mode (Android TV, Fire TV, or `KLANG_TV=1`): the remote's focus.
    tv: Option<tv::Tv>,
}

/// Where settings live when the platform hands us a directory (Android's
/// app-internal storage); elsewhere the usual config directory.
static DATA_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Where songs kept on the device live, per server. Application Support on
/// iOS (kept, never cleared by the system), the app's own storage on Android.
fn offline_dir(server: &str) -> PathBuf {
    let base = DATA_DIR.get().cloned().or_else(dirs::data_dir).unwrap_or_else(|| PathBuf::from("."));
    let name = format!("{:x}", md5::compute(server.trim().trim_end_matches('/')));
    base.join("klang").join("offline").join(&name[..12])
}

/// Where a picture (cover, artist photo) is kept on disk, per server.
fn picture_cache_path(server: &str, key: &str) -> PathBuf {
    let base = DATA_DIR
        .get()
        .map(|dir| dir.join("cache"))
        .or_else(dirs::cache_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let name = format!("{:x}", md5::compute(format!("{server}\n{key}")));
    base.join("klang").join("pictures").join(&name[..2]).join(name)
}

/// An artist's top songs as last seen, per server: the artist page shows them
/// at once instead of waiting for the server (Last.fm or Deezer behind it).
fn top_songs_path(server: &str, artist: &str) -> PathBuf {
    picture_cache_path(server, &format!("top:{}", artist.to_lowercase()))
}

/// None when never seen; an empty list is a known "has none".
fn read_top_songs(server: &str, artist: &str) -> Option<Vec<Song>> {
    std::fs::read(top_songs_path(server, artist)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn write_top_songs(server: &str, artist: &str, songs: &[Song]) {
    let path = top_songs_path(server, artist);
    if let (Some(dir), Ok(bytes)) = (path.parent(), serde_json::to_vec(songs)) {
        let _ = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, bytes));
    }
}

/// Grey rows the size of track rows, gently pulsing, while a list loads.
fn skeleton_songs(ui: &mut egui::Ui, count: usize, columns: Columns) {
    let columns = if ui.available_width() < NARROW { Columns { artist: false, album: false } } else { columns };
    let cells = cells(ui.available_width(), columns);
    // A phone's list needs no column captions: title and length speak for themselves.
    if cells.more.is_none() {
        song_header(ui, &cells);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let touch = cells.more.is_some();
    let time = ui.input(|input| input.time);
    let pulse = 0.55 + 0.45 * ((time * 2.4).sin() as f32 * 0.5 + 0.5);
    let fill = SURFACE.gamma_multiply(pulse);
    for index in 0..count {
        let height = if touch { ROW_HEIGHT_TOUCH } else { ROW_HEIGHT };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
        let p = ui.painter();
        let bar = |x: f32, width: f32, y: f32, h: f32| {
            egui::Rect::from_min_size(egui::pos2(rect.left() + x, rect.center().y + y - h / 2.0), egui::vec2(width.max(0.0), h))
        };
        let round = egui::CornerRadius::same(4);
        // Titles of different lengths read as a list, not a wall.
        let share = [0.62, 0.44, 0.71, 0.5, 0.58][index % 5];
        let (x, width) = cells.title;
        if touch {
            p.rect_filled(bar(x, width * share, -8.0, 11.0), round, fill);
            p.rect_filled(bar(x, width * share * 0.6, 9.0, 9.0), round, fill.gamma_multiply(0.7));
        } else {
            p.rect_filled(bar(x, width * share, 0.0, 11.0), round, fill);
        }
        if let Some((x, width)) = cells.album {
            p.rect_filled(bar(x, width * 0.55, 0.0, 9.0), round, fill.gamma_multiply(0.7));
        }
        let (x, width) = cells.duration;
        p.rect_filled(bar(x + width - 30.0, 30.0, 0.0, 9.0), round, fill.gamma_multiply(0.7));
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
}

fn settings_path() -> PathBuf {
    let base = DATA_DIR
        .get()
        .cloned()
        .or_else(dirs::config_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("klang").join("settings.json")
}

/// One writer of settings.json at a time: the app, or a thread that just
/// refreshed the account's tokens.
static SETTINGS_FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Write settings.json beside, then rename: a crash mid-write never leaves a
/// broken file that would forget the login. Hold `SETTINGS_FILE`.
fn write_settings_file(raw: &str) {
    let path = settings_path();
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(PathBuf::from(".").as_path()));
    let partial = path.with_extension("json.partial");
    if std::fs::write(&partial, raw).is_ok() {
        let _ = std::fs::rename(&partial, &path);
    }
}

/// The account's tokens changed on a request thread (a refresh rotated the
/// refresh token, or the server refused it): into settings.json at once, the
/// rest of the file as the app last wrote it. Otherwise the next start would
/// hold a dead refresh token.
fn persist_account(account: Option<&auth::Account>) {
    let _file = SETTINGS_FILE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(mut value) = std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
    else {
        return;
    };
    let Some(fields) = value.as_object_mut() else { return };
    match account.and_then(|account| serde_json::to_value(account).ok()) {
        Some(account) => fields.insert("account".into(), account),
        None => fields.remove("account"),
    };
    if let Ok(raw) = serde_json::to_string_pretty(&value) {
        write_settings_file(&raw);
    }
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // The audio session is taken only when music plays (see player.rs):
        // taken at launch, it stopped other apps' audio and kept klang awake.
        #[cfg(target_os = "ios")]
        attach_to_scene(cc);
        install_style(&cc.egui_ctx);
        let settings: Settings = std::fs::read_to_string(settings_path())
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_else(|| Settings { downloads: true, ..Settings::default() });
        let mut settings = settings;
        settings.migrate();
        i18n::set(settings.language.lang());
        if let Some(path) = diag::default_path(DATA_DIR.get().cloned()) {
            diag::open(path);
        }
        diag::note(format!("klang {} starts", env!("CARGO_PKG_VERSION")));
        let (tx, rx) = channel();
        let gateway = settings.has_gate();
        // Refreshed tokens go to disk from whichever thread refreshed them.
        let session = Arc::new(auth::Session::new(settings.account.take()).persisting(persist_account));
        let mut app = Self {
            session,
            sso: None,
            sso_asked: String::new(),
            sso_typed: (String::new(), 0.0),
            signing_in: None,
            show_password_form: false,
            logged_in: !settings.base.is_empty(),
            reconnect_at: None,
            reconnect_tries: 0,
            trying_new_login: false,
            offline: {
                let offline = offline::Offline::open(offline_dir(&settings.base));
                let ctx = cc.egui_ctx.clone();
                offline.on_change(move || ctx.request_repaint());
                offline
            },
            upcoming_sent: String::new(),
            swipe: None,
            swipe_last: None,
            mini_rect: None,
            cover_rect: None,
            lyrics: None,
            lyric_line: None,
            settings,
            client: None,
            extensions: Extensions::default(),
            view: View::Albums,
            artists: Vec::new(),
            albums: Vec::new(),
            artist_albums: Vec::new(),
            artist_top: Vec::new(),
            artist_top_ready: false,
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
            volume: 1.0,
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
            show_gateway: gateway,
            ready: Ready::default(),
            stream_pending: false,
            autoplay: None,
            playback: Playback::default(),
            tv: tv::detect().then(tv::Tv::default),
        };
        tv::ON.store(app.tv.is_some(), std::sync::atomic::Ordering::Relaxed);
        if app.logged_in {
            app.connect(&cc.egui_ctx);
        }
        app
    }

    fn save_settings(&self) {
        let _file = SETTINGS_FILE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // The account as it is now: a refresh may have rotated its tokens.
        let settings = Settings { account: self.session.account(), ..self.settings.clone() };
        if let Ok(raw) = serde_json::to_string_pretty(&settings) {
            write_settings_file(&raw);
        }
    }

    fn connect(&mut self, ctx: &egui::Context) {
        // With an account the server knows who this is: no password to ask for.
        let account = self.session.active();
        let missing: Vec<&str> = [
            (self.settings.base.trim().is_empty(), "Server"),
            (!account && self.settings.user.trim().is_empty(), t(Key::User)),
            (!account && self.settings.password.is_empty(), t(Key::Password)),
        ]
        .into_iter()
        .filter_map(|(empty, name)| empty.then_some(name))
        .collect();
        if !missing.is_empty() {
            self.logged_in = false;
            self.login_error = Some(i18n::please_fill(&missing.join(", ")));
            return;
        }
        self.save_settings();
        match Client::with_session(self.settings.clone(), self.session.clone()) {
            Ok(client) => {
                self.client = Some(Arc::new(client));
                self.setup_player(ctx);
                self.login_error = None;
                // Prove the credentials work instead of failing later on an
                // empty library, and show which server answered.
                self.spawn(ctx, |client| match client.ping() {
                    Ok(version) => Msg::Version(version),
                    Err(error) => Msg::LoginFailed(error),
                });
                // Speakers and wishes only show when the server has them.
                self.spawn(ctx, |client| Msg::Extensions(client.extensions()));
                if self.reconnect_tries == 0 {
                    self.refresh(ctx);
                }
            }
            Err(error) => {
                self.client = None;
                self.login_error = Some(error);
            }
        }
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        self.load_favorites(ctx);
        self.spawn(ctx, |client| Msg::History(client.history().unwrap_or_default()));
        self.load_albums(ctx, "alphabeticalByName");
        self.load_artists(ctx);
        self.load_playlists(ctx);
    }

    fn spawn<F>(&mut self, ctx: &egui::Context, work: F)
    where
        F: FnOnce(Arc<Client>) -> Msg + Send + 'static,
    {
        let Some(client) = self.client.clone() else { return };
        let tx = self.tx.clone();
        self.loading += 1;
        ctx.request_repaint();
        std::thread::spawn(move || {
            let message = work(client);
            let _ = tx.send(message);
        });
    }

    /// Work on a thread that needs no client yet (the login form's questions).
    fn spawn_free(&mut self, ctx: &egui::Context, work: impl FnOnce() -> Msg + Send + 'static) {
        let tx = self.tx.clone();
        self.loading += 1;
        ctx.request_repaint();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
    }

    fn load_albums(&mut self, ctx: &egui::Context, kind: &str) {
        self.ready.albums = false;
        let kind = kind.to_string();
        self.spawn(ctx, move |client| match client.album_list(&kind, 500) {
            Ok(albums) => Msg::Albums(albums),
            Err(error) => Msg::Error(error),
        });
    }

    fn load_artists(&mut self, ctx: &egui::Context) {
        self.ready.artists = false;
        self.spawn(ctx, move |client| match client.artists() {
            Ok(artists) => Msg::Artists(artists),
            Err(error) => Msg::Error(error),
        });
    }

    fn load_playlists(&mut self, ctx: &egui::Context) {
        self.ready.playlists = false;
        self.spawn(ctx, move |client| match client.playlists() {
            Ok(playlists) => Msg::Playlists(playlists),
            Err(error) => Msg::Error(error),
        });
    }

    /// Go to `view`, remembering where we came from.
    fn navigate(&mut self, ctx: &egui::Context, view: View) {
        if self.view_key_of(&view) == self.view_key() {
            return;
        }
        let from = std::mem::replace(&mut self.view, View::Albums);
        self.back.push(from);
        self.forward.clear();
        self.enter(ctx, view);
    }

    /// One step back (`step` < 0) or forward through the views visited.
    fn travel(&mut self, ctx: &egui::Context, step: isize) {
        let (from, to) = if step < 0 {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
        if let Some(view) = from.pop() {
            to.push(self.view.clone());
            self.enter(ctx, view);
        }
    }

    /// Show `view` and load what it needs.
    fn enter(&mut self, ctx: &egui::Context, view: View) {
        self.autoplay = None;
        match &view {
            View::Album { id } => {
                let known = self.album.clone().filter(|album| album.id == *id);
                self.load_album(ctx, id, known);
            }
            View::Playlist { id, .. } => self.load_playlist(ctx, id),
            View::ArtistAlbums { id, name } => self.load_artist(ctx, id, name),
            View::Favorites => {
                self.songs.clear();
                self.ready.songs = false;
                self.load_favorites(ctx);
            }
            View::CatalogueArtist { id, name } => {
                if self.catalogue_artist.as_ref().map(|page| page.id) != Some(*id) {
                    self.catalogue_artist = None;
                    let id = *id;
                    self.spawn(ctx, move |client| Msg::CatalogueArtistPage(id, client.catalogue_artist(id)));
                }
                self.load_library_of(ctx, name);
            }
            View::Podcast { feed, .. } => {
                if self.podcast_page.as_ref().map(|page| &page.podcast.feed) != Some(feed) {
                    self.podcast_page = None;
                    self.podcast_songs.clear();
                }
                self.load_podcast(ctx, feed);
            }
            View::Playlists if self.extensions.requests => {
                self.spawn(ctx, |client| Msg::Podcasts(client.podcasts().unwrap_or_default()));
            }
            View::CatalogueAlbum { id, .. } => {
                if self.catalogue_album.as_ref().map(|page| page.album.id) != Some(*id) {
                    self.catalogue_album = None;
                    let id = *id;
                    self.spawn(ctx, move |client| Msg::CatalogueAlbumPage(id, client.catalogue_album(id)));
                }
            }
            _ => {}
        }
        self.view = view;
    }

    fn open_album(&mut self, ctx: &egui::Context, album: &Album, autoplay: bool) {
        self.album = Some(album.clone());
        self.navigate(ctx, View::Album { id: album.id.clone() });
        self.autoplay = autoplay.then(|| album.id.clone());
        if autoplay && self.ready.songs && self.album.as_ref().is_some_and(|known| known.id == album.id) && !self.songs.is_empty() {
            // Same album already open: start right away.
            let songs = self.songs.clone();
            self.autoplay = None;
            self.play_from(ctx, &songs, 0);
        }
    }

    fn load_album(&mut self, ctx: &egui::Context, id: &str, known: Option<Album>) {
        self.album = known;
        self.songs.clear();
        self.ready.songs = false;
        let id = id.to_owned();
        self.spawn(ctx, move |client| match client.album(&id) {
            Ok((album, songs)) => Msg::AlbumTracks(Box::new(album), songs),
            Err(error) => Msg::Error(error),
        });
    }

    fn open_playlist(&mut self, ctx: &egui::Context, playlist: &Playlist) {
        self.navigate(
            ctx,
            View::Playlist {
                id: playlist.id.clone(),
                name: playlist.name.clone(),
            },
        );
    }

    fn load_playlist(&mut self, ctx: &egui::Context, id: &str) {
        self.songs.clear();
        self.ready.songs = false;
        let id = id.to_owned();
        self.spawn(ctx, move |client| match client.playlist_songs(&id) {
            Ok(songs) => Msg::PlaylistTracks(songs),
            Err(error) => Msg::Error(error),
        });
    }

    fn load_favorites(&mut self, ctx: &egui::Context) {
        self.spawn(ctx, |client| match client.starred_songs() {
            Ok(songs) => Msg::Favorites(songs),
            Err(error) => Msg::Error(error),
        });
    }

    /// Take the server's word on which of `songs` are hearted.
    fn learn_hearts(&mut self, songs: &[Song]) {
        for song in songs {
            if song.starred {
                self.hearts.insert(song.id.clone());
            } else {
                self.hearts.remove(&song.id);
            }
        }
    }

    /// Heart or un-heart a song: shown at once, saved on the server, undone if that fails.
    fn toggle_heart(&mut self, ctx: &egui::Context, song_id: &str) {
        let wanted = !self.hearts.contains(song_id);
        if wanted {
            self.hearts.insert(song_id.to_owned());
        } else {
            self.hearts.remove(song_id);
        }
        let id = song_id.to_owned();
        self.spawn(ctx, move |client| match client.set_starred(&id, wanted) {
            Ok(()) => Msg::HeartSaved,
            Err(error) => Msg::HeartFailed(id, wanted, error),
        });
    }

    fn open_artist(&mut self, ctx: &egui::Context, artist: &Artist) {
        self.navigate(
            ctx,
            View::ArtistAlbums {
                id: artist.id.clone(),
                name: artist.name.clone(),
            },
        );
    }

    /// The page of a song's artist: by id when the server gave one, else
    /// found by name among the artists.
    fn open_artist_of(&mut self, ctx: &egui::Context, song: &Song) {
        let name = api::credited(&song.artist).first().map(|name| name.to_string()).unwrap_or_else(|| song.artist.clone());
        let id = if song.artist_id.is_empty() {
            self.artists.iter().find(|artist| artist.name.eq_ignore_ascii_case(&name)).map(|artist| artist.id.clone()).unwrap_or_default()
        } else {
            song.artist_id.clone()
        };
        if id.is_empty() {
            self.search = name;
            self.navigate(ctx, View::Search);
            self.run_search(ctx);
            return;
        }
        self.navigate(ctx, View::ArtistAlbums { id, name: song.artist.clone() });
    }

    fn load_artist(&mut self, ctx: &egui::Context, id: &str, name: &str) {
        self.artist_albums.clear();
        // Last time's top songs show at once; the server's answer replaces them.
        let cached = read_top_songs(&self.settings.base, name);
        self.artist_top_ready = cached.is_some();
        self.artist_top = cached.unwrap_or_default();
        self.ready.artist_albums = false;
        let id = id.to_owned();
        self.spawn(ctx, move |client| match client.artist_albums(&id) {
            Ok(albums) => Msg::ArtistAlbums(albums),
            Err(error) => Msg::Error(error),
        });
        // What the catalogue has of them beyond the library, for t(Key::MoreInCatalogue).
        if self.settings.downloads {
            let wanted = name.to_owned();
            self.spawn(ctx, move |client| {
                Msg::ArtistCatalogue(wanted.clone(), client.catalogue_artist_by_name(&wanted).ok().flatten())
            });
            self.load_library_of(ctx, name);
        }
        // Top songs are a nice-to-have: a failure just leaves the section out.
        let name = name.to_owned();
        self.spawn(ctx, move |client| {
            Msg::ArtistTop(name.clone(), client.top_songs(&name, TOP_QUEUE).unwrap_or_default())
        });
    }

    /// The search asked for (Return, the keyboard's "Suchen", a tap): opens
    /// the results and looks in the library, the catalogue and the podcasts.
    fn run_search(&mut self, ctx: &egui::Context) {
        let query = self.search.trim().to_string();
        if query.is_empty() {
            return;
        }
        // While typing, the last results stay up until the new ones arrive.
        if !matches!(self.view, View::Search) {
            self.search_hit = SearchHit::default();
        }
        self.navigate(ctx, View::Search);
        self.ready.search = false;
        self.searched = query.clone();
        let catalogue_query = query.clone();
        if self.extensions.requests {
            let wanted = query.clone();
            self.spawn(ctx, move |client| Msg::PodcastHits(wanted.clone(), client.podcast_search(&wanted).unwrap_or_default()));
            // Which podcasts are subscribed: those keep their place among the results.
            self.spawn(ctx, |client| Msg::Podcasts(client.podcasts().unwrap_or_default()));
        } else {
            self.podcast_hits.clear();
        }
        self.spawn(ctx, move |client| match client.search(&query) {
            Ok(hit) => Msg::Search(query, hit),
            Err(error) => Msg::Error(error),
        });
        // The catalogue is extra: without an answer the section just stays away.
        if !self.settings.downloads {
            return;
        }
        self.spawn(ctx, move |client| {
            Msg::Catalogue(catalogue_query.clone(), client.catalogue_search(&catalogue_query).unwrap_or_default())
        });
    }

    /// Search as you type: only the library, and only on the search page,
    /// in place. Typing never leaves the page, and it asks nothing of the
    /// catalogue or the podcasts: that waits for Return. On the iPhone a
    /// pause of a third of a second used to open the results with all of
    /// that, mid-word, from whatever page the field was tapped on.
    fn search_library(&mut self, ctx: &egui::Context) {
        let query = self.search.trim().to_string();
        if query.chars().count() < 2 || !matches!(self.view, View::Search) {
            return;
        }
        self.ready.search = false;
        self.spawn(ctx, move |client| match client.search(&query) {
            Ok(hit) => Msg::Search(query, hit),
            Err(error) => Msg::Error(error),
        });
    }

    /// A pause after typing searches the library, on the search page only.
    fn after_typing(&mut self, ctx: &egui::Context) {
        let Some(typed) = self.typed_at else { return };
        let now = ctx.input(|i| i.time);
        if now - typed >= TYPING_PAUSE {
            self.typed_at = None;
            self.search_library(ctx);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(TYPING_PAUSE - (now - typed)));
        }
    }

    /// Play `songs[index]` and keep `songs` as the queue around it.
    /// With shuffle on, the chosen track starts and the rest follow in random order.
    fn play_from(&mut self, ctx: &egui::Context, songs: &[Song], index: usize) {
        self.remember_place(ctx);
        if let Some(song) = songs.get(index).cloned() {
            self.queue_source = songs.to_vec();
            self.queue = if self.shuffle {
                shuffled_after(&song, songs)
            } else {
                songs.to_vec()
            };
            self.play(ctx, &song);
        }
    }

    /// Put `song` right after the one playing; with nothing playing, play it.
    fn play_next(&mut self, ctx: &egui::Context, song: &Song) {
        match self.queue_position() {
            Some(position) => {
                self.queue.insert(position + 1, song.clone());
                self.queue_source.push(song.clone());
                self.notice = Some(i18n::up_next(&song.title));
            }
            None => self.play_from(ctx, std::slice::from_ref(song), 0),
        }
    }

    /// Add `song` to the end of the queue; with nothing playing, play it.
    fn enqueue(&mut self, ctx: &egui::Context, song: &Song) {
        if self.queue_position().is_some() {
            self.queue.push(song.clone());
            self.queue_source.push(song.clone());
            self.notice = Some(i18n::queued(&song.title));
        } else {
            self.play_from(ctx, std::slice::from_ref(song), 0);
        }
    }

    /// The queue: what plays now, then everything after it, each row a jump.
    fn queue_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let upcoming: Vec<Song> = match self.queue_position() {
            Some(position) => self.queue[position + 1..].to_vec(),
            None => Vec::new(),
        };
        view_heading(ui, t(Key::Queue), (!upcoming.is_empty()).then(|| upcoming.len().to_string()));
        let Some(now) = self.now_playing.clone() else {
            empty_state(
                ui,
                Icon::Queue,
                t(Key::QueueEmpty),
                t(Key::QueueEmptyHint),
            );
            return;
        };
        let columns = if ui.available_width() < NARROW { Columns { artist: false, album: false } } else { Columns::BOTH };
        let cells = cells(ui.available_width(), columns);
        section_heading(ui, t(Key::NowPlaying));
        // A phone's list needs no column captions: title and length speak for themselves.
        if cells.more.is_none() {
            song_header(ui, &cells);
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        match self.song_row(ui, &now, &cells, true, 0) {
            RowAction::Heart => self.toggle_heart(ctx, &now.id),
            RowAction::Sheet => self.sheet = Some((now.clone(), false)),
            _ => {}
        }
        ui.add_space(SPACE_XL);
        ui.horizontal(|ui| {
            section_heading(ui, t(Key::UpNext));
            if self.shuffle {
                ui.add(egui::Label::new(egui::RichText::new(t(Key::Shuffled)).size(TEXT_SMALL).color(ACCENT)));
            }
            if !upcoming.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if quiet_link(ui, t(Key::Clear)).clicked() {
                        if let Some(position) = self.queue_position() {
                            self.queue.truncate(position + 1);
                        }
                    }
                });
            }
        });
        if upcoming.is_empty() {
            ui.add(egui::Label::new(
                egui::RichText::new(t(Key::QueueEndHint))
                    .color(TEXT_WEAK),
            ));
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for (offset, song) in upcoming.iter().enumerate() {
            match self.song_row(ui, song, &cells, true, offset as u64 + 1) {
                RowAction::Play => self.play(ctx, song),
                RowAction::Heart => self.toggle_heart(ctx, &song.id),
                RowAction::Remove => {
                    if let Some(position) = self.queue_position() {
                        self.queue.remove(position + 1 + offset);
                    }
                }
                RowAction::PlayNext => {
                    if let Some(position) = self.queue_position() {
                        let moved = self.queue.remove(position + 1 + offset);
                        self.queue.insert(position + 1, moved);
                    }
                }
                RowAction::Sheet => self.sheet = Some((song.clone(), true)),
                RowAction::Enqueue | RowAction::None => {}
            }
        }
    }

    /// The view music was just started from heads the history, here and on the server.
    fn remember_place(&mut self, ctx: &egui::Context) {
        let place = match &self.view {
            View::Album { id } => self.album.as_ref().filter(|album| album.id == *id).map(|album| Recent {
                kind: "album".into(),
                id: album.id.clone(),
                name: album.name.clone(),
                cover: album.cover_art.clone(),
            }),
            View::Playlist { id, name } => Some(Recent {
                kind: "playlist".into(),
                id: id.clone(),
                name: name.clone(),
                cover: self
                    .playlists
                    .iter()
                    .find(|playlist| playlist.id == *id)
                    .map(|playlist| playlist.cover_art.clone())
                    .unwrap_or_default(),
            }),
            View::ArtistAlbums { id, name } => Some(Recent {
                kind: "artist".into(),
                id: id.clone(),
                name: name.clone(),
                cover: artist_image_key(&Artist { id: id.clone(), name: name.clone(), album_count: 0 }),
            }),
            View::Favorites => Some(Recent {
                kind: "favorites".into(),
                id: "favorites".into(),
                name: t(Key::Favorites).into(),
                cover: String::new(),
            }),
            _ => None,
        };
        let Some(place) = place else {
            return;
        };
        self.recent.retain(|item| !(item.kind == place.kind && item.id == place.id));
        self.recent.insert(0, place.clone());
        self.recent.truncate(40);
        // Only klang-requests keeps a history; without it Navidrome's recent
        // albums stand in, and this place lasts for the session.
        if !self.extensions.requests {
            return;
        }
        self.spawn(ctx, move |client| {
            let _ = client.remember(&place);
            Msg::Done
        });
    }

    /// Open a recent place.
    fn open_recent(&mut self, ctx: &egui::Context, item: &Recent) {
        if let Some(view) = recent_view(item) {
            self.navigate(ctx, view);
        }
    }

    /// "Zufällig": shuffle on, start anywhere in `songs`.
    fn shuffle_play(&mut self, ctx: &egui::Context, songs: &[Song]) {
        if songs.is_empty() {
            return;
        }
        self.shuffle = true;
        let start = (random() % songs.len() as u64) as usize;
        self.play_from(ctx, songs, start);
    }

    /// Shuffle on: what is left plays in random order. Off: back to the list's order.
    fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        let Some(now) = self.now_playing.clone() else {
            return;
        };
        if self.queue_source.is_empty() {
            self.queue_source = self.queue.clone();
        }
        self.queue = if self.shuffle {
            shuffled_after(&now, &self.queue_source)
        } else {
            self.queue_source.clone()
        };
    }

    /// t(Key::PlayAll) and a round "Zufällig" next to it.
    fn play_buttons(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, songs: &[Song]) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_S;
            if accent_button(ui, Some(Icon::Play), t(Key::PlayAll), 168.0).clicked() {
                self.shuffle = false;
                self.play_from(ctx, songs, 0);
            }
            let (rect, response) = ui.allocate_exact_size(egui::vec2(CONTROL, CONTROL), egui::Sense::click());
            let hovered = response.hovered();
            ui.painter().rect(
                rect,
                BUTTON_RADIUS,
                if hovered { SURFACE } else { ELEVATED.gamma_multiply(0.6) },
                stroke(1.0, border()),
                egui::StrokeKind::Inside,
            );
            paint_icon(ui.painter(), Icon::Shuffle, rect.center(), ICON, if hovered { TEXT } else { TEXT_WEAK });
            focus_ring(ui, rect, BUTTON_RADIUS, &response);
            if response.on_hover_text(t(Key::ShufflePlay)).clicked() {
                self.shuffle_play(ctx, songs);
            }
            self.device_button(ctx, ui, songs);
        });
    }

    /// Square button: put these songs on the device; accent when they all are
    /// (a tap then takes them off again), a spinner while they arrive.
    fn device_button(&mut self, _ctx: &egui::Context, ui: &mut egui::Ui, songs: &[Song]) {
        let all = !songs.is_empty() && songs.iter().all(|song| self.offline.has(&song.id));
        let busy = songs.iter().any(|song| self.offline.pending(&song.id));
        let (rect, response) = ui.allocate_exact_size(egui::vec2(CONTROL, CONTROL), egui::Sense::click());
        let hovered = response.hovered();
        ui.painter().rect(
            rect,
            BUTTON_RADIUS,
            if all { accent_tint(0.18) } else if hovered { SURFACE } else { ELEVATED.gamma_multiply(0.6) },
            stroke(1.0, if all { ACCENT.gamma_multiply(0.5) } else { border() }),
            egui::StrokeKind::Inside,
        );
        if busy {
            egui::Spinner::new().size(16.0).color(ACCENT).paint_at(ui, rect.shrink(10.0));
        } else {
            let color = if all { ACCENT } else if hovered { TEXT } else { TEXT_WEAK };
            paint_icon(ui.painter(), Icon::Download, rect.center(), ICON, color);
        }
        focus_ring(ui, rect, BUTTON_RADIUS, &response);
        let tip = if all { t(Key::RemoveFromDevice) } else { t(Key::SaveToDeviceHint) };
        if response.on_hover_text(tip).clicked() {
            if all {
                let ids: Vec<String> = songs.iter().map(|song| song.id.clone()).collect();
                self.offline.remove(&ids);
            } else if let Some(client) = self.client.clone() {
                self.offline.add(client, songs);
            }
        }
    }

    /// Load the words of the playing song once, from disk when they were
    /// fetched before (also "there are none", for a day: the server adds words every hour).
    fn ensure_lyrics(&mut self, ctx: &egui::Context) {
        let Some(song) = self.now_playing.clone() else { return };
        if self.lyrics.as_ref().is_some_and(|(id, _)| *id == song.id) {
            return;
        }
        self.lyrics = Some((song.id.clone(), None));
        self.lyric_line = None;
        let cached = picture_cache_path(&self.settings.base, &format!("lyrics:{}", song.id));
        self.spawn(ctx, move |client| {
            if let Ok(meta) = std::fs::metadata(&cached) {
                let fresh = meta.modified().ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age.as_secs() < 24 * 3600);
                if let Some(words) = std::fs::read(&cached).ok().and_then(|raw| serde_json::from_slice::<Lyrics>(&raw).ok()) {
                    if !words.is_empty() || fresh {
                        return Msg::Lyrics(song.id.clone(), words);
                    }
                }
            }
            match client.lyrics(&song) {
                Ok(words) => {
                    if let Some(dir) = cached.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    if let Ok(raw) = serde_json::to_vec(&words) {
                        let _ = std::fs::write(&cached, raw);
                    }
                    Msg::Lyrics(song.id.clone(), words)
                }
                Err(_) => Msg::Lyrics(song.id.clone(), Lyrics::default()),
            }
        });
    }

    /// The playing song's words. Timed ones follow the music: the line being
    /// sung is large and bright and stays in the middle; a tap on a line jumps
    /// there.
    fn lyrics_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let Some(song) = self.now_playing.clone() else {
            empty_state(ui, Icon::Lyrics, t(Key::NothingPlaying), t(Key::LyricsHint));
            return;
        };
        self.ensure_lyrics(ctx);
        view_heading(ui, &song.title, None);
        ui.add(egui::Label::new(egui::RichText::new(&song.artist).size(TEXT_BODY).color(TEXT_WEAK)));
        ui.add_space(SPACE_XL);
        let words = match self.lyrics.as_ref().and_then(|(_, words)| words.clone()) {
            None => {
                loading_state(ui, t(Key::LookingForLyrics));
                return;
            }
            Some(words) if words.is_empty() => {
                empty_state(ui, Icon::Lyrics, t(Key::NoLyrics), t(Key::NoLyricsHint));
                return;
            }
            Some(words) => words,
        };
        let width = ui.available_width().min(640.0);
        if words.synced.is_empty() {
            for line in &words.plain {
                if line.trim().is_empty() {
                    ui.add_space(SPACE_M);
                } else {
                    ui.add(egui::Label::new(egui::RichText::new(line).size(TEXT_BODY + 3.0).color(TEXT)).wrap());
                }
            }
        } else {
            // A little ahead, so the line lights up as it starts.
            let now = self.playback.position_ms + 250;
            let current = words.synced.iter().rposition(|(at, _)| *at <= now);
            for (index, (at, line)) in words.synced.iter().enumerate() {
                let is_current = Some(index) == current;
                let past = current.is_some_and(|c| index < c);
                let color = if is_current { TEXT } else if past { TEXT_WEAK.gamma_multiply(0.7) } else { TEXT_WEAK };
                let size = if is_current { TEXT_HEADING - 2.0 } else { TEXT_BODY + 4.0 };
                let text = if line.trim().is_empty() { "♪".to_owned() } else { line.clone() };
                let mut job = egui::text::LayoutJob::simple(text, strong(size), color, width);
                job.wrap.max_rows = 4;
                let response = ui.add(egui::Label::new(job).sense(egui::Sense::click()));
                if response.clicked() {
                    let ctx = ui.ctx().clone();
                    self.seek_to(&ctx, at / 1000);
                }
                if is_current && self.lyric_line != current {
                    response.scroll_to_me(Some(egui::Align::Center));
                }
                ui.add_space(SPACE_S);
            }
            self.lyric_line = current;
            if self.playback.playing {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        ui.add_space(SPACE_XL);
        ui.add(egui::Label::new(egui::RichText::new(i18n::lyrics_from(&words.source)).size(TEXT_SMALL).color(TEXT_WEAK)));
    }

    /// The log (see `diag`): newest first, with a button to copy all of it.
    fn log_view(&mut self, _ctx: &egui::Context, ui: &mut egui::Ui) {
        view_heading(ui, t(Key::Log), None);
        ui.add(egui::Label::new(egui::RichText::new(t(Key::LogHint)).size(TEXT_SMALL).color(TEXT_WEAK)).wrap());
        #[cfg(target_os = "ios")]
        ui.add(egui::Label::new(egui::RichText::new(t(Key::LogInFiles)).size(TEXT_SMALL).color(TEXT_WEAK)).wrap());
        #[cfg(not(target_os = "ios"))]
        if let Some(path) = diag::path() {
            ui.add(egui::Label::new(egui::RichText::new(path.display().to_string()).size(TEXT_SMALL).color(TEXT_WEAK)).wrap());
        }
        ui.add_space(SPACE_M);
        let lines = diag::lines();
        if accent_button(ui, None, t(Key::Copy), 140.0).clicked() {
            copy_text(ui.ctx(), lines.join("\n"));
            self.notice = Some(t(Key::Copied).into());
        }
        ui.add_space(SPACE_L);
        if lines.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(t(Key::LogEmpty)).color(TEXT_WEAK)));
            return;
        }
        for line in lines.iter().rev() {
            ui.add(egui::Label::new(egui::RichText::new(line).monospace().size(TEXT_SMALL - 1.0).color(TEXT_WEAK)).wrap());
        }
    }

    fn downloads_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let songs = self.offline.songs();
        view_heading(ui, t(Key::OnThisDevice), Some(songs.len().to_string()));
        let (waiting, error) = self.offline.progress();
        let mut line = format!("{:.0} MB", self.offline.size() as f64 / 1_000_000.0);
        if waiting > 0 {
            line.push_str(&i18n::downloading(waiting));
        }
        // "0 MB" over an empty page says nothing.
        if !songs.is_empty() || waiting > 0 {
            ui.add(egui::Label::new(egui::RichText::new(line).size(TEXT_SMALL).color(TEXT_WEAK)));
        }
        if let Some(error) = error {
            ui.add(egui::Label::new(egui::RichText::new(i18n::failed(human_error(&error))).size(TEXT_SMALL).color(TEXT_WEAK)))
                .on_hover_text(error);
        }
        ui.add_space(SPACE_M);
        if songs.is_empty() {
            empty_state(
                ui,
                Icon::Download,
                t(Key::NothingOnDevice),
                t(Key::OfflineHint),
            );
            return;
        }
        self.play_buttons(ctx, ui, &songs);
        ui.add_space(SPACE_L);
        self.song_list(ctx, ui, &songs, Columns::BOTH);
    }

    /// Where the current track sits in the queue.
    fn queue_position(&self) -> Option<usize> {
        let now = self.now_playing.as_ref()?;
        self.queue.iter().position(|song| song.id == now.id)
    }

    /// Move `step` tracks through the queue; past either end playback just stops there.
    fn skip(&mut self, ctx: &egui::Context, step: isize) {
        let Some(position) = self.queue_position() else {
            return;
        };
        let target = position as isize + step;
        if target >= 0 && (target as usize) < self.queue.len() {
            let song = self.queue[target as usize].clone();
            self.play(ctx, &song);
        }
    }

    /// Start `song` as soon as its first half minute is in: from the
    /// download already running for it, or one started now.
    fn play(&mut self, ctx: &egui::Context, song: &Song) {
        if let Some(speaker) = self.casting.clone() {
            // Music plays on an Echo: the pick (and the queue after it) goes there.
            self.now_playing = Some(song.clone());
            let from = self.queue.iter().position(|queued| queued.id == song.id);
            let ids: Vec<String> = match from {
                Some(from) => self.queue[from..].iter().map(|queued| queued.id.clone()).collect(),
                None => vec![song.id.clone()],
            };
            self.send_to_speaker(ctx, &speaker, ids, 0);
            return;
        }
        // A song taken back from a speaker goes on where it was; any other starts at 0.
        if self.start_at.as_ref().is_some_and(|(id, _)| *id != song.id) {
            self.start_at = None;
        }
        self.now_playing = Some(song.clone());
        // Every start is a new play to count, a replay of the same song too.
        self.announced = None;
        self.scrobbled = None;
        self.stall_told = None;
        diag::note(format!("play \"{}\" ({})", song.title, diag::short(&song.id)));
        // The old song stops the moment a new one is picked, not when the new
        // one has loaded enough to start.
        self.player.stop();
        self.prefetch(ctx, song, true);
        self.stream_pending = true;
        self.start_when_ready(ctx);
    }

    /// The download of a song, if one is running or done.
    fn download_of(&self, song_id: &str) -> Option<Arc<Download>> {
        self.streams
            .iter()
            .find(|(id, _)| id == song_id)
            .map(|(_, download)| download.clone())
    }

    /// Start downloading a song; a no-op when it is already loading or
    /// loaded. `play`: it is played now, all of it is fetched; otherwise
    /// (the first song of a list just opened, in case it is played) only its
    /// first seconds come, and the rest once it is played: opening an album
    /// fetched its whole first song before, 24 MB for a FLAC.
    fn prefetch(&mut self, ctx: &egui::Context, song: &Song, play: bool) {
        if let Some(download) = self.download_of(&song.id) {
            // A fetch ahead that broke off (or was dropped) starts over when played.
            if play && download.progress().3.is_some() {
                self.streams.retain(|(id, _)| *id != song.id);
            } else {
                if play {
                    download.want();
                }
                return;
            }
        }
        // On the device: read the file, no network needed.
        if let Some(path) = self.offline.file(&song.id) {
            let download = Download::new();
            self.streams.push((song.id.clone(), download.clone()));
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        download.set_total(bytes.len() as u64);
                        download.push(&bytes);
                        download.finish(None);
                    }
                    Err(error) => download.finish(Some(i18n::device_file_error(&error.to_string()))),
                }
                ctx.request_repaint();
            });
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let download = if play { Download::new() } else { Download::ahead() };
        self.streams.push((song.id.clone(), download.clone()));
        // Keep a few; never drop the one playing. One dropped before it was
        // ever played stops loading.
        while self.streams.len() > STREAM_CACHE {
            let playing = self.now_playing.as_ref().map(|now| now.id.clone());
            match self.streams.iter().position(|(id, _)| Some(id) != playing.as_ref()) {
                Some(index) => {
                    let (_, dropped) = self.streams.remove(index);
                    if !dropped.is_wanted() {
                        dropped.cancel();
                    }
                }
                None => break,
            }
        }
        let id = song.id.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            client.stream_into(&id, &download);
            ctx.request_repaint();
        });
    }

    /// The pending song starts once its first seconds have arrived (judged
    /// by its length and file size), or the whole file, whichever comes first.
    fn start_when_ready(&mut self, ctx: &egui::Context) {
        if !self.stream_pending {
            return;
        }
        let Some(song) = self.now_playing.clone() else {
            self.stream_pending = false;
            return;
        };
        let Some(download) = self.download_of(&song.id) else {
            // Nothing loads it (it was dropped, or there was no connection
            // when it was picked): load it now. Without a connection the
            // listener hears so, once, and it starts when the server is back.
            // It used to wait here in silence.
            self.prefetch(ctx, &song, true);
            if self.download_of(&song.id).is_none() && self.stall_told.as_deref() != Some(song.id.as_str()) {
                self.stall_told = Some(song.id.clone());
                diag::note(format!("\"{}\" waits: no connection to the server", song.title));
                self.status = Some(t(Key::NotConnected).into());
            }
            return;
        };
        let (have, total, done, error) = download.progress();
        if let Some(error) = error {
            diag::note(format!("\"{}\" did not load: {error}", song.title));
            self.status = Some(error);
            self.streams.retain(|(id, _)| *id != song.id);
            if !self.player.state().active {
                self.now_playing = None;
            }
            self.stream_pending = false;
            return;
        }
        // Taken back from a speaker: it starts where the speaker was, so that
        // part has to be in too.
        let from = self.start_at.as_ref().filter(|(id, _)| *id == song.id).map_or(0, |(_, seconds)| *seconds);
        let enough = match (total, song.duration) {
            (Some(total), duration) if duration > 0 => total * (from + HEAD_START).min(duration) / duration,
            _ if from > 0 => u64::MAX,
            _ => 512 * 1024,
        };
        if done || have >= enough {
            diag::note(format!("\"{}\": {} KB in, to the player", song.title, have / 1024));
            let item = self.item_of(&song);
            self.player.play(download, item, from);
            self.stream_pending = false;
            self.start_at = None;
        }
    }

    /// While the playing (or picked) song waits for data: once its download
    /// has not moved for a while, say so, once, instead of a silent wait.
    fn watch_stall(&mut self) {
        let Some(song) = self.now_playing.clone() else { return };
        if self.stall_told.as_deref() == Some(song.id.as_str()) {
            return;
        }
        let Some((still, trouble)) = self.download_of(&song.id).and_then(|download| download.stalled()) else { return };
        if still >= STALL_NOTICE {
            self.stall_told = Some(song.id.clone());
            let why = trouble.map(|why| diag::clean(&why)).unwrap_or_default();
            diag::note(format!("\"{}\" waits for data since {} s {why}", song.title, still.as_secs()));
            self.status = Some(i18n::server_slow(if why.is_empty() { "" } else { human_error(&why) }));
        }
    }

    /// A song the player could not play is said, not silently skipped.
    fn take_player_failure(&mut self) {
        if let Some(failure) = self.player.take_failure() {
            let undecodable = matches!(failure.why, player::FailureKind::Undecodable(_));
            self.status = Some(i18n::cannot_play(&failure.title, undecodable));
            self.stream_pending = false;
        }
    }

    /// A song as the player knows it, with its cover file for the lock screen.
    fn item_of(&self, song: &Song) -> Item {
        Item {
            id: song.id.clone(),
            title: song.title.clone(),
            artist: song.artist.clone(),
            album: song.album.clone(),
            duration: song.duration,
            cover_id: song.cover_art.clone(),
            cover: picture_cache_path(&self.settings.base, &song.cover_art),
        }
    }

    /// Let the player fetch songs on its own (from the device, else the
    /// server) and tell the lock screen what plays, so the queue goes on
    /// while the app sleeps in the background.
    fn setup_player(&mut self, ctx: &egui::Context) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let offline = self.offline.clone();
        let source: player::Source = Arc::new(move |id: &str| {
            let download = Download::new();
            let (id, into, client, file) = (id.to_owned(), download.clone(), client.clone(), offline.file(id));
            std::thread::spawn(move || match file.map(std::fs::read) {
                Some(Ok(bytes)) => {
                    into.set_total(bytes.len() as u64);
                    into.push(&bytes);
                    into.finish(None);
                }
                _ => client.stream_into(&id, &into),
            });
            download
        });
        let repaint = ctx.clone();
        #[cfg(target_os = "ios")]
        let (client, artwork) = (self.client.clone(), std::sync::Mutex::new((String::new(), Vec::<u8>::new())));
        let notify: player::Notify = Arc::new(move |item: Option<&Item>, elapsed: u64, playing: bool| {
            #[cfg(target_os = "ios")]
            match item {
                Some(item) => {
                    // The cover: kept from last time, else from disk, else
                    // fetched now (a song the screen never showed).
                    let mut kept = artwork.lock().unwrap();
                    if kept.0 != item.cover_id {
                        let bytes = std::fs::read(&item.cover)
                            .ok()
                            .filter(|bytes| !bytes.is_empty())
                            .or_else(|| {
                                let bytes = client.as_ref()?.cover(&item.cover_id, 600).ok()?;
                                if let Some(dir) = item.cover.parent() {
                                    let _ = std::fs::create_dir_all(dir);
                                }
                                let _ = std::fs::write(&item.cover, &bytes);
                                Some(bytes)
                            })
                            .unwrap_or_default();
                        *kept = (item.cover_id.clone(), bytes);
                    }
                    let cover = (!kept.1.is_empty()).then_some((kept.0.as_str(), kept.1.as_slice()));
                    now_playing::show(Some((&item.title, &item.artist, &item.album, item.duration)), elapsed, playing, cover);
                }
                None => now_playing::show(None, 0, false, None),
            }
            let _ = (item, elapsed, playing);
            repaint.request_repaint();
        });
        self.player.setup(source, notify);
        #[cfg(target_os = "ios")]
        {
            // The player decides what an interruption means: only music that
            // was playing goes on after it (see player::resume_after).
            let session = self.player.handle();
            now_playing::observe_session(move |event| {
                use player::Command;
                session.send(match event {
                    now_playing::Session::Began => Command::Interrupted { call: now_playing::in_call() },
                    now_playing::Session::Ended { resume } => Command::InterruptionEnded { resume },
                    now_playing::Session::Reset => Command::Reopen,
                });
            });
            let handle = self.player.handle();
            now_playing::install(move |remote| {
                use player::Command;
                handle.send(match remote {
                    now_playing::Remote::Play => Command::SetPaused(false),
                    now_playing::Remote::Pause => Command::SetPaused(true),
                    now_playing::Remote::Toggle => Command::Toggle,
                    now_playing::Remote::Next => Command::Next,
                    now_playing::Remote::Previous => Command::Previous,
                    now_playing::Remote::Seek(seconds) => Command::Seek(seconds.max(0.0) as u64),
                });
            });
        }
    }

    /// Swipes on a phone, as in any iOS app: from the left edge to the right
    /// goes back (an arrow follows the finger); on the mini player left/right
    /// change the song and up opens the player; on the big player down
    /// closes it and left/right on the cover change the song.
    fn gestures(&mut self, ctx: &egui::Context) {
        if !is_phone(ctx) {
            self.swipe = None;
            return;
        }
        let (pressed, released, position, origin, time) = ctx.input(|i| {
            (i.pointer.any_pressed(), i.pointer.any_released(), i.pointer.latest_pos(), i.pointer.press_origin(), i.time)
        });
        if pressed {
            self.swipe = origin.map(|at| (at, time));
            self.swipe_last = origin;
        }
        // When a finger lifts, iOS reports no position any more: keep the last.
        if position.is_some() {
            self.swipe_last = position;
        }
        let (Some((start, began)), Some(now)) = (self.swipe, self.swipe_last) else {
            return;
        };
        let delta = now - start;
        let from_edge = start.x < 28.0 && !self.back.is_empty();
        // The arrow at the left edge, growing with the swipe.
        if from_edge && !released && delta.x > 8.0 {
            let progress = (delta.x / 90.0).clamp(0.0, 1.0);
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("swipe-back")));
            let center = egui::pos2(-22.0 + 50.0 * progress, start.y);
            painter.circle_filled(center, 20.0, ELEVATED.gamma_multiply(0.6 + 0.4 * progress));
            let color = if progress >= 1.0 { ACCENT } else { TEXT_WEAK };
            paint_icon(&painter, Icon::Back, center, 18.0, color);
            ctx.request_repaint();
        }
        if !released {
            return;
        }
        self.swipe = None;
        // A swipe is quick and mostly in one direction.
        if time - began > 1.0 {
            return;
        }
        let sideways = delta.x.abs() > 2.0 * delta.y.abs();
        let upright = delta.y.abs() > 2.0 * delta.x.abs();
        if from_edge && sideways && delta.x > 70.0 {
            self.travel(ctx, -1);
            return;
        }
        let on_mini = !matches!(self.view, View::NowPlaying) && self.now_playing.is_some() && self.mini_rect.is_some_and(|r| r.contains(start));
        let on_cover = matches!(self.view, View::NowPlaying) && self.cover_rect.is_some_and(|r| r.contains(start));
        if (on_mini || on_cover) && sideways && delta.x.abs() > 50.0 {
            if delta.x < 0.0 {
                self.skip(ctx, 1);
            } else if self.playback.elapsed > 3 {
                self.seek_to(ctx, 0);
            } else {
                self.skip(ctx, -1);
            }
            return;
        }
        if on_mini && upright && delta.y < -40.0 {
            self.navigate(ctx, View::NowPlaying);
            return;
        }
        if matches!(self.view, View::NowPlaying) && upright && delta.y > 100.0 {
            self.travel(ctx, -1);
        }
    }

    /// Keep the player's list of what comes next in step with the queue, and
    /// catch up when the player moved on by itself (in the background).
    fn sync_player(&mut self) {
        // While the app starts a song of its own, the player still names the old one.
        if let Some(id) = self.player.current().filter(|_| !self.stream_pending) {
            if self.now_playing.as_ref().is_some_and(|now| now.id != id) {
                if let Some(song) = self.queue.iter().find(|song| song.id == id).cloned() {
                    self.now_playing = Some(song);
                    self.stream_pending = false;
                    self.announced = None;
                    self.scrobbled = None;
                }
            }
        }
        let next: Vec<Song> = match self.queue_position() {
            Some(position) => self.queue[position + 1..].iter().take(100).cloned().collect(),
            None => Vec::new(),
        };
        let key: Vec<&str> = next.iter().map(|song| song.id.as_str()).collect();
        let key = key.join(",");
        if key != self.upcoming_sent {
            self.upcoming_sent = key;
            let items = next.iter().map(|song| self.item_of(song)).collect();
            self.player.upcoming(items);
        }
    }

    fn add_cover(&mut self, ctx: &egui::Context, id: String, pixels: egui::ColorImage, tint: Option<egui::Color32>) {
        self.pending_covers.remove(&id);
        if let Some(tint) = tint {
            self.tints.insert(id.clone(), tint);
        }
        let texture = ctx.load_texture(id.clone(), pixels, Default::default());
        self.textures.insert(id, texture, ctx.input(|i| i.time));
    }

    fn ensure_cover(&mut self, ctx: &egui::Context, cover_id: &str) {
        if cover_id.is_empty()
            || self.textures.contains_key(cover_id)
            || self.pending_covers.contains(cover_id)
        {
            return;
        }
        // The server was busy for it a moment ago: later.
        if let Some(at) = self.cover_retry_at.get(cover_id) {
            if ctx.input(|i| i.time) < *at {
                return;
            }
            self.cover_retry_at.remove(cover_id);
        }
        let Some(client) = self.client.clone() else { return };
        self.pending_covers.insert(cover_id.to_string());
        let id = cover_id.to_string();
        let cached = picture_cache_path(&self.settings.base, &id);
        let (tx, repaint) = (self.tx.clone(), ctx.clone());
        self.loading += 1;
        ctx.request_repaint();
        self.cover_queue.push(move |queue| {
            let _ = tx.send(fetch_cover(&client, queue, &id, &cached));
            repaint.request_repaint();
        });
    }

    /// Stable identity of the current view, so each one keeps its own scroll position.
    fn view_key(&self) -> String {
        self.view_key_of(&self.view)
    }

    fn view_key_of(&self, view: &View) -> String {
        match view {
            View::Albums => "albums".to_owned(),
            View::Artists => "artists".to_owned(),
            View::Playlists => "playlists".to_owned(),
            View::Search => "search".to_owned(),
            View::Favorites => "favorites".to_owned(),
            View::Downloads => "downloads".to_owned(),
            View::Log => "log".to_owned(),
            View::Lyrics => "lyrics".to_owned(),
            View::CatalogueArtist { id, .. } => format!("catalogue-artist:{id}"),
            View::CatalogueAlbum { id, .. } => format!("catalogue-album:{id}"),
            View::Queue => "queue".to_owned(),
            View::NowPlaying => "now-playing".to_owned(),
            View::ArtistAlbums { id, .. } => format!("artist/{id}"),
            View::Album { id } => format!("album/{id}"),
            View::Playlist { id, .. } => format!("playlist/{id}"),
            View::Podcast { feed, .. } => format!("podcast/{feed}"),
        }
    }

    fn pump(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.rx.try_recv() {
            self.loading = self.loading.saturating_sub(1);
            match message {
                Msg::Version(version) => {
                    self.trying_new_login = false;
                    if self.reconnect_tries > 0 {
                        // Back after an outage: load what failed meanwhile.
                        self.reconnect_tries = 0;
                        self.refresh(ctx);
                    }
                    self.status = Some(format!("Server {version}"));
                }
                Msg::Extensions(found) => self.extensions = found,
                Msg::Artists(artists) => {
                    self.artists = artists;
                    self.ready.artists = true;
                }
                Msg::Albums(mut albums) => {
                    catalogue_covers(&mut albums);
                    self.albums = albums;
                    self.ready.albums = true;
                }
                Msg::Done => {}
                Msg::LoginFailed(error) if is_rejection(&error) || self.trying_new_login => {
                    self.trying_new_login = false;
                    // The server said no to these credentials: back to the
                    // login, every field still filled in.
                    self.logged_in = false;
                    self.client = None;
                    self.reconnect_at = None;
                    // With an account it was the gate that refused it, not a header.
                    let account = self.session.active() && is_rejection(&error);
                    self.login_error = Some(if account { format!("{}: {error}", t(Key::AccountPrefix)) } else { error });
                }
                Msg::LoginFailed(error) => {
                    // Not reachable (no network, VPN off, server restarting):
                    // stay logged in and try again, every 5 s up to every minute.
                    self.reconnect_tries += 1;
                    let wait = (5.0 * self.reconnect_tries as f64).min(60.0);
                    self.reconnect_at = Some(ctx.input(|i| i.time) + wait);
                    self.status = Some(i18n::retry_in(human_error(&error), wait));
                }
                Msg::Sso(base, sso) => self.sso = Some((base, sso)),
                Msg::History(recent) => self.recent = recent,
                Msg::CatalogueArtistPage(id, Ok(page)) => {
                    if matches!(&self.view, View::CatalogueArtist { id: open, .. } if *open == id) {
                        let name = page.name.clone();
                        self.catalogue_artist = Some(page);
                        self.load_library_of(ctx, &name);
                    }
                }
                Msg::ArtistCatalogue(name, page) => {
                    if matches!(&self.view, View::ArtistAlbums { name: open, .. } if *open == name) {
                        let ids: Vec<u64> = page
                            .iter()
                            .flat_map(|page| page.albums.iter().map(|album| album.id))
                            .filter(|id| !self.catalogue_tracklists.contains_key(id))
                            .collect();
                        if !ids.is_empty() {
                            self.spawn(ctx, move |client| {
                                let lists = ids
                                    .into_iter()
                                    .filter_map(|id| {
                                        // Gently: the catalogue allows about ten requests a second.
                                        std::thread::sleep(std::time::Duration::from_millis(120));
                                        let page = client.catalogue_album(id).ok()?;
                                        Some((id, page.tracks.into_iter().map(|t| (t.artist, t.title)).collect()))
                                    })
                                    .collect();
                                Msg::CatalogueTracklists(lists)
                            });
                        }
                        self.catalogue_artist = page;
                    }
                }
                Msg::CatalogueTracklists(lists) => self.catalogue_tracklists.extend(lists),
                Msg::CatalogueAlbumPage(id, Ok(page)) => {
                    if matches!(&self.view, View::CatalogueAlbum { id: open, .. } if *open == id) {
                        let artist = page.album.artist.clone();
                        self.catalogue_album = Some(page);
                        self.load_library_of(ctx, &artist);
                    }
                }
                Msg::CatalogueArtistPage(_, Err(error)) | Msg::CatalogueAlbumPage(_, Err(error)) => {
                    self.status = Some(error);
                }
                Msg::LibraryOf(songs) => {
                    // "Schur • Andrew Schur" is in the library for "Schur" too:
                    // each credited name counts, not only the whole string.
                    for song in songs {
                        for artist in api::credited(&song.artist) {
                            self.catalogue_library.insert(wish_key(artist, &song.title), song.clone());
                        }
                        self.catalogue_library.insert(wish_key(&song.artist, &song.title), song);
                    }
                }
                Msg::Arrived(Some(song)) => {
                    self.play_from(ctx, std::slice::from_ref(&song), 0);
                }
                Msg::Arrived(None) => {}
                Msg::Lyrics(id, words) => {
                    if self.lyrics.as_ref().is_some_and(|(asked, _)| *asked == id) {
                        self.lyrics = Some((id, Some(words)));
                        self.lyric_line = None;
                    }
                }
                Msg::PodcastHits(query, hits) => {
                    if query == self.search.trim() {
                        self.podcast_hits = hits;
                    }
                }
                Msg::PodcastPage(feed, Ok(page)) => {
                    if matches!(&self.view, View::Podcast { feed: shown, .. } if *shown == feed) {
                        let show = page.podcast.title.clone();
                        self.podcast_page = Some(page);
                        self.spawn(ctx, move |client| Msg::PodcastSongs(show.clone(), client.podcast_songs(&show).unwrap_or_default()));
                    }
                }
                Msg::PodcastPage(_, Err(error)) => self.status = Some(error),
                Msg::PodcastSongs(show, songs) => {
                    if self.podcast_page.as_ref().is_some_and(|page| page.podcast.title == show) {
                        self.learn_hearts(&songs);
                        self.podcast_songs = songs;
                    }
                }
                Msg::Podcasts(podcasts) => self.podcasts = podcasts,
                Msg::Catalogue(query, hit) => {
                    if query == self.search.trim() {
                        self.catalogue = Some(hit);
                    }
                }
                Msg::Wished(key, Ok(request)) => {
                    self.wishes.insert(key, request);
                }
                Msg::Wished(key, Err(error)) => {
                    self.wishes.remove(&key);
                    self.status = Some(error);
                }
                Msg::Wishes(requests) => {
                    let mut arrived = Vec::new();
                    for request in requests {
                        let key = match request.kind.as_str() {
                            "track" => wish_key(&request.artist, &request.title),
                            _ => wish_key(&request.name, ""),
                        };
                        let was_pending = self.wishes.get(&key).is_some_and(Request::pending);
                        if was_pending && request.state == "done" && request.kind == "track" {
                            arrived.push(request.title.clone());
                            if self.play_on_arrival.as_deref() == Some(key.as_str()) {
                                self.play_on_arrival = None;
                                let (artist, title) = (request.artist.clone(), request.title.clone());
                                // Navidrome needs a moment to see the new file.
                                self.spawn(ctx, move |client| {
                                    for _ in 0..10 {
                                        std::thread::sleep(std::time::Duration::from_secs(3));
                                        if let Ok(songs) = client.library_songs_of(&artist) {
                                            if let Some(song) = songs.into_iter().find(|song| wish_key(&song.artist, &song.title) == wish_key(&artist, &title)) {
                                                return Msg::Arrived(Some(song));
                                            }
                                        }
                                    }
                                    Msg::Arrived(None)
                                });
                            }
                            // Rows on a catalogue page turn playable once it is here.
                            let artist = request.artist.clone();
                            self.spawn(ctx, move |client| {
                                std::thread::sleep(std::time::Duration::from_secs(6));
                                Msg::LibraryOf(client.library_songs_of(&artist).unwrap_or_default())
                            });
                        }
                        if self.wishes.contains_key(&key) {
                            self.wishes.insert(key, request);
                        }
                    }
                    if let Some(title) = arrived.first() {
                        self.notice = Some(i18n::arrived(title));
                        // New songs show up in the library results once Navidrome saw them.
                        self.refresh_search_at = Some(ctx.input(|i| i.time) + 4.0);
                    }
                }
                Msg::Speakers(found) => self.speakers = Some(found),
                Msg::Cast(Ok(speaker)) => {
                    self.notice = Some(i18n::casting_to(&speaker.name));
                    self.casting = Some(speaker);
                    self.echo_poll_at = 0.0;
                    self.cast_at = ctx.input(|i| i.time);
                    self.echo_failures = 0;
                    self.echo_released = None;
                }
                Msg::Cast(Err(error)) => {
                    // Not sent, or not obeyed: what the speaker says counts again.
                    self.status = Some(error);
                    self.echo_wanted = None;
                    self.echo_settle_until = 0.0;
                }
                Msg::EchoSessions(sessions) => {
                    // The Echo the music was taken back from counts again once it stopped.
                    if self.echo_released.as_deref().is_some_and(|id| !speakers::still_playing(&sessions, id)) {
                        self.echo_released = None;
                    }
                    // Music started on an Echo (by voice, or from another device):
                    // follow it here, as long as this device plays nothing itself.
                    let idle = self.casting.is_none() && !self.playback.active && !self.stream_pending;
                    if let Some((speaker, song, position, playing)) =
                        speakers::to_follow(sessions, self.echo_released.as_deref()).filter(|_| idle)
                    {
                        let now = ctx.input(|i| i.time);
                        self.notice = Some(i18n::playing_on(&speaker.name));
                        self.now_playing = Some(song.clone());
                        self.casting = Some(speaker);
                        self.echo_paused = !playing;
                        self.echo_now = Some((song.id, position, now));
                        self.echo_poll_at = now + 3.0;
                        self.cast_at = now;
                        self.echo_failures = 0;
                    }
                }
                Msg::EchoStatus(report) => {
                    let Some(speaker) = self.casting.clone() else { continue };
                    let now = ctx.input(|i| i.time);
                    match report {
                        Ok(Some((reported, position, playing))) if speakers::live(&reported, position) => {
                            self.echo_failures = 0;
                            if now < self.echo_settle_until {
                                if !self.echo_wanted.as_ref().is_some_and(|wanted| wanted.met_by(&reported.id)) {
                                    // From before the pick or pause here: the speaker is not there yet.
                                    continue;
                                }
                                self.echo_settle_until = 0.0;
                            }
                            self.echo_wanted = None;
                            let id = reported.id.clone();
                            if self.now_playing.as_ref().is_none_or(|song| song.id != id) {
                                // Past the app's queue the Echo plays on (the artist): show that song too.
                                let song = self.queue.iter().find(|song| song.id == id).cloned().unwrap_or(reported);
                                self.now_playing = Some(song);
                            }
                            self.echo_paused = !playing;
                            self.echo_now = Some((id, position, now));
                        }
                        // Idle, or long past its song: it stopped. Not in the first
                        // seconds after sending, while the Echo is still starting.
                        Ok(_) => {
                            self.echo_failures = 0;
                            if now < self.echo_settle_until {
                                continue;
                            }
                            if self.echo_now.is_some() || now - self.cast_at > 30.0 {
                                self.leave_speaker(i18n::speaker_stopped(&speaker.name));
                            }
                        }
                        // The server (or the Echo behind it) does not answer: after a
                        // few tries this device stops waiting and is free again.
                        Err(_) => {
                            self.echo_failures += 1;
                            if self.echo_failures >= GIVE_UP_AFTER {
                                // Play goes on here, from where the speaker was last heard of.
                                if let Some((id, _, _)) = &self.echo_now {
                                    self.start_at = Some((id.clone(), self.playback.position_ms / 1000));
                                }
                                self.leave_speaker(i18n::speaker_lost(&speaker.name));
                            }
                        }
                    }
                }
                Msg::ArtistTop(name, songs) => {
                    // Only for the artist still on screen.
                    if matches!(&self.view, View::ArtistAlbums { name: shown, .. } if *shown == name) {
                        self.learn_hearts(&songs);
                        write_top_songs(&self.settings.base, &name, &songs);
                        self.artist_top = songs;
                        self.artist_top_ready = true;
                    }
                }
                Msg::ArtistAlbums(mut albums) => {
                    catalogue_covers(&mut albums);
                    self.artist_albums = albums;
                    self.ready.artist_albums = true;
                }
                Msg::AlbumTracks(album, mut songs) => {
                    self.learn_hearts(&songs);
                    let mut album = *album;
                    catalogue_covers(std::slice::from_mut(&mut album));
                    // Tracks of a cover-less album wear the catalogue cover too.
                    for song in songs.iter_mut().filter(|song| song.cover_art.is_empty()) {
                        song.cover_art = album.cover_art.clone();
                    }
                    if let Some(first) = songs.first() {
                        self.prefetch(ctx, first, false);
                    }
                    self.album = Some(album);
                    self.songs = songs;
                    self.ready.songs = true;
                    // The play button on an album's tile was clicked: start it now.
                    let starts = self.autoplay.as_deref()
                        == self.album.as_ref().map(|album| album.id.as_str());
                    self.autoplay = None;
                    if starts {
                        let songs = self.songs.clone();
                        self.play_from(ctx, &songs, 0);
                    }
                }
                Msg::Playlists(playlists) => {
                    self.playlists = playlists;
                    self.ready.playlists = true;
                }
                Msg::PlaylistTracks(songs) => {
                    self.learn_hearts(&songs);
                    if let Some(first) = songs.first() {
                        self.prefetch(ctx, first, false);
                    }
                    self.songs = songs;
                    self.ready.songs = true;
                }
                Msg::HeartSaved => {}
                Msg::Favorites(songs) => {
                    self.hearts = songs.iter().map(|song| song.id.clone()).collect();
                    if matches!(self.view, View::Favorites) {
                        if let Some(first) = songs.first() {
                            self.prefetch(ctx, first, false);
                        }
                        self.songs = songs;
                        self.ready.songs = true;
                    }
                }
                Msg::HeartFailed(id, wanted, error) => {
                    if wanted {
                        self.hearts.remove(&id);
                    } else {
                        self.hearts.insert(id);
                    }
                    self.status = Some(error);
                }
                Msg::Search(query, mut hit) => {
                    // Typing fires a search per pause; only the latest one counts.
                    if query != self.search.trim() {
                        continue;
                    }
                    catalogue_covers(&mut hit.albums);
                    self.learn_hearts(&hit.songs);
                    self.search_hit = hit;
                    self.ready.search = true;
                }
                Msg::CoverImage(id, pixels, tint) => self.add_cover(ctx, id, pixels, tint),
                Msg::CoverFailed(id) => {
                    // Leave it pending so the tile is not requested again every frame,
                    // and remember it as failed so it stops pulsing.
                    self.failed_covers.insert(id);
                }
                Msg::ArtistSongs(artist, found) => {
                    // Only what was asked for last (a second tap elsewhere wins).
                    if self.artist_shuffle.as_deref() != Some(artist.as_str()) {
                        continue;
                    }
                    self.artist_shuffle = None;
                    match found {
                        Ok(songs) if !songs.is_empty() => {
                            diag::note(format!("shuffle the artist: {} songs", songs.len()));
                            self.learn_hearts(&songs);
                            self.shuffle_play(ctx, &songs);
                        }
                        Ok(_) => self.status = Some(t(Key::NoArtistSongs).into()),
                        Err(error) => self.status = Some(error),
                    }
                }
                Msg::CoverLater(id) => {
                    // Not "none": asked for again in a while, if it is still on screen.
                    self.pending_covers.remove(&id);
                    self.cover_retry_at.insert(id, ctx.input(|i| i.time) + COVER_RETRY_SECONDS);
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(COVER_RETRY_SECONDS));
                }
                Msg::Error(error) => {
                    self.status = Some(error);
                    self.ready = Ready::SETTLED;
                    self.autoplay = None;
                    // A stream that never arrives leaves nothing to play.
                    if self.stream_pending && !self.player.state().active {
                        self.now_playing = None;
                    }
                    self.stream_pending = false;
                }
            }
        }
        if self.loading > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
    }

    // -- frame --------------------------------------------------------------

    /// One frame: the login card until the client is up, then the three-pane layout.
    fn draw(&mut self, ctx: &egui::Context) {
        // Covers drawn without a texture (dropped from memory) load again, from disk.
        for id in self.textures.begin_frame(ctx.input(|i| i.time)) {
            self.ensure_cover(ctx, &id);
        }
        self.draw_screen(ctx);
        self.tv_keyboard(ctx);
        let band = self.speaker_band(ctx);
        self.toast(ctx, band);
    }

    /// Where music plays on a speaker: a band in the accent above the player
    /// (as other apps show a connected device); a tap opens the speakers.
    /// Returns its height, for the toast to sit above it.
    fn speaker_band(&mut self, ctx: &egui::Context) -> f32 {
        let Some(speaker) = self.casting.clone() else { return 0.0 };
        let phone = is_phone(ctx);
        let base = match (phone, self.mini_rect, self.player_rect) {
            (true, _, _) if matches!(self.view, View::NowPlaying) => return 0.0,
            (true, Some(mini), _) => mini,
            (false, _, Some(bar)) => bar,
            _ => return 0.0,
        };
        let height = 30.0;
        let rect = egui::Rect::from_min_max(egui::pos2(base.left(), base.top() - height), egui::pos2(base.right(), base.top()));
        let tapped = egui::Area::new(egui::Id::new("speaker-band"))
            .order(egui::Order::Middle)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                let response = ui.allocate_rect(rect, egui::Sense::click());
                let p = ui.painter();
                // See-through: the page stays visible behind it.
                let alpha = if response.hovered() { 150 } else { 115 };
                p.rect_filled(rect, 0.0, egui::Color32::from_rgba_unmultiplied(PANEL.r(), PANEL.g(), PANEL.b(), alpha));
                p.rect_filled(rect, 0.0, egui::Color32::from_rgba_unmultiplied(ACCENT.r(), ACCENT.g(), ACCENT.b(), 22));
                p.hline(rect.x_range(), rect.bottom() - 0.5, stroke(1.0, ACCENT.gamma_multiply(0.35)));
                let text = i18n::playing_on(&speaker.name);
                let name = text_line(ui, &text, rect.width() - 64.0, strong(TEXT_SMALL), TEXT, egui::Align::Min);
                let total = ICON * 0.8 + SPACE_S + name.size().x;
                let left = rect.center().x - total / 2.0;
                paint_icon(p, Icon::Cast, egui::pos2(left + ICON * 0.4, rect.center().y), ICON * 0.8, ACCENT);
                p.galley(egui::pos2(left + ICON * 0.8 + SPACE_S, rect.center().y - name.size().y / 2.0), name, TEXT);
                response.clicked()
            })
            .inner;
        if tapped {
            self.speakers_open = true;
            self.load_speakers();
            if phone {
                self.navigate(ctx, View::NowPlaying);
            }
        }
        height
    }

    fn draw_screen(&mut self, ctx: &egui::Context) {
        if !self.logged_in || self.client.is_none() {
            self.login_ui(ctx);
            return;
        }
        if self.tv.is_some() {
            self.tv_screen(ctx);
            return;
        }
        if is_phone(ctx) {
            self.phone_top_bar(ctx);
            self.phone_bottom(ctx);
            self.content_panel(ctx);
            self.action_sheet(ctx);
            return;
        }
        self.sidebar(ctx);
        self.top_bar(ctx);
        self.player_bar(ctx);
        self.content_panel(ctx);
    }

    // -- phone --------------------------------------------------------------

    /// Back, search (or the view's place), settings.
    fn phone_top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("phone-top")
            .exact_height(PHONE_BAR + safe_top())
            .frame(surface(BG, egui::Margin { left: 12, right: 12, top: safe_top() as i8, bottom: 0 }))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_XS;
                    if !self.back.is_empty() && history_button(ui, Icon::Back, t(Key::Back), true).clicked() {
                        self.travel(ctx, -1);
                    }
                    self.search_field(ctx, ui);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let gear = history_button(ui, Icon::Settings, t(Key::Settings), true);
                        if gear.clicked() {
                            self.settings_open = !self.settings_open;
                        }
                        if self.settings_open {
                            self.settings_panel(ctx, gear.rect, false);
                        }
                    });
                });
            });
    }

    /// The phone's answer to the right-click menu: a sheet from the bottom with
    /// the song on top and big rows for what can be done with it.
    fn action_sheet(&mut self, ctx: &egui::Context) {
        let Some((song, queued)) = self.sheet.clone() else {
            return;
        };
        let screen = ctx.screen_rect();
        let mut close = false;
        // The dimmed page behind; a tap on it closes the sheet.
        egui::Area::new(egui::Id::new("sheet-shade"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(rect, 0.0, egui::Color32::from_black_alpha(120));
                close |= response.clicked();
            });
        let hearted = self.hearts.contains(&song.id);
        let mut actions: Vec<(Icon, &str, &str)> = vec![(Icon::Next, t(Key::PlayNext), "next")];
        if self.offline.has(&song.id) {
            actions.push((Icon::Download, t(Key::RemoveFromDevice), "offline-remove"));
        } else if !self.offline.pending(&song.id) {
            actions.push((Icon::Download, t(Key::SaveToDevice), "offline-add"));
        }
        if queued {
            actions.push((Icon::Close, t(Key::RemoveFromQueue), "remove"));
        } else {
            actions.push((Icon::Queue, t(Key::AddToQueue), "enqueue"));
        }
        actions.push(if hearted {
            (Icon::Heart, t(Key::Unheart), "heart")
        } else {
            (Icon::HeartOutline, t(Key::Heart), "heart")
        });
        if !song.album_id.is_empty() {
            actions.push((Icon::Albums, t(Key::GoToAlbum), "album"));
        }
        if !song.artist_id.is_empty() {
            actions.push((Icon::Artists, t(Key::GoToArtist), "artist"));
        }
        let height = 76.0 + actions.len() as f32 * 56.0 + safe_bottom() + SPACE_L;
        let mut chosen = None;
        // A layer above the shade: in the same layer a tap on the shade would
        // bring it to the front, and it would dim the sheet too.
        egui::Area::new(egui::Id::new("sheet"))
            .order(egui::Order::Tooltip)
            .fixed_pos(egui::pos2(screen.left(), screen.bottom() - height))
            .show(ctx, |ui| {
                let rect = egui::Rect::from_min_size(egui::pos2(screen.left(), screen.bottom() - height), egui::vec2(screen.width(), height));
                ui.painter().rect_filled(rect, egui::CornerRadius { nw: 18, ne: 18, sw: 0, se: 0 }, ELEVATED);
                // A grab handle, then the song.
                let handle = egui::Rect::from_center_size(rect.center_top() + egui::vec2(0.0, 10.0), egui::vec2(36.0, 4.0));
                ui.painter().rect_filled(handle, egui::CornerRadius::same(2), SURFACE);
                let thumb = egui::Rect::from_min_size(rect.left_top() + egui::vec2(SPACE_L, 24.0), egui::vec2(44.0, 44.0));
                self.paint_cover(ui, &song.cover_art, thumb, RADIUS_S);
                let left = thumb.right() + SPACE_M;
                let width = rect.right() - SPACE_L - left;
                let title = text_line(ui, &song.title, width, strong(TEXT_BODY), TEXT, egui::Align::Min);
                let artist = text_line(ui, &song.artist, width, font(TEXT_SMALL), TEXT_WEAK, egui::Align::Min);
                let title_height = title.size().y;
                ui.painter().galley(egui::pos2(left, thumb.top() + 3.0), title, TEXT);
                ui.painter().galley(egui::pos2(left, thumb.top() + 5.0 + title_height), artist, TEXT_WEAK);
                let mut y = thumb.bottom() + SPACE_S;
                for (icon, label, key) in &actions {
                    let row = egui::Rect::from_min_size(egui::pos2(rect.left(), y), egui::vec2(rect.width(), 56.0));
                    let response = ui.interact(row, ui.id().with(("sheet", *key)), egui::Sense::click());
                    if response.is_pointer_button_down_on() {
                        ui.painter().rect_filled(row, 0.0, hover_fill());
                    }
                    let color = if *key == "heart" && hearted { ACCENT } else { TEXT };
                    paint_icon(ui.painter(), *icon, row.left_center() + egui::vec2(SPACE_L + 12.0, 0.0), 20.0, color);
                    let text = ui.painter().layout_no_wrap((*label).to_owned(), font(TEXT_BODY + 1.0), TEXT);
                    ui.painter().galley(row.left_center() + egui::vec2(SPACE_L + 40.0, -text.size().y / 2.0), text, TEXT);
                    if response.clicked() {
                        chosen = Some(*key);
                    }
                    y += 56.0;
                }
            });
        if let Some(key) = chosen {
            match key {
                "next" => self.play_next(ctx, &song),
                "enqueue" => self.enqueue(ctx, &song),
                "remove" => {
                    if let Some(position) = self.queue_position() {
                        if let Some(offset) = self.queue[position + 1..].iter().position(|s| s.id == song.id) {
                            self.queue.remove(position + 1 + offset);
                        }
                    }
                }
                "heart" => self.toggle_heart(ctx, &song.id),
                "offline-add" => {
                    if let Some(client) = self.client.clone() {
                        self.offline.add(client, std::slice::from_ref(&song));
                    }
                }
                "offline-remove" => self.offline.remove(std::slice::from_ref(&song.id)),
                "album" => self.navigate(ctx, View::Album { id: song.album_id.clone() }),
                "artist" => self.navigate(
                    ctx,
                    View::ArtistAlbums { id: song.artist_id.clone(), name: song.artist.clone() },
                ),
                _ => {}
            }
            close = true;
        }
        if close {
            self.sheet = None;
        }
    }

    /// The mini player over the tab bar.
    fn phone_bottom(&mut self, ctx: &egui::Context) {
        let mini = self.now_playing.is_some() && !matches!(self.view, View::NowPlaying);
        let height = PHONE_TABS + safe_bottom() + if mini { PHONE_MINI } else { 0.0 };
        egui::TopBottomPanel::bottom("phone-bottom")
            .exact_height(height)
            .frame(surface(ELEVATED, egui::Margin::ZERO))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                let full = ui.max_rect();
                ui.painter().hline(full.x_range(), full.top() + 0.5, stroke(1.0, border()));
                if mini {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(full.width(), PHONE_MINI), egui::Sense::hover());
                    self.mini_player(ctx, ui, rect);
                }
                let (tabs, _) = ui.allocate_exact_size(egui::vec2(full.width(), PHONE_TABS), egui::Sense::hover());
                self.phone_tabs(ctx, ui, tabs);
            });
    }

    fn mini_player(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, rect: egui::Rect) {
        let Some(song) = self.now_playing.clone() else {
            return;
        };
        // Progress as a hairline along the top.
        let done = (self.playback.elapsed as f32 / song.duration.max(1) as f32).clamp(0.0, 1.0);
        let line = egui::Rect::from_min_size(rect.left_top(), egui::vec2(rect.width() * done, 2.0));
        ui.painter().rect_filled(line, 0.0, ACCENT);
        self.mini_rect = Some(rect);
        let open = ui.interact(rect, ui.id().with("mini-open"), egui::Sense::click());
        self.ensure_cover(ctx, &song.cover_art);
        let thumb = egui::Rect::from_min_size(rect.left_top() + egui::vec2(SPACE_M, 8.0), egui::vec2(44.0, 44.0));
        self.paint_cover(ui, &song.cover_art, thumb, RADIUS_S);
        // Play/pause on the right, the heart beside it.
        let play = egui::Rect::from_center_size(rect.right_center() - egui::vec2(SPACE_M + 20.0, 0.0), egui::vec2(40.0, 40.0));
        let heart = egui::Rect::from_center_size(play.center() - egui::vec2(44.0, 0.0), egui::vec2(40.0, 40.0));
        let left = thumb.right() + SPACE_M;
        let width = (heart.left() - SPACE_S - left).max(10.0);
        let title = text_line(ui, &song.title, width, strong(TEXT_BODY - 0.5), TEXT, egui::Align::Min);
        let artist = text_line(ui, &song.artist, width, font(TEXT_SMALL), TEXT_WEAK, egui::Align::Min);
        let top = rect.center().y - (title.size().y + artist.size().y) / 2.0;
        let height = title.size().y;
        ui.painter().galley(egui::pos2(left, top), title, TEXT);
        ui.painter().galley(egui::pos2(left, top + height), artist, TEXT_WEAK);
        let hearted = self.hearts.contains(&song.id);
        let tap_heart = ui.interact(heart, ui.id().with("mini-heart"), egui::Sense::click());
        paint_icon(ui.painter(), if hearted { Icon::Heart } else { Icon::HeartOutline }, heart.center(), 20.0, if hearted { ACCENT } else { TEXT_WEAK });
        let tap_play = ui.interact(play, ui.id().with("mini-play"), egui::Sense::click());
        if self.playback.loading {
            egui::Spinner::new().size(20.0).color(ACCENT).paint_at(ui, play.shrink(10.0));
        } else {
            paint_icon(ui.painter(), if self.playback.playing { Icon::Pause } else { Icon::Play }, play.center(), 24.0, TEXT);
        }
        if tap_heart.clicked() {
            self.toggle_heart(ctx, &song.id);
        } else if tap_play.clicked() {
            if self.playback.active {
                self.player.toggle();
            } else {
                self.play(ctx, &song);
            }
        } else if open.clicked() {
            self.navigate(ctx, View::NowPlaying);
        }
    }

    fn phone_tabs(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, rect: egui::Rect) {
        let tabs = [
            (Icon::Albums, t(Key::Albums), View::Albums),
            (Icon::Artists, t(Key::Artists), View::Artists),
            (Icon::Search, t(Key::Search), View::Search),
            (Icon::Playlists, "Playlists", View::Playlists),
            (Icon::Heart, t(Key::TabHearts), View::Favorites),
            (Icon::Download, t(Key::TabOffline), View::Downloads),
        ];
        let width = rect.width() / tabs.len() as f32;
        for (index, (icon, label, target)) in tabs.into_iter().enumerate() {
            let cell = egui::Rect::from_min_size(rect.left_top() + egui::vec2(width * index as f32, 0.0), egui::vec2(width, rect.height()));
            let response = ui.interact(cell, ui.id().with(("tab", index)), egui::Sense::click());
            let selected = std::mem::discriminant(&self.view) == std::mem::discriminant(&target);
            let color = if selected { ACCENT } else { TEXT_WEAK };
            paint_icon(ui.painter(), icon, cell.center() - egui::vec2(0.0, 9.0), 20.0, color);
            let text = ui.painter().layout_no_wrap(label.to_owned(), font(TEXT_CAPTION), color);
            ui.painter().galley(cell.center() + egui::vec2(-text.size().x / 2.0, 5.0), text, color);
            if response.clicked() {
                let search = matches!(target, View::Search);
                if search {
                    self.focus_search = true;
                }
                self.navigate(ctx, target);
                // Typed on another page and not sent: the library's hits for it.
                if search && self.searched != self.search.trim() {
                    self.search_library(ctx);
                }
            }
        }
    }

    /// The full-screen player: big cover, title, heart, the transport.
    fn now_playing_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let Some(song) = self.now_playing.clone() else {
            empty_state(ui, Icon::Note, t(Key::NothingPlaying), t(Key::TapToPlay));
            return;
        };
        self.ensure_cover(ctx, &song.cover_art);
        if let Some(tint) = self.tints.get(&song.cover_art).copied() {
            header_glow(ui, tint, ui.available_width());
        }
        let width = ui.available_width();
        // The cover gives way so title, transport and buttons fit below it.
        let below = SPACE_L + SPACE_XL + 56.0 + SPACE_L + 110.0 + SPACE_L + CONTROL + if self.casting.is_some() { 32.0 } else { 0.0 };
        let side = (width - SPACE_L * 2.0).min(420.0).min((self.page_height - below).max(160.0));
        ui.add_space(SPACE_L);
        let (row, _) = ui.allocate_exact_size(egui::vec2(width, side), egui::Sense::hover());
        let cover = egui::Rect::from_center_size(row.center(), egui::vec2(side, side));
        ui.painter().add(
            egui::Shadow { offset: [0, 16], blur: 40, spread: 0, color: egui::Color32::from_black_alpha(140) }
                .as_shape(cover, RADIUS_L),
        );
        self.paint_cover(ui, &song.cover_art, cover, RADIUS_L);
        self.cover_rect = Some(cover);
        ui.add_space(SPACE_XL);
        // Title and artist on the left, the heart on the right.
        let (line, _) = ui.allocate_exact_size(egui::vec2(width, 56.0), egui::Sense::hover());
        let block = egui::Rect::from_center_size(line.center(), egui::vec2(side, line.height()));
        let heart = egui::Rect::from_center_size(block.right_center() - egui::vec2(20.0, 0.0), egui::vec2(40.0, 40.0));
        let text_width = heart.left() - block.left() - SPACE_S;
        let title = text_line(ui, &song.title, text_width, strong(TEXT_HEADING - 4.0), TEXT, egui::Align::Min);
        let artist = text_line(ui, &song.artist, text_width, font(TEXT_BODY), TEXT_WEAK, egui::Align::Min);
        let title_height = title.size().y;
        ui.painter().galley(block.left_top(), title, TEXT);
        // The artist's name leads to their page.
        let artist_rect = egui::Rect::from_min_size(block.left_top() + egui::vec2(0.0, title_height + 2.0), artist.size());
        let to_artist = ui.interact(artist_rect.expand(6.0), ui.id().with("np-artist"), egui::Sense::click());
        let artist_color = if to_artist.hovered() || to_artist.is_pointer_button_down_on() { TEXT } else { TEXT_WEAK };
        ui.painter().galley(artist_rect.min, artist, artist_color);
        if to_artist.clicked() {
            self.open_artist_of(ctx, &song);
        }
        let hearted = self.hearts.contains(&song.id);
        if ui.interact(heart, ui.id().with("np-heart"), egui::Sense::click()).clicked() {
            self.toggle_heart(ctx, &song.id);
        }
        paint_icon(ui.painter(), if hearted { Icon::Heart } else { Icon::HeartOutline }, heart.center(), 26.0, if hearted { ACCENT } else { TEXT });
        ui.add_space(SPACE_L);
        // The same transport as the desktop bar, in a box as wide as the cover.
        let (area, _) = ui.allocate_exact_size(egui::vec2(width, 110.0), egui::Sense::hover());
        let mut transport = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_center_size(area.center(), egui::vec2(side, area.height()))));
        self.transport_ui(ctx, &mut transport);
        ui.add_space(SPACE_L);
        // Queue, words and (when the server has speakers) cast, spread over the cover's width.
        let echo = self.extensions.echo;
        let buttons = if echo { 3.0 } else { 2.0 };
        let gap = (side - CONTROL * buttons - SPACE_S * (buttons - 1.0)) / (buttons - 1.0);
        ui.horizontal(|ui| {
            ui.add_space((width - side) / 2.0);
            if icon_button(ui, Icon::Queue, t(Key::Queue)).clicked() {
                self.navigate(ctx, View::Queue);
            }
            ui.add_space(gap);
            if icon_button(ui, Icon::Lyrics, t(Key::Lyrics)).clicked() {
                self.navigate(ctx, View::Lyrics);
            }
            if !echo {
                return;
            }
            ui.add_space(gap);
            let cast = icon_button(ui, Icon::Cast, t(Key::PlayOnSpeaker));
            if let Some(speaker) = &self.casting {
                lit_cast(ui, cast.rect);
                // "Spielt auf Echo Küche", centered under the row of buttons.
                let full = ui.max_rect();
                let text = i18n::playing_on(&speaker.name);
                let name = text_line(ui, &text, full.width() - 2.0 * SPACE_L - ICON, font(TEXT_SMALL), ACCENT, egui::Align::Min);
                let total = ICON * 0.8 + SPACE_S + name.size().x;
                let left = full.center().x - total / 2.0;
                let y = cast.rect.bottom() + SPACE_M;
                paint_icon(ui.painter(), Icon::Cast, egui::pos2(left + ICON * 0.4, y + name.size().y / 2.0), ICON * 0.8, ACCENT);
                ui.painter().galley(egui::pos2(left + ICON * 0.8 + SPACE_S, y), name, ACCENT);
            }
            if cast.clicked() {
                self.speakers_open = !self.speakers_open;
                if self.speakers_open {
                    self.load_speakers();
                }
            }
            if self.speakers_open {
                self.speaker_picker(ctx, cast.rect);
            }
        });
    }

    // -- login --------------------------------------------------------------

    fn login_ui(&mut self, ctx: &egui::Context) {
        if is_phone(ctx) {
            // A phone gets the whole screen: no card, the form at the top so the
            // keyboard leaves it visible, room for the status bar.
            egui::CentralPanel::default()
                .frame(surface(BG, egui::Margin { left: 24, right: 24, top: (safe_top() + 40.0) as i8, bottom: 24 }))
                .show(ctx, |ui| {
                    let rect = ctx.screen_rect();
                    glow(ui.painter(), rect.center_top() + egui::vec2(0.0, 120.0), rect.width(), 0.07);
                    egui::ScrollArea::vertical().show(ui, |ui| self.login_form(ui, ctx));
                });
            return;
        }
        egui::CentralPanel::default()
            .frame(surface(BG, egui::Margin::same(0)))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let (center, reach) = (rect.center(), rect.size().max_elem() * 0.6);
                glow(ui.painter(), center, reach, 0.055);
                glow(ui.painter(), center, reach * 0.45, 0.07);
            });
        let card = egui::Frame {
            fill: ELEVATED,
            stroke: stroke(1.0, border()),
            corner_radius: RADIUS_XL,
            shadow: egui::Shadow {
                offset: [0, 24],
                blur: 48,
                spread: 0,
                color: egui::Color32::from_black_alpha(110),
            },
            inner_margin: egui::Margin::same(32),
            ..Default::default()
        };
        egui::Area::new(egui::Id::new("login"))
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                // A short window scrolls the card rather than cutting it off.
                let room = ctx.screen_rect().height() - 2.0 * SPACE_XL - 64.0;
                card.show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(room)
                        .min_scrolled_height(room)
                        .show(ui, |ui| {
                            // On a TV the card follows the focus, e.g. down to Connect.
                            if let Some(rect) = self.tv.as_mut().and_then(|tv| tv.reveal.take()) {
                                ui.scroll_to_rect(rect, Some(egui::Align::Center));
                            }
                            self.login_form(ui, ctx);
                        });
                });
            });
    }

    fn login_form(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.ask_sso(ctx);
        let offered = self.account_offered();
        let width = LOGIN_WIDTH.min(ui.available_width());
        ui.set_width(width);
        ui.spacing_mut().item_spacing = egui::vec2(SPACE_M, 6.0);
        ui.visuals_mut().text_edit_bg_color = Some(SURFACE);

        // Logo and subtitle, both centered.
        let (_, brand) = ui.allocate_space(egui::vec2(width, TEXT_DISPLAY * 1.3));
        let tile = 34.0;
        let width = logo_width(ui.painter(), tile);
        paint_logo(ui.painter(), egui::pos2(brand.center().x - width / 2.0, brand.center().y), tile);
        ui.vertical_centered(|ui| {
            ui.add(egui::Label::new(
                egui::RichText::new(t(Key::ConnectTitle)).color(TEXT_WEAK),
            ));
            if self.tv.is_some() {
                ui.add(egui::Label::new(egui::RichText::new(t(Key::TvTypeHint)).size(TEXT_SMALL).color(text_faint())).wrap());
            }
        });

        let mut submit = false;
        ui.add_space(SPACE_XL);
        submit |= login_field(ui, "Server", &mut self.settings.base, false, "https://music.example.org");
        if offered {
            // The server has one account for everything: that leads, the
            // Navidrome password waits folded underneath.
            ui.add_space(SPACE_S);
            if self.signing_in.is_some() {
                waiting_button(ui, t(Key::WaitingForBrowser), ui.available_width());
                ui.vertical_centered(|ui| {
                    if quiet_link(ui, t(Key::Cancel)).clicked() {
                        auth::cancel();
                        self.signing_in = None;
                    }
                });
            } else if accent_button(ui, None, t(Key::SignInWithAccount), ui.available_width()).clicked() {
                self.start_sign_in(ctx);
            }
            ui.add(egui::Label::new(egui::RichText::new(t(Key::AccountHint)).size(TEXT_SMALL).color(TEXT_WEAK)).wrap());
            self.login_error_box(ui);
            ui.add_space(SPACE_L);
            or_divider(ui);
            ui.add_space(SPACE_S);
            if fold_toggle(ui, t(Key::SignInWithPassword), self.show_password_form) {
                self.show_password_form = !self.show_password_form;
            }
            let mut connect = false;
            if self.show_password_form {
                ui.add_space(SPACE_S);
                connect |= self.password_fields(ui);
                ui.add_space(SPACE_L);
                connect |= outline_button(ui, t(Key::Connect), ui.available_width()).clicked();
            }
            // Return in the server field means the main button.
            if submit && !self.show_password_form && self.signing_in.is_none() {
                self.start_sign_in(ctx);
            }
            submit = connect || (submit && self.show_password_form);
        } else {
            submit |= self.password_fields(ui);
            self.login_error_box(ui);
            ui.add_space(SPACE_XL);
            submit |= accent_button(ui, None, t(Key::Connect), ui.available_width()).clicked();
        }
        if submit {
            // The password form signs in without the account.
            if self.session.active() {
                self.session.set(None);
            }
            self.logged_in = true;
            self.trying_new_login = true;
            self.reconnect_tries = 0;
            self.connect(ctx);
        }
    }

    /// User and password, and the folded gateway: the Navidrome login.
    /// Returns `true` when Enter was pressed in a field.
    fn password_fields(&mut self, ui: &mut egui::Ui) -> bool {
        let mut submit = false;
        let Settings { user, password, headers, basic_user, basic_password, .. } = &mut self.settings;
        ui.columns(2, |halves| {
            submit |= login_field(&mut halves[0], t(Key::User), user, false, t(Key::UserHint));
            submit |= login_field(&mut halves[1], t(Key::Password), password, true, "••••••••");
        });
        // The gateway is rarely needed, so it stays folded until asked for.
        ui.add_space(SPACE_S);
        if fold_toggle(ui, "Gateway (optional)", self.show_gateway) {
            self.show_gateway = !self.show_gateway;
        }
        if self.show_gateway {
            ui.add_space(SPACE_XS);
            submit |= header_editor(ui, headers, t(Key::Headers), true);
            ui.add_space(SPACE_S);
            ui.columns(2, |halves| {
                submit |= login_field(&mut halves[0], t(Key::BasicUser), basic_user, false, "");
                submit |= login_field(&mut halves[1], t(Key::BasicPassword), basic_password, true, "");
            });
        }
        submit
    }

    /// Why the last login failed: in words, and the raw text under it.
    fn login_error_box(&self, ui: &mut egui::Ui) {
        let Some(error) = &self.login_error else { return };
        ui.add_space(SPACE_L);
        egui::Frame {
            fill: DANGER.gamma_multiply(0.14),
            stroke: stroke(1.0, DANGER.gamma_multiply(0.35)),
            corner_radius: RADIUS_M,
            inner_margin: egui::Margin::symmetric(12, 8),
            ..Default::default()
        }
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = SPACE_XS;
            ui.add(egui::Label::new(
                egui::RichText::new(human_error(error)).font(strong(TEXT_BODY)).color(DANGER),
            ));
            ui.add(egui::Label::new(egui::RichText::new(error.clone()).size(TEXT_SMALL).color(TEXT_WEAK)).wrap());
        });
    }

    /// Whether the address in the form offers account login (and this device can use it).
    fn account_offered(&self) -> bool {
        let base = self.settings.base.trim().trim_end_matches('/');
        auth::SUPPORTED
            && self.tv.is_none()
            && self.sso.as_ref().is_some_and(|(asked, sso)| asked == base && sso.is_some())
    }

    /// Ask the server in the form whether it offers account login: at once
    /// for an address filled in already, else once typing paused.
    fn ask_sso(&mut self, ctx: &egui::Context) {
        if !auth::SUPPORTED || self.tv.is_some() {
            return;
        }
        let base = self.settings.base.trim().trim_end_matches('/').to_owned();
        if base == self.sso_asked {
            return;
        }
        let now = ctx.input(|i| i.time);
        let fresh = self.sso_asked.is_empty() && self.sso_typed.0.is_empty();
        if !fresh {
            if self.sso_typed.0 != base {
                self.sso_typed = (base, now);
                ctx.request_repaint_after(std::time::Duration::from_millis(700));
                return;
            }
            if now - self.sso_typed.1 < 0.7 {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(0.7 - (now - self.sso_typed.1)));
                return;
            }
        }
        self.sso_asked = base.clone();
        self.sso_typed = (base.clone(), now);
        let host = base.split_once("://").map_or("", |(_, rest)| rest);
        if !(base.starts_with("https://") || base.starts_with("http://")) || !host.contains('.') {
            self.sso = Some((base, None));
            return;
        }
        self.spawn_free(ctx, move || {
            let sso = auth::probe(&base);
            Msg::Sso(base, sso)
        });
    }

    /// Sign in with the server's account in the browser; the outcome comes
    /// back to `account_events`.
    fn start_sign_in(&mut self, ctx: &egui::Context) {
        let base = self.settings.base.trim().trim_end_matches('/').to_owned();
        let (reply, answer) = channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let _ = reply.send(auth::sign_in(&base));
            repaint.request_repaint();
        });
        self.signing_in = Some(answer);
        self.login_error = None;
    }

    /// The account's news: a sign-in came back from the browser, or the
    /// server refused the refresh token (then it is back to the login, with
    /// a word why).
    fn account_events(&mut self, ctx: &egui::Context) {
        if let Some(answer) = &self.signing_in {
            match answer.try_recv() {
                Ok(outcome) => {
                    self.signing_in = None;
                    match outcome {
                        Ok(signed_in) => {
                            self.session.set(Some(signed_in.account));
                            // Navidrome's name for the account: `u`, and whose playlists are mine.
                            self.settings.user = signed_in.user;
                            self.logged_in = true;
                            self.trying_new_login = true;
                            self.reconnect_tries = 0;
                            self.login_error = None;
                            // Back from the browser: klang in front again.
                            #[cfg(not(any(target_os = "android", target_os = "ios")))]
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                            self.connect(ctx);
                        }
                        Err(auth::Failure::Cancelled) => {}
                        Err(auth::Failure::Error(error)) => self.login_error = Some(error),
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.signing_in = None,
            }
        }
        if self.session.take_expired() {
            self.logged_in = false;
            self.client = None;
            self.reconnect_at = None;
            self.login_error = Some(t(Key::SessionExpired).to_owned());
            self.save_settings();
        }
    }

    // -- sidebar ------------------------------------------------------------

    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("nav")
            .resizable(false)
            .exact_width(SIDEBAR_WIDTH)
            .frame(surface(PANEL, egui::Margin::symmetric(12, 0)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(SPACE_S, SPACE_XS);

                // The logo sits level with the toolbar next to it.
                let (_, brand) = ui.allocate_space(egui::vec2(ui.available_width(), TOP_BAR_HEIGHT));
                let time = dance_time(ui.ctx(), self.playback.playing);
                paint_logo_dancing(ui.painter(), brand.left_center() + egui::vec2(SPACE_S, 0.0), 24.0, time);

                ui.add_space(SPACE_M);
                section_label(ui, t(Key::Library));
                ui.add_space(SPACE_XS);
                let entries = [
                    (Icon::Albums, t(Key::Albums), View::Albums),
                    (Icon::Artists, t(Key::Artists), View::Artists),
                    (Icon::Playlists, "Playlists", View::Playlists),
                    (Icon::Heart, t(Key::Favorites), View::Favorites),
                    (Icon::Download, t(Key::OnThisDevice), View::Downloads),
                ];
                for (icon, label, target) in entries {
                    let selected =
                        std::mem::discriminant(&self.view) == std::mem::discriminant(&target);
                    if nav_entry(ui, Some(icon), None, label, selected) {
                        self.navigate(ctx, target);
                    }
                }

                // Others' public playlists are listed on the Playlists page, not here.
                let me = self.settings.user.clone();
                let playlists: Vec<Playlist> = self.playlists.iter().filter(|playlist| playlist.is_mine(&me)).cloned().collect();
                let recent = self.recent.clone();
                let (ready, view) = (self.ready.playlists, self.view.clone());
                egui::ScrollArea::vertical()
                    .id_salt("nav-playlists")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // What was played from lately, a step back into it.
                        if !recent.is_empty() {
                            ui.add_space(SPACE_L);
                            section_label(ui, t(Key::RecentlyPlayed));
                            ui.add_space(SPACE_XS);
                            for item in recent.iter().take(RECENT_SHOWN) {
                                self.ensure_cover(ctx, &item.cover);
                                let picture = self.textures.get(&item.cover).map(|texture| texture.id());
                                let selected = self.view_key() == recent_view_key(item);
                                if recent_entry(ui, picture, item, selected) {
                                    self.open_recent(ctx, item);
                                }
                            }
                        }
                        ui.add_space(SPACE_L);
                        section_label(ui, t(Key::MyPlaylists));
                        ui.add_space(SPACE_XS);
                        for playlist in &playlists {
                            let selected = matches!(&view, View::Playlist { id, .. } if *id == playlist.id);
                            if nav_entry(ui, None, Some(if selected { ACCENT } else { SURFACE }), &playlist.name, selected) {
                                self.open_playlist(ctx, playlist);
                            }
                        }
                        if ready && playlists.is_empty() {
                            ui.add_space(SPACE_XS);
                            ui.add(egui::Label::new(
                                egui::RichText::new(t(Key::NoPlaylists))
                                    .size(TEXT_SMALL)
                                    .color(text_faint()),
                            ));
                        }
                    });
            });
    }

    // -- toolbar ------------------------------------------------------------

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top")
            .exact_height(TOP_BAR_HEIGHT)
            .frame(surface(BG, egui::Margin { left: 16, right: 16, top: 0, bottom: 0 }))
            .show(ctx, |ui| {
                // History and search on the left; server, status and reload on the right.
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_XS;
                    if history_button(ui, Icon::Back, t(Key::BackShortcut), !self.back.is_empty()).clicked() {
                        self.travel(ctx, -1);
                    }
                    if history_button(ui, Icon::Forward, t(Key::ForwardShortcut), !self.forward.is_empty()).clicked() {
                        self.travel(ctx, 1);
                    }
                    ui.add_space(SPACE_S);
                    self.search_field(ctx, ui);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let gear = history_button(ui, Icon::Settings, t(Key::Settings), true);
                        if gear.clicked() {
                            self.settings_open = !self.settings_open;
                        }
                        if self.settings_open {
                            self.settings_panel(ctx, gear.rect, false);
                        }
                        if icon_button(ui, Icon::Reload, t(Key::Reload)).clicked() {
                            self.refresh(ctx);
                        }
                        self.status_ui(ui);
                    });
                });
            });
    }

    fn search_field(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = SPACE_S;
        ui.visuals_mut().text_edit_bg_color = Some(ELEVATED);
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
            state.corner_radius = BUTTON_RADIUS;
        }

        // Room for the settings button and a gap before it.
        let width = SEARCH_WIDTH.min(ui.available_width() - CONTROL - SPACE_L * 2.0);
        let id = ui.next_auto_id();
        #[cfg(target_os = "ios")]
        let native = native_text::editing(id);
        #[cfg(not(target_os = "ios"))]
        let native = false;
        let mut blank = String::new();
        let hint = if native && !self.search.is_empty() { "" } else { t(Key::SearchHint) };
        let response = ui.add(
            egui::TextEdit::singleline(if native { &mut blank } else { &mut self.search })
                .id(id)
                .interactive(!cfg!(target_os = "ios"))
                .hint_text(hint)
                // The width is the whole field: the text gets what the margins leave.
                .desired_width(width - 46.0)
                .min_size(egui::vec2(width, CONTROL))
                .margin(egui::Margin {
                    left: 34,
                    right: 12,
                    top: 8,
                    bottom: 8,
                }),
        );
        paint_icon(
            ui.painter(),
            Icon::Search,
            response.rect.left_center() + egui::vec2(17.0, 0.0),
            16.0,
            TEXT_WEAK,
        );
        #[cfg(target_os = "ios")]
        let (enter, changed) = {
            let tapped = ui.interact(response.rect, id.with("tap"), egui::Sense::click()).clicked()
                || std::mem::take(&mut self.focus_search);
            let rect = egui::Rect::from_x_y_ranges(response.rect.left() + 34.0..=response.rect.right() - 12.0, response.rect.y_range());
            let outcome = native_text::edit(ui.ctx(), id, rect, &mut self.search, native_text::Kind::Search, tapped);
            (outcome.submitted, outcome.changed)
        };
        #[cfg(not(target_os = "ios"))]
        let (enter, changed) = {
            if std::mem::take(&mut self.focus_search) {
                response.request_focus();
                // A TV's search opens with its keyboard up.
                if let Some(tv) = &mut self.tv {
                    tv.raise_keyboard = true;
                }
            }
            let typed = tv::take_typed(ui, id, &mut self.search, false);
            (response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)), response.changed() || typed)
        };
        if enter {
            self.typed_at = None;
            self.run_search(ctx);
        } else if changed {
            // Search as you type, once the keys pause for a moment.
            self.typed_at = Some(ui.input(|i| i.time));
        }
    }

    fn status_ui(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = SPACE_M;
        if self.loading > 0 {
            ui.add(egui::Spinner::new().size(ICON).color(ACCENT));
        }
        if let Some(status) = &self.status {
            // "Server <version>" is good news; everything else is a failed request,
            // shown in plain words with the raw message on hover.
            if let Some(version) = status.strip_prefix("Server ") {
                self.server_badge(ui, true)
                    .on_hover_text(i18n::connected(version));
            } else {
                egui::Frame {
                    fill: DANGER.gamma_multiply(0.12),
                    corner_radius: PILL,
                    inner_margin: egui::Margin::symmetric(12, 5),
                    ..Default::default()
                }
                .show(ui, |ui| {
                    ui.add(egui::Label::new(
                        egui::RichText::new(human_error(status)).size(TEXT_SMALL).color(DANGER),
                    ))
                })
                .response
                .on_hover_text(status.clone());
            }
        } else {
            self.server_badge(ui, false).on_hover_text(t(Key::Connecting));
        }
    }

    /// The server's host name with a dot: green once it answered.
    fn server_badge(&self, ui: &mut egui::Ui, online: bool) -> egui::Response {
        let host = self
            .settings
            .base
            .split("://")
            .last()
            .unwrap_or_default()
            .split('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        let text = ui.painter().layout_no_wrap(host, font(TEXT_SMALL), TEXT_WEAK);
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(text.size().x + SPACE_M + 8.0, CONTROL),
            egui::Sense::hover(),
        );
        let dot = egui::pos2(rect.left() + 4.0, rect.center().y);
        let green = egui::Color32::from_rgb(92, 214, 140);
        if online {
            ui.painter().circle_filled(dot, 7.0, green.gamma_multiply(0.18));
        }
        ui.painter().circle_filled(dot, 3.5, if online { green } else { SURFACE });
        let label = egui::Rect::from_min_max(egui::pos2(rect.left() + 8.0 + SPACE_S, rect.top()), rect.max);
        galley_in(ui.painter(), label, text, TEXT_WEAK);
        response
    }

    /// A confirmation ("Als Nächstes: …", "Spielt gleich auf Echo Küche")
    /// floats above the player for three seconds and fades out.
    fn toast(&mut self, ctx: &egui::Context, above: f32) {
        let Some(text) = self.notice.clone() else {
            self.notice_at = None;
            return;
        };
        let now = ctx.input(|i| i.time);
        let since = now - *self.notice_at.get_or_insert(now);
        if since > 3.0 {
            self.notice = None;
            self.notice_at = None;
            return;
        }
        // In quickly, out gently.
        let alpha = ((since / 0.15).min(1.0) * ((3.0 - since) / 0.4).min(1.0)) as f32;
        let screen = ctx.screen_rect();
        let bottom = match self.mini_rect {
            Some(mini) if is_phone(ctx) => mini.top(),
            _ => screen.bottom() - PLAYER_BAR_HEIGHT,
        };
        let lift = (1.0 - (since / 0.15).min(1.0) as f32) * 8.0;
        let icon = self.casting.is_some().then_some(Icon::Cast);
        egui::Area::new(egui::Id::new("toast"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(screen.center().x, bottom - above - SPACE_M + lift))
            .show(ctx, |ui| {
                ui.multiply_opacity(alpha);
                egui::Frame {
                    fill: ELEVATED,
                    stroke: stroke(1.0, border()),
                    corner_radius: PILL,
                    inner_margin: egui::Margin { left: if icon.is_some() { 12 } else { 16 }, right: 16, top: 9, bottom: 9 },
                    shadow: egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: egui::Color32::from_black_alpha(110) },
                    ..Default::default()
                }
                .show(ui, |ui| {
                    ui.set_max_width((screen.width() - 48.0).min(420.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = SPACE_S;
                        if let Some(icon) = icon {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(ICON, ICON), egui::Sense::hover());
                            paint_icon(ui.painter(), icon, rect.center(), ICON, ACCENT);
                        }
                        ui.add(egui::Label::new(egui::RichText::new(text).size(TEXT_BODY - 0.5).color(TEXT)).wrap());
                    });
                });
            });
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
    }

    // -- player bar ---------------------------------------------------------

    fn player_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("player")
            .exact_height(PLAYER_BAR_HEIGHT)
            .frame(surface(ELEVATED, egui::Margin::symmetric(24, 0)))
            .show(ctx, |ui| {
                let edge = ui.max_rect().expand2(egui::vec2(24.0, 0.0));
                self.player_rect = Some(edge);
                ui.painter().hline(edge.x_range(), edge.top() + 0.5, stroke(1.0, border()));
                // Track on the left, transport and progress in the middle, the
                // right zone mirrors the left so the middle stays centered.
                let center = (ui.available_width() * 0.42).clamp(230.0, 520.0);
                let mut bar = Bar::new(ui, ui.available_height(), center);
                self.now_playing_ui(ctx, &mut bar.left);
                self.transport_ui(ctx, &mut bar.middle);
                self.extras_ui(ctx, &mut bar.right);
            });
    }

    /// Right end of the player bar: volume, then queue and speakers.
    fn extras_ui(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        self.volume_ui(ui);
        ui.add_space(SPACE_S);
        if self.extensions.echo {
            let mut cast = icon_button(ui, Icon::Cast, t(Key::PlayOnSpeakerAlexa));
            if let Some(speaker) = &self.casting {
                lit_cast(ui, cast.rect);
                cast = cast.on_hover_text(i18n::playing_on(&speaker.name));
            }
            if cast.clicked() {
                self.speakers_open = !self.speakers_open;
                if self.speakers_open {
                    self.load_speakers();
                }
            }
            if self.speakers_open {
                self.speaker_picker(ctx, cast.rect);
            }
        }
        let reading = matches!(self.view, View::Lyrics);
        let words = icon_button(ui, Icon::Lyrics, t(Key::Lyrics));
        if reading {
            ui.painter().circle_filled(words.rect.center_bottom() + egui::vec2(0.0, 1.0), 2.0, ACCENT);
        }
        if words.clicked() {
            if reading {
                self.travel(ctx, -1);
            } else {
                self.navigate(ctx, View::Lyrics);
            }
        }
        let open = matches!(self.view, View::Queue);
        let response = icon_button(ui, Icon::Queue, t(Key::Queue));
        if open {
            ui.painter().circle_filled(response.rect.center_bottom() + egui::vec2(0.0, 1.0), 2.0, ACCENT);
        }
        if response.clicked() {
            if open {
                self.travel(ctx, -1);
            } else {
                self.navigate(ctx, View::Queue);
            }
        }
    }

    /// The settings popup under the gear (`above` it on a TV's rail):
    /// downloads, speakers, sign out.
    fn settings_panel(&mut self, ctx: &egui::Context, anchor: egui::Rect, above: bool) {
        let mut close = false;
        let outside = popover(ctx, "settings", anchor, above, 320.0, |ui| {
            ui.add(egui::Label::new(egui::RichText::new(t(Key::Settings)).font(strong(TEXT_TITLE)).color(TEXT)));
            ui.add_space(SPACE_XS);
            // Fetching what is missing needs the server's klang-requests.
            if self.extensions.requests {
                let before = self.settings.downloads;
                ui.checkbox(&mut self.settings.downloads, t(Key::ShowMissing));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(t(Key::ShowMissingHint))
                            .size(TEXT_SMALL)
                            .color(TEXT_WEAK),
                    )
                    .wrap(),
                );
                if before != self.settings.downloads {
                    self.save_settings();
                    if matches!(self.view, View::Search) {
                        self.run_search(ctx);
                    }
                }
                ui.add_space(SPACE_S);
                ui.separator();
            }
            // The language: the system's unless one is picked; named in both.
            ui.add(egui::Label::new(egui::RichText::new(t(Key::Language)).size(TEXT_SMALL).color(TEXT_WEAK)));
            let before = self.settings.language;
            ui.horizontal(|ui| {
                let language = &mut self.settings.language;
                ui.selectable_value(language, i18n::Choice::System, t(Key::LanguageSystem));
                ui.selectable_value(language, i18n::Choice::En, "English");
                ui.selectable_value(language, i18n::Choice::De, "Deutsch");
            });
            if before != self.settings.language {
                i18n::set(self.settings.language.lang());
                self.save_settings();
            }
            ui.add_space(SPACE_S);
            ui.separator();
            if let Some(account) = self.session.account() {
                let name = if account.name.is_empty() { self.settings.user.clone() } else { account.name };
                ui.add(egui::Label::new(egui::RichText::new(i18n::signed_in_as(&name)).color(TEXT)).wrap());
                // The account's name can differ from Navidrome's (jerematix is jeremy there).
                if !self.settings.user.is_empty() && !self.settings.user.eq_ignore_ascii_case(&name) {
                    ui.add(egui::Label::new(
                        egui::RichText::new(format!("Navidrome: {}", self.settings.user)).size(TEXT_SMALL).color(TEXT_WEAK),
                    ));
                }
                ui.add_space(SPACE_XS);
            }
            if quiet_link(ui, t(Key::Log)).clicked() {
                self.navigate(ctx, View::Log);
                close = true;
            }
            if quiet_link(ui, t(Key::SignOut)).clicked() {
                // Signing out of the account forgets its tokens; the password stays as it was.
                if self.session.active() {
                    self.session.set(None);
                    self.save_settings();
                }
                self.logged_in = false;
                self.client = None;
                close = true;
            }
        });
        if close || outside {
            self.settings_open = false;
        }
    }

    /// Ask the server for the Echos.
    fn load_speakers(&mut self) {
        let Some(client) = self.client.clone() else {
            self.speakers = Some(Err(t(Key::SignInFirst).into()));
            return;
        };
        self.speakers = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Speakers(Echos::new(client).speakers()));
        });
    }

    /// Send the queue from the current song on to `speaker`; this device goes quiet.
    fn cast_to(&mut self, ctx: &egui::Context, speaker: &Speaker) {
        let position = self.queue_position();
        let ids: Vec<String> = match (position, &self.now_playing) {
            (Some(position), _) => self.queue[position..].iter().map(|song| song.id.clone()).collect(),
            // A song the app follows from a speaker, not in its own queue: that song moves.
            (None, Some(song)) => vec![song.id.clone()],
            (None, None) => self.queue.iter().map(|song| song.id.clone()).collect(),
        };
        if ids.is_empty() {
            self.notice = Some(t(Key::PlaySomethingFirst).into());
            return;
        }
        // Pick up where this device is, unless it is at the very start.
        let offset = if self.playback.active { self.playback.position_ms } else { 0 };
        self.send_to_speaker(ctx, speaker, ids, offset);
        self.speakers_open = false;
    }

    fn send_to_speaker(&mut self, ctx: &egui::Context, speaker: &Speaker, ids: Vec<String>, offset_ms: u64) {
        // The pick shows at once, loading, until the speaker plays it: it
        // takes Alexa a few seconds, and until then it reports the song before.
        let now = ctx.input(|i| i.time);
        if let Some(first) = ids.first() {
            self.echo_wanted = Some(Wanted::Song(first.clone()));
            self.echo_first = Some(first.clone());
            self.echo_settle_until = now + SPEAKER_STARTS_WITHIN;
            self.echo_now = Some((first.clone(), offset_ms, now));
            self.echo_paused = false;
        }
        let Some(client) = self.client.clone() else { return };
        if self.playback.active {
            self.player.stop();
        }
        let (tx, speaker) = (self.tx.clone(), speaker.clone());
        self.notice = Some(i18n::sending_to(&speaker.name));
        std::thread::spawn(move || {
            let sent = Echos::new(client).play(&speaker, &ids, offset_ms).map(|_| speaker);
            let _ = tx.send(Msg::Cast(sent));
        });
    }

    /// While an Echo plays: ask it every few seconds what it plays, and show
    /// its song and position as if it played here.
    fn follow_speaker(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if now >= self.echo_poll_at {
            self.echo_poll_at = now + 3.0;
            if let (Some(client), Some(speaker)) = (self.client.clone(), self.casting.clone()) {
                let tx = self.tx.clone();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let report = Echos::new(client).status(&speaker);
                    let _ = tx.send(Msg::EchoStatus(report));
                    ctx.request_repaint();
                });
            }
        }
        if let Some((id, position, at)) = &self.echo_now {
            if self.now_playing.as_ref().is_some_and(|song| song.id == *id) {
                let starting = self.echo_wanted.is_some();
                let still = self.echo_paused || starting;
                let ms = if still { *position } else { position + ((now - at).max(0.0) * 1000.0) as u64 };
                self.playback = Playback {
                    loading: starting,
                    active: true,
                    playing: !still,
                    elapsed: ms / 1000,
                    position_ms: ms,
                };
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }

    /// While this device plays nothing: look every few seconds whether klang
    /// plays on an Echo, so music started by voice shows up here too.
    fn watch_speakers(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if now < self.echo_poll_at {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(self.echo_poll_at - now));
            return;
        }
        self.echo_poll_at = now + 8.0;
        let Some(client) = self.client.clone() else { return };
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Ok(sessions) = Echos::new(client).sessions() {
                let _ = tx.send(Msg::EchoSessions(sessions));
                ctx.request_repaint();
            }
        });
    }

    /// Jump to `seconds` into the song, here or on the speaker that plays it.
    fn seek_to(&mut self, ctx: &egui::Context, seconds: u64) {
        if self.casting.is_none() {
            self.player.seek(seconds);
            return;
        }
        // The Echo restarts the song there (a second or two); the bar moves now.
        let now = ctx.input(|i| i.time);
        if let Some((_, position, at)) = &mut self.echo_now {
            *position = seconds * 1000;
            *at = now;
        }
        self.echo_poll_at = now + 5.0;
        self.echo_settle_until = self.echo_settle_until.max(now + SPEAKER_OBEYS_WITHIN);
        self.speaker_control(Control::Seek(seconds * 1000));
    }

    /// "This phone": the music comes back from the speaker, always, whether the
    /// speaker answers or not. A song that played there goes on here where it
    /// was; the speaker is told to pause and is not followed again while it
    /// plays on (it may not hear the pause, far from home).
    fn take_back(&mut self, ctx: &egui::Context) {
        let Some(speaker) = self.casting.clone() else { return };
        let song = self.now_playing.clone().filter(|_| !self.echo_paused && self.echo_now.is_some());
        let seconds = self.playback.position_ms / 1000;
        self.speaker_control(Control::Pause);
        self.echo_released = Some(speaker.id);
        self.leave_speaker(t(Key::BackHere).into());
        self.playback = Playback::of(&self.player, self.stream_pending);
        if let Some(song) = song {
            self.start_at = Some((song.id.clone(), seconds));
            self.play(ctx, &song);
        }
    }

    /// This device stops playing along with the speaker; `notice` says why.
    fn leave_speaker(&mut self, notice: String) {
        self.casting = None;
        self.echo_paused = false;
        self.echo_now = None;
        self.echo_wanted = None;
        self.echo_first = None;
        self.echo_settle_until = 0.0;
        self.echo_failures = 0;
        self.echo_poll_at = 0.0;
        self.notice = Some(notice);
    }

    /// Tell the speaker music plays on now; quietly, errors go to the status line.
    fn speaker_control(&mut self, control: Control) {
        let (Some(client), Some(speaker)) = (self.client.clone(), self.casting.clone()) else { return };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            if let Err(error) = Echos::new(client).control(&speaker, control) {
                let _ = tx.send(Msg::Cast(Err(error)));
            }
        });
    }

    /// The popup above the speaker button: this device or an Echo.
    fn speaker_picker(&mut self, ctx: &egui::Context, anchor: egui::Rect) {
        let mut close = false;
        let outside = popover(ctx, "speakers", anchor, true, 300.0, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(t(Key::PlayOn)).font(strong(TEXT_TITLE)).color(TEXT)));
                    // This device is always a choice: it takes the music back.
                    let here = self.casting.is_none();
                    let this = if cfg!(any(target_os = "ios", target_os = "android")) { t(Key::ThisPhone) } else { t(Key::ThisComputer) };
                    if speaker_row(ui, this, "klang", here).clicked() {
                        if !here {
                            self.take_back(ctx);
                        }
                        close = true;
                    }
                    match self.speakers.clone() {
                        None => {
                            ui.add(egui::Spinner::new().size(ICON).color(ACCENT));
                        }
                        Some(Err(error)) => {
                            ui.add(egui::Label::new(egui::RichText::new(error).size(TEXT_SMALL).color(DANGER)).wrap());
                            if quiet_link(ui, t(Key::TryAgain)).clicked() {
                                self.load_speakers();
                            }
                        }
                        Some(Ok(found)) if found.is_empty() => {
                            ui.add(egui::Label::new(
                                egui::RichText::new(t(Key::NoSpeakers)).size(TEXT_SMALL).color(TEXT_WEAK),
                            ));
                        }
                        Some(Ok(found)) => {
                            for speaker in &found {
                                let active = self.casting.as_ref().is_some_and(|on| on.id == speaker.id);
                                let kind = if speaker.kind == "alexa" { "Alexa" } else { speaker.kind.as_str() };
                                if speaker_row(ui, &speaker.name, kind, active).clicked() {
                                    self.cast_to(ctx, speaker);
                                }
                            }
                        }
                    }
        });
        if close || outside {
            self.speakers_open = false;
        }
    }

    /// Speaker (click to mute) and a slider, at the right end of the player bar.
    fn volume_ui(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = SPACE_S;
        let width = 96.0f32.min(ui.available_width() - CONTROL - SPACE_S);
        if width < 40.0 {
            return;
        }
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, CONTROL), egui::Sense::click_and_drag());
        let track = egui::Rect::from_center_size(rect.center(), egui::vec2(width, 4.0));
        let hot = response.hovered() || response.dragged();
        if let Some(pointer) = response.interact_pointer_pos() {
            self.volume = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
            self.muted = false;
            self.player.set_volume(self.volume);
        }
        if self.casting.is_some() && (response.drag_stopped() || response.clicked()) {
            self.speaker_control(Control::Volume(self.volume));
        }
        let level = if self.muted { 0.0 } else { self.volume };
        let p = ui.painter();
        p.rect_filled(track, PILL, SURFACE);
        let mut filled = track;
        filled.set_width(track.width() * level);
        p.rect_filled(filled, PILL, if hot { ACCENT } else { TEXT_WEAK });
        if hot {
            p.circle_filled(egui::pos2(filled.right(), track.center().y), 6.0, TEXT);
        }
        let speaker = icon_button(ui, Icon::Volume, if self.muted { t(Key::Unmute) } else { t(Key::Mute) });
        if self.muted || self.volume == 0.0 {
            // A slash through the speaker while it is silent.
            let c = speaker.rect.center();
            ui.painter().line_segment(
                [c + egui::vec2(-8.0, -8.0), c + egui::vec2(8.0, 8.0)],
                stroke(1.5, TEXT_WEAK),
            );
        }
        if speaker.clicked() {
            self.muted = !self.muted;
            self.player.set_volume(if self.muted { 0.0 } else { self.volume });
        }
    }

    fn now_playing_ui(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = SPACE_M;
        let Some(song) = self.now_playing.clone() else {
            self.cover_thumb(ui, "", COVER_THUMB);
            ui.add(egui::Label::new(
                egui::RichText::new(t(Key::NothingPlaying)).color(TEXT_WEAK),
            ));
            return;
        };
        self.ensure_cover(ctx, &song.cover_art);
        self.cover_thumb(ui, &song.cover_art, COVER_THUMB);
        let width = (ui.available_width() - CONTROL - SPACE_M).max(0.0);
        let title_width = ui
            .painter()
            .layout_no_wrap(song.title.clone(), font(TEXT_BODY), TEXT)
            .size()
            .x
            .max(ui.painter().layout_no_wrap(song.artist.clone(), font(TEXT_SMALL), TEXT).size().x);
        stacked_lines(ui, &song.title, &song.artist, title_width.min(width));
        // The heart sits right after the title, as in the track lists.
        let hearted = self.hearts.contains(&song.id);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(CONTROL, CONTROL), egui::Sense::click());
        let color = match (hearted, response.hovered()) {
            (true, _) => ACCENT,
            (false, true) => TEXT,
            (false, false) => TEXT_WEAK,
        };
        paint_icon(ui.painter(), if hearted { Icon::Heart } else { Icon::HeartOutline }, rect.center(), 18.0, color);
        if response
            .on_hover_text(if hearted { t(Key::Unheart) } else { t(Key::Heart) })
            .clicked()
        {
            self.toggle_heart(ctx, &song.id);
        }
    }

    /// Music is coming out: here, or on the speaker it was sent to.
    fn sounding(&self) -> bool {
        match self.casting {
            Some(_) => !self.echo_paused,
            None => self.playback.playing,
        }
    }

    /// Play or pause, on this device or the speaker; a song shown but not
    /// loaded (after a restart) starts.
    fn toggle_play(&mut self, ctx: &egui::Context) {
        let Some(song) = self.now_playing.clone() else { return };
        if self.casting.is_some() {
            self.echo_paused = !self.echo_paused;
            let now = ctx.input(|i| i.time);
            if let Some((_, position, at)) = &mut self.echo_now {
                if self.echo_paused {
                    *position += ((now - *at) * 1000.0) as u64;
                }
                *at = now;
            }
            self.echo_settle_until = self.echo_settle_until.max(now + SPEAKER_OBEYS_WITHIN);
            self.speaker_control(if self.echo_paused { Control::Pause } else { Control::Resume });
        } else if self.playback.active {
            self.player.toggle();
        } else {
            self.play(ctx, &song);
        }
    }

    /// Next (`step` 1) or previous (-1) track, here or on the speaker.
    fn step(&mut self, ctx: &egui::Context, step: isize) {
        if self.casting.is_some() {
            // The Echo has its own queue (and plays on past ours): it skips
            // itself, which takes Alexa a few seconds. The song it goes to
            // shows at once, loading: the next or previous in the app's queue,
            // which the Echo got from here.
            let now = ctx.input(|i| i.time);
            if let Some(current) = self.now_playing.clone() {
                let sent = self.echo_first.is_some();
                let at = self.queue.iter().position(|song| song.id == current.id).filter(|_| sent);
                let first = self.echo_first.as_deref() == Some(current.id.as_str());
                let to = match (step > 0, at) {
                    (true, Some(at)) => self.queue.get(at + 1).cloned(),
                    (false, Some(at)) if !first && at > 0 => self.queue.get(at - 1).cloned(),
                    _ => None,
                };
                if let Some(song) = to {
                    self.now_playing = Some(song.clone());
                    self.echo_now = Some((song.id, 0, now));
                    self.echo_wanted = Some(Wanted::Away(current.id));
                } else if step > 0 {
                    // Past the app's queue: some other song, not known yet.
                    // The bar stands where it is now until then.
                    self.echo_now = Some((current.id.clone(), self.playback.position_ms, now));
                    self.echo_wanted = Some(Wanted::Away(current.id));
                } else {
                    // "Previous" on the first song starts it over.
                    self.echo_now = Some((current.id, 0, now));
                }
                self.echo_paused = false;
                self.echo_settle_until = now + if self.echo_wanted.is_some() { SPEAKER_STARTS_WITHIN } else { SPEAKER_OBEYS_WITHIN };
            }
            self.speaker_control(if step > 0 { Control::Next } else { Control::Previous });
            self.echo_poll_at = now + 2.0;
        } else {
            self.skip(ctx, step);
        }
    }

    /// Previous, play/pause and next over a progress line that seeks on click.
    fn transport_ui(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let area = ui.max_rect();
        let song = self.now_playing.clone();
        let loaded = song.is_some();
        let position = self.queue_position();
        let casting = self.casting.is_some();
        let has_previous = casting || position.is_some_and(|index| index > 0);
        let has_next = casting || position.is_some_and(|index| index + 1 < self.queue.len());

        // Buttons sit a little above the middle to leave room for the line,
        // which only shows while something is loaded.
        let buttons_y = area.center().y - SPACE_M;
        let play = egui::Rect::from_center_size(
            egui::pos2(area.center().x, buttons_y),
            egui::vec2(PLAY_BUTTON, PLAY_BUTTON),
        );
        let response = ui.interact(play, ui.id().with("play"), egui::Sense::click());
        let fill = match (loaded, response.is_pointer_button_down_on(), response.hovered()) {
            (false, _, _) => SURFACE,
            (_, true, _) => accent_pressed(),
            (_, _, true) => accent_hover(),
            _ => ACCENT,
        };
        let p = ui.painter();
        p.circle_filled(play.center(), PLAY_BUTTON / 2.0, fill);
        if self.playback.loading {
            egui::Spinner::new()
                .size(PLAY_BUTTON / 2.0)
                .color(ON_ACCENT)
                .paint_at(ui, play.shrink(PLAY_BUTTON / 4.0));
        } else {
            let icon = if self.sounding() { Icon::Pause } else { Icon::Play };
            paint_icon(p, icon, play.center(), PLAY_BUTTON * 0.5, if loaded { ON_ACCENT } else { text_faint() });
        }
        focus_ring(ui, play, PILL, &response);
        if loaded && response.clicked() {
            self.toggle_play(ctx);
        }

        for (icon, step, enabled) in [(Icon::Previous, -1, has_previous), (Icon::Next, 1, has_next)] {
            let center = play.center() + egui::vec2(step as f32 * (PLAY_BUTTON / 2.0 + SPACE_L + CONTROL / 2.0), 0.0);
            let rect = egui::Rect::from_center_size(center, egui::vec2(CONTROL, CONTROL));
            let response = ui.interact(rect, ui.id().with(("skip", step)), egui::Sense::click());
            let hovered = enabled && response.hovered();
            if hovered {
                ui.painter().circle_filled(center, CONTROL / 2.0, hover_fill());
            }
            let color = match (enabled, hovered) {
                (false, _) => SURFACE,
                (_, true) => TEXT,
                _ => TEXT_WEAK,
            };
            paint_icon(ui.painter(), icon, center, ICON, color);
            if enabled && response.clicked() {
                self.step(ctx, step);
            }
        }

        // Shuffle, left of the skip buttons; lit while it is on.
        let center = play.center() - egui::vec2(PLAY_BUTTON / 2.0 + SPACE_L + CONTROL + SPACE_S + CONTROL / 2.0, 0.0);
        let rect = egui::Rect::from_center_size(center, egui::vec2(CONTROL, CONTROL));
        let response = ui.interact(rect, ui.id().with("shuffle"), egui::Sense::click());
        if response.hovered() {
            ui.painter().circle_filled(center, CONTROL / 2.0, hover_fill());
        }
        let color = match (self.shuffle, response.hovered()) {
            (true, _) => ACCENT,
            (false, true) => TEXT,
            (false, false) => TEXT_WEAK,
        };
        paint_icon(ui.painter(), Icon::Shuffle, center, ICON, color);
        if self.shuffle {
            ui.painter().circle_filled(center + egui::vec2(0.0, ICON / 2.0 + 5.0), 2.0, ACCENT);
        }
        if response
            .on_hover_text(if self.shuffle { t(Key::ShuffleOff) } else { t(Key::ShuffleOn) })
            .clicked()
        {
            self.toggle_shuffle();
        }

        // Elapsed | line | total, dimmed while nothing is loaded so the bar never jumps.
        let line_y = area.center().y + PLAY_BUTTON / 2.0 + 2.0;
        let duration = song.as_ref().map_or(0, |song| song.duration);
        let elapsed = self.playback.elapsed.min(duration);
        let label = |text: String| ui.painter().layout_no_wrap(text, font(TEXT_CAPTION), TEXT_WEAK);
        let (left, right) = if loaded {
            (label(format_duration(elapsed)), label(format_duration(duration)))
        } else {
            (label("0:00".into()), label("–:––".into()))
        };
        let gutter = 40.0;
        let track = egui::Rect::from_min_max(
            egui::pos2(area.left() + gutter, line_y - 2.0),
            egui::pos2(area.right() - gutter, line_y + 2.0),
        );
        let p = ui.painter();
        let weak = if loaded { TEXT_WEAK } else { text_faint() };
        p.galley(egui::pos2(track.left() - SPACE_S - left.size().x, line_y - left.size().y / 2.0), left, weak);
        p.galley(egui::pos2(track.right() + SPACE_S, line_y - right.size().y / 2.0), right, weak);
        let seek = ui.interact(track.expand2(egui::vec2(0.0, 6.0)), ui.id().with("seek"), egui::Sense::click());
        let hot = loaded && seek.hovered();
        p.rect_filled(track, PILL, SURFACE);
        if loaded && duration > 0 {
            let done = elapsed as f32 / duration as f32;
            let mut played = track;
            played.set_width(track.width() * done);
            p.rect_filled(played, PILL, if hot { ACCENT } else { TEXT });
            if hot {
                p.circle_filled(egui::pos2(played.right(), line_y), 6.0, TEXT);
            }
            if seek.clicked() {
                if let Some(pointer) = seek.interact_pointer_pos() {
                    let fraction = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
                    let ctx = ui.ctx().clone();
                    self.seek_to(&ctx, (fraction * duration as f32) as u64);
                }
            }
        }
    }

    // -- content ------------------------------------------------------------

    fn content_panel(&mut self, ctx: &egui::Context) {
        // A TV keeps 5 % clear on every side; its player has no scrolling.
        let screen = ctx.screen_rect();
        let (outer, inner) = match &self.tv {
            Some(_) => {
                let (side, top) = ((screen.width() * 0.05).round() as i8, (screen.height() * 0.05).round() as i8);
                let left = if matches!(self.view, View::NowPlaying) { side } else { 0 };
                (egui::Margin { left, right: side - 8, top, bottom: top }, egui::Margin { left: 16, right: 8, top: 8, bottom: 24 })
            }
            None => {
                let side = if is_phone(ctx) { 16 } else { 24 };
                (egui::Margin { right: SPACE_S as i8, ..Default::default() }, egui::Margin { left: side, right: side, top: 16, bottom: 32 })
            }
        };
        egui::CentralPanel::default()
            .frame(surface(BG, outer))
            .show(ctx, |ui| {
                if self.tv.is_some() && matches!(self.view, View::NowPlaying) {
                    self.tv_now_playing(ctx, ui);
                    return;
                }
                // The phone's player fits the screen: nothing to scroll there.
                let fixed = is_phone(ctx) && matches!(self.view, View::NowPlaying);
                self.page_height = ui.available_height() - f32::from(inner.top) - f32::from(inner.bottom);
                egui::ScrollArea::vertical()
                    .id_salt(self.view_key())
                    .auto_shrink([false, false])
                    .scroll_source(if fixed { egui::scroll_area::ScrollSource::NONE } else { egui::scroll_area::ScrollSource::ALL })
                    .show(ui, |ui| {
                        // The D-pad moved the focus out of view: bring it in.
                        if let Some(rect) = self.tv.as_mut().and_then(|tv| tv.reveal.take()) {
                            ui.scroll_to_rect(rect, Some(egui::Align::Center));
                        }
                        ui.spacing_mut().item_spacing = egui::vec2(SPACE_S, SPACE_S);
                        surface(egui::Color32::TRANSPARENT, inner).show(ui, |ui| self.content(ctx, ui));
                    });
            });
    }

    fn content(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let view = self.view.clone();
        match &view {
            View::Albums => {
                // The phone has no sidebar: what was played lately leads its first tab.
                if is_phone(ctx) && !self.recent.is_empty() {
                    self.recent_strip(ctx, ui);
                }
                view_heading(ui, t(Key::Albums), (!self.albums.is_empty()).then(|| self.albums.len().to_string()));
                self.album_grid(ctx, ui);
            }
            View::Artists => {
                view_heading(ui, t(Key::Artists), (!self.artists.is_empty()).then(|| self.artists.len().to_string()));
                self.artist_list(ctx, ui);
            }
            View::Playlists => {
                view_heading(ui, "Playlists", (!self.playlists.is_empty()).then(|| self.playlists.len().to_string()));
                self.playlist_grid(ctx, ui);
                if !self.podcasts.is_empty() {
                    ui.add_space(SPACE_XL);
                    section_heading(ui, t(Key::Podcasts));
                    ui.add_space(SPACE_S);
                    let podcasts = self.podcasts.clone();
                    self.podcast_tiles(ctx, ui, &podcasts);
                }
            }
            View::Search => {
                // A TV has no top bar: the field leads the page.
                if self.tv.is_some() {
                    ui.horizontal(|ui| self.search_field(ctx, ui));
                    ui.add_space(SPACE_L);
                }
                self.search_view(ctx, ui);
            }
            View::Downloads => self.downloads_view(ctx, ui),
            View::Log => self.log_view(ctx, ui),
            View::Lyrics => self.lyrics_view(ctx, ui),
            View::CatalogueArtist { .. } => self.catalogue_artist_view(ctx, ui),
            View::CatalogueAlbum { .. } => self.catalogue_album_view(ctx, ui),
            View::Queue => self.queue_view(ctx, ui),
            View::Podcast { .. } => self.podcast_view(ctx, ui),
            View::NowPlaying => self.now_playing_view(ctx, ui),
            View::Favorites => {
                let count = self.ready.songs.then(|| self.songs.len().to_string());
                view_heading(ui, t(Key::Favorites), count);
                let songs = self.songs.clone();
                if songs.is_empty() {
                    list_state(
                        ui,
                        self.ready.songs,
                        Icon::HeartOutline,
                        t(Key::LoadingFavorites),
                        t(Key::NoHearts),
                    );
                } else {
                    self.play_buttons(ctx, ui, &songs);
                    ui.add_space(SPACE_L);
                    self.song_list(ctx, ui, &songs, Columns::BOTH);
                }
            }
            View::ArtistAlbums { id, name } => {
                let artist = Artist {
                    id: id.clone(),
                    name: name.clone(),
                    album_count: 0,
                };
                self.artist_view(ctx, ui, &artist);
            }
            View::Album { .. } => self.album_view(ctx, ui),
            View::Playlist { id, name } => self.playlist_view(ctx, ui, id, name),
        }
    }

    /// Artist page. With a photo: a wide hero of it fading into the page, the
    /// name large over its lower edge. Without: their first cover as avatar.
    fn artist_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, artist: &Artist) {
        let name = artist.name.as_str();
        let albums = self.artist_albums.clone();
        let photo_key = artist_image_key(artist);
        self.ensure_cover(ctx, &photo_key);
        let cover = albums.first().map(|album| album.cover_art.clone()).unwrap_or_default();
        self.ensure_cover(ctx, &cover);
        let photo = self.textures.get(&photo_key).map(|texture| (texture.id(), texture.size_vec2()));
        let count = self.ready.artist_albums.then(|| i18n::albums(albums.len()));

        if let Some((texture, size)) = photo {
            self.artist_hero(ui, texture, size, &photo_key, name, count.as_deref());
        } else {
            if let Some(tint) = self.tints.get(&cover).copied() {
                header_glow(ui, tint, HEADER_AVATAR);
            }
            let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), HEADER_AVATAR));
            let avatar = egui::Rect::from_min_size(rect.min, egui::vec2(HEADER_AVATAR, HEADER_AVATAR));
            match self.textures.get(&cover) {
                Some(texture) => {
                    let round = egui::CornerRadius::same((HEADER_AVATAR / 2.0) as u8);
                    ui.painter().add(
                        egui::Shadow {
                            offset: [0, 10],
                            blur: 28,
                            spread: 0,
                            color: egui::Color32::from_black_alpha(110),
                        }
                        .as_shape(avatar, round),
                    );
                    paint_round_picture(ui, texture.id(), avatar.center(), HEADER_AVATAR / 2.0);
                }
                None => paint_avatar(ui.painter(), avatar.center(), HEADER_AVATAR / 2.0, name),
            }
            let p = ui.painter();
            let left = avatar.right() + SPACE_XL;
            let eyebrow = p.layout_no_wrap(t(Key::ArtistCaps).to_owned(), strong(TEXT_CAPTION), ACCENT);
            let title = p.layout_no_wrap(name.to_owned(), strong(TEXT_DISPLAY), TEXT);
            let count = count.map(|count| p.layout_no_wrap(count, font(TEXT_SMALL + 0.5), TEXT_WEAK));
            let block = eyebrow.size().y + SPACE_XS + title.size().y + count.as_ref().map_or(0.0, |count| count.size().y + SPACE_XS);
            let mut y = rect.center().y - block / 2.0;
            for (galley, color) in [(eyebrow, ACCENT), (title, TEXT)] {
                let height = galley.size().y;
                p.galley(egui::pos2(left, y), galley, color);
                y += height + SPACE_XS;
            }
            if let Some(count) = count {
                p.galley(egui::pos2(left, y), count, TEXT_WEAK);
            }
        }
        ui.add_space(SPACE_L);
        self.artist_shuffle_button(ctx, ui, artist);
        ui.add_space(SPACE_XL);
        // Their best-known songs first, as a short list to play from.
        // Until they are known, placeholder rows keep their place, so the
        // albums do not jump down when they arrive.
        let top = self.artist_top.clone();
        if !self.artist_top_ready {
            section_heading(ui, t(Key::Popular));
            skeleton_songs(ui, TOP_SONGS, Columns { artist: false, album: true });
            ui.add_space(SPACE_XL);
            section_heading(ui, t(Key::Albums));
        } else if !top.is_empty() {
            section_heading(ui, t(Key::Popular));
            // Only the first few show; a play goes on with the rest.
            self.song_list_first(ctx, ui, &top, TOP_SONGS, Columns { artist: false, album: true });
            ui.add_space(SPACE_XL);
            section_heading(ui, t(Key::Albums));
        }
        if albums.is_empty() {
            list_state(ui, self.ready.artist_albums, Icon::Albums, t(Key::LoadingAlbums), t(Key::NoAlbums));
            return;
        }
        // On an artist's own page the year says more than their name again.
        self.album_tiles(ctx, ui, &albums, true);
        self.artist_catalogue_more(ctx, ui, name, &albums);
    }

    /// "Zufällig abspielen" on an artist's page, as on Spotify: every song of
    /// every album and single of theirs in the library, shuffled, as one queue.
    fn artist_shuffle_button(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, artist: &Artist) {
        if self.artist_shuffle.as_deref() == Some(artist.id.as_str()) {
            waiting_button(ui, t(Key::GatheringSongs), 220.0);
            return;
        }
        if accent_button(ui, Some(Icon::Shuffle), t(Key::ShuffleArtist), 220.0).clicked() {
            self.shuffle_artist(ctx, artist);
        }
    }

    /// Gather the artist's songs from the server; they play shuffled when they arrive.
    fn shuffle_artist(&mut self, ctx: &egui::Context, artist: &Artist) {
        if artist.id.is_empty() {
            return;
        }
        if self.client.is_none() {
            self.status = Some(t(Key::NotConnected).into());
            return;
        }
        self.artist_shuffle = Some(artist.id.clone());
        let id = artist.id.clone();
        self.spawn(ctx, move |client| Msg::ArtistSongs(id.clone(), client.artist_songs(&id)));
    }

    /// Every song of the catalogue album is in the library already.
    fn album_on_server(&self, id: u64) -> bool {
        self.catalogue_tracklists.get(&id).is_some_and(|songs| {
            !songs.is_empty() && songs.iter().all(|(artist, title)| self.catalogue_library.contains_key(&wish_key(artist, title)))
        })
    }

    /// Below a library artist: their songs and releases the server does not
    /// have yet, from the catalogue, so the page feels complete.
    fn artist_catalogue_more(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, name: &str, albums: &[Album]) {
        if !self.settings.downloads {
            return;
        }
        let Some(page) = self.catalogue_artist.clone().filter(|page| api::same_release(&page.name, name) || page.name.eq_ignore_ascii_case(name)) else {
            return;
        };
        let top: Vec<CatalogueTrack> = page
            .top
            .iter()
            .filter(|track| !self.catalogue_library.contains_key(&wish_key(&track.artist, &track.title)))
            .cloned()
            .collect();
        let (here, missing): (Vec<&api::CatalogueAlbum>, Vec<&api::CatalogueAlbum>) = page
            .albums
            .iter()
            .filter(|album| !albums.iter().any(|have| same_release(&have.name, &album.title)))
            .partition(|album| self.album_on_server(album.id));
        // Albums the server has song by song (in playlists, not as an album
        // of their own) sit with the others, not under "not on your server".
        if !here.is_empty() {
            ui.add_space(SPACE_XL);
            let card = tile_width(ui.available_width(), SPACE_L, 150.0, 220.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(SPACE_L, SPACE_XL);
                for album in here {
                    let cover = format!("{URL_PICTURE}{}", album.cover);
                    self.ensure_cover(ctx, &cover);
                    let id = format!("dz-album-{}", album.id);
                    if self.tile(ui, &id, &cover, &album.title, &album.year, card, false, false) != TileAction::None {
                        self.navigate(ctx, View::CatalogueAlbum { id: album.id, title: album.title.clone() });
                    }
                }
            });
        }
        if top.is_empty() && missing.is_empty() {
            return;
        }
        ui.add_space(SPACE_XL);
        ui.horizontal_wrapped(|ui| {
            section_heading(ui, t(Key::MoreInCatalogue));
            ui.add(egui::Label::new(egui::RichText::new(t(Key::NotOnServer)).size(TEXT_SMALL).color(TEXT_WEAK)));
        });
        let key = wish_key(&page.name, "");
        if self.extensions.requests && !self.wishes.get(&key).is_some_and(|wish| wish.pending() || wish.state == "done") {
            ui.add_space(SPACE_S);
            if accent_button(ui, Some(Icon::Download), t(Key::GetAllAlbums), 200.0).clicked() {
                self.send_wish(ctx, &page.name, None, "");
            }
        }
        if !top.is_empty() {
            ui.add_space(SPACE_M);
            self.catalogue_tracks(ctx, ui, &top, true);
        }
        if !missing.is_empty() {
            ui.add_space(SPACE_L);
            let card = tile_width(ui.available_width(), SPACE_L, 150.0, 220.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(SPACE_L, SPACE_XL);
                for album in missing {
                    let cover = format!("{URL_PICTURE}{}", album.cover);
                    self.ensure_cover(ctx, &cover);
                    let second = if album.year.is_empty() { t(Key::InCatalogue).to_owned() } else { i18n::year_in_catalogue(&album.year) };
                    let id = format!("dz-album-{}", album.id);
                    if self.tile(ui, &id, &cover, &album.title, &second, card, false, false) != TileAction::None {
                        self.navigate(ctx, View::CatalogueAlbum { id: album.id, title: album.title.clone() });
                    }
                }
            });
        }
    }

    /// The artist's photo across the whole content width, cropped to fill,
    /// darkening into the page; eyebrow, name and count sit on its lower edge.
    fn artist_hero(
        &self,
        ui: &mut egui::Ui,
        texture: egui::TextureId,
        size: egui::Vec2,
        key: &str,
        name: &str,
        count: Option<&str>,
    ) {
        let clip = ui.clip_rect();
        let top = ui.cursor().top() - SPACE_L;
        let hero = egui::Rect::from_min_max(egui::pos2(clip.left(), top), egui::pos2(clip.right(), top + ARTIST_HERO));
        // Cover-fit: the band of the photo with the hero's aspect, a little
        // above center where faces usually are.
        let (aspect, photo) = (hero.width() / hero.height(), size.x / size.y.max(1.0));
        let uv = if photo > aspect {
            let w = aspect / photo;
            egui::Rect::from_min_max(egui::pos2((1.0 - w) / 2.0, 0.0), egui::pos2((1.0 + w) / 2.0, 1.0))
        } else {
            let h = photo / aspect;
            let y = ((1.0 - h) * 0.35).max(0.0);
            egui::Rect::from_min_max(egui::pos2(0.0, y), egui::pos2(1.0, y + h))
        };
        let p = ui.painter();
        p.image(texture, hero, uv, egui::Color32::from_gray(200));
        // Fade to the page at the bottom, and a little shade at the top for the bar.
        let mut mesh = egui::Mesh::default();
        let band = |mesh: &mut egui::Mesh, from: f32, to: f32, a: egui::Color32, b: egui::Color32| {
            let base = mesh.vertices.len() as u32;
            let (y0, y1) = (egui::lerp(hero.y_range(), from), egui::lerp(hero.y_range(), to));
            mesh.colored_vertex(egui::pos2(hero.left(), y0), a);
            mesh.colored_vertex(egui::pos2(hero.right(), y0), a);
            mesh.colored_vertex(egui::pos2(hero.right(), y1), b);
            mesh.colored_vertex(egui::pos2(hero.left(), y1), b);
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        };
        band(&mut mesh, 0.0, 0.35, BG.gamma_multiply(0.55), egui::Color32::TRANSPARENT);
        band(&mut mesh, 0.35, 1.0, egui::Color32::TRANSPARENT, BG);
        if let Some(tint) = self.tints.get(key) {
            band(&mut mesh, 0.0, 1.0, tint.gamma_multiply(0.12), egui::Color32::TRANSPARENT);
        }
        p.add(egui::Shape::mesh(mesh));

        let left = ui.max_rect().left();
        let title = p.layout_no_wrap(name.to_owned(), strong(ARTIST_NAME), TEXT);
        let eyebrow = p.layout_no_wrap(t(Key::ArtistCaps).to_owned(), strong(TEXT_CAPTION), ACCENT);
        let count = count.map(|count| p.layout_no_wrap(count.to_owned(), font(TEXT_BODY), TEXT));
        let mut y = hero.bottom() - SPACE_L - count.as_ref().map_or(0.0, |count| count.size().y + SPACE_XS);
        if let Some(count) = count {
            p.galley(egui::pos2(left, y + SPACE_XS), count, TEXT);
        }
        y -= title.size().y;
        p.galley(egui::pos2(left, y), title, TEXT);
        p.galley(egui::pos2(left, y - eyebrow.size().y), eyebrow, ACCENT);
        ui.allocate_space(egui::vec2(ui.available_width(), hero.bottom() - ui.cursor().top()));
    }

    /// Below the library's results: what the catalogue has that the library
    /// does not, each with a button to fetch it to the server.
    fn catalogue_section(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, mine: &SearchHit) {
        let Some(catalogue) = self.catalogue.clone() else {
            return;
        };
        let have: HashSet<String> = mine.songs.iter().map(|song| wish_key(&song.artist, &song.title)).collect();
        let known: HashSet<String> = mine.artists.iter().map(|artist| wish_key(&artist.name, "")).collect();
        let tracks: Vec<CatalogueTrack> = catalogue
            .tracks
            .into_iter()
            .filter(|track| !have.contains(&wish_key(&track.artist, &track.title)))
            .collect();
        let artists: Vec<CatalogueArtist> = catalogue
            .artists
            .into_iter()
            .filter(|artist| !known.contains(&wish_key(&artist.name, "")))
            .collect();
        if tracks.is_empty() && artists.is_empty() {
            return;
        }
        ui.add_space(SPACE_XL);
        // Wrapped: on a narrow phone the note goes under the heading instead
        // of making the whole column wider than the screen.
        ui.horizontal_wrapped(|ui| {
            section_heading(ui, t(Key::InCatalogue));
            let note = if self.extensions.requests { t(Key::NotOnServerOnRequest) } else { t(Key::NotOnServer) };
            ui.add(egui::Label::new(egui::RichText::new(note).size(TEXT_SMALL).color(TEXT_WEAK)));
        });
        ui.add_space(SPACE_XS);
        for artist in &artists {
            let key = wish_key(&artist.name, "");
            let picture = format!("{URL_PICTURE}{}", artist.picture);
            self.ensure_cover(ctx, &picture);
            let texture = self.textures.get(&picture).map(|t| t.id());
            let fans = if artist.fans >= 1000 {
                format!("{} · {}", t(Key::Artist), i18n::fans(artist.fans / 1000))
            } else {
                t(Key::Artist).to_owned()
            };
            match catalogue_row(ui, texture, true, &artist.name, &fans, "", 0, self.wishes.get(&key), t(Key::GetAllAlbums), false, self.extensions.requests) {
                CatalogueTap::Action if self.extensions.requests => self.send_wish(ctx, &artist.name, None, ""),
                CatalogueTap::Action => {}
                CatalogueTap::Open => self.navigate(ctx, View::CatalogueArtist { id: artist.id, name: artist.name.clone() }),
                CatalogueTap::None => {}
            }
        }
        self.catalogue_tracks(ctx, ui, &tracks, true);
    }

    /// Catalogue tracks as rows. What the library has already plays right
    /// away; the rest is fetched to the server on a tap (and plays once it is
    /// there, when the row itself was tapped).
    fn catalogue_tracks(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, tracks: &[CatalogueTrack], show_album: bool) {
        for track in tracks {
            let key = wish_key(&track.artist, &track.title);
            let picture = format!("{URL_PICTURE}{}", track.cover);
            self.ensure_cover(ctx, &picture);
            let texture = self.textures.get(&picture).map(|t| t.id());
            let here = self.catalogue_library.get(&key).cloned();
            let album = if show_album { track.album.as_str() } else { "" };
            let can_wish = self.extensions.requests;
            match catalogue_row(ui, texture, false, &track.title, &track.artist, album, track.duration, self.wishes.get(&key), t(Key::Get), here.is_some(), can_wish) {
                CatalogueTap::None => {}
                // What the server has plays, from the button or the row.
                _ if here.is_some() => {
                    if let Some(song) = here {
                        self.play_from(ctx, std::slice::from_ref(&song), 0);
                    }
                }
                // Only the button fetches (a stray tap while scrolling must
                // not start a download); it plays once it is on the server.
                CatalogueTap::Action => {
                    if can_wish && !self.wishes.get(&key).is_some_and(|wish| wish.pending() || wish.state == "done") {
                        self.send_wish(ctx, &track.artist, Some(&track.title), &track.album);
                        self.play_on_arrival = Some(key.clone());
                        self.notice = Some(i18n::fetching_then_play(&track.title));
                    }
                }
                // The row opens its album.
                CatalogueTap::Open => {
                    let open = matches!(&self.view, View::CatalogueAlbum { id, .. } if *id == track.album_id);
                    if track.album_id != 0 && !open {
                        self.navigate(ctx, View::CatalogueAlbum { id: track.album_id, title: track.album.clone() });
                    }
                }
            }
        }
    }

    fn load_library_of(&mut self, ctx: &egui::Context, artist: &str) {
        if artist.is_empty() {
            return;
        }
        let artist = artist.to_owned();
        self.spawn(ctx, move |client| Msg::LibraryOf(client.library_songs_of(&artist).unwrap_or_default()));
    }

    fn catalogue_artist_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let View::CatalogueArtist { name, .. } = self.view.clone() else { return };
        let Some(page) = self.catalogue_artist.clone() else {
            view_heading(ui, &name, None);
            loading_state(ui, t(Key::LoadingCatalogue));
            return;
        };
        let picture = format!("{URL_PICTURE}{}", page.picture);
        self.ensure_cover(ctx, &picture);
        // Picture, name, fans and t(Key::GetAllAlbums), centered on a phone.
        let compact = ui.available_width() < NARROW;
        let layout = if compact { egui::Layout::top_down(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
        ui.with_layout(layout, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(SPACE_XL, SPACE_S);
            let size = if compact { 148.0 } else { 168.0 };
            let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
            match self.textures.get(&picture).map(|t| t.id()) {
                Some(texture) => paint_round_picture(ui, texture, rect.center(), size / 2.0),
                None => paint_avatar(ui.painter(), rect.center(), size / 2.0, &page.name),
            }
            let column = if compact { egui::Layout::top_down(egui::Align::Center) } else { egui::Layout::top_down(egui::Align::Min) };
            ui.with_layout(column, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(t(Key::ArtistInCatalogue)).font(strong(TEXT_CAPTION)).color(ACCENT)));
                ui.add(egui::Label::new(egui::RichText::new(&page.name).font(strong(if compact { TEXT_HEADING } else { TEXT_DISPLAY })).color(TEXT)));
                let mut meta = i18n::releases(page.albums.len());
                if page.fans >= 1000 {
                    meta.push_str(&format!(" · {}", i18n::fans(page.fans / 1000)));
                }
                ui.add(egui::Label::new(egui::RichText::new(meta).size(TEXT_SMALL + 0.5).color(TEXT_WEAK)));
                ui.add_space(SPACE_S);
                let key = wish_key(&page.name, "");
                match self.wishes.get(&key) {
                    _ if !self.extensions.requests => {}
                    Some(wish) if wish.pending() || wish.state == "done" => {
                        ui.add(egui::Label::new(egui::RichText::new(t(Key::LidarrAll)).size(TEXT_SMALL).color(ACCENT)));
                    }
                    _ => {
                        if accent_button(ui, Some(Icon::Download), t(Key::GetAllAlbums), 200.0).clicked() {
                            self.send_wish(ctx, &page.name, None, "");
                        }
                    }
                }
            });
        });
        ui.add_space(SPACE_XL);
        if !page.top.is_empty() {
            section_heading(ui, t(Key::Popular));
            ui.add_space(SPACE_XS);
            self.catalogue_tracks(ctx, ui, &page.top, true);
            ui.add_space(SPACE_XL);
        }
        if !page.albums.is_empty() {
            section_heading(ui, t(Key::Albums));
            ui.add_space(SPACE_S);
            let card = tile_width(ui.available_width(), SPACE_L, 150.0, 220.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(SPACE_L, SPACE_XL);
                for album in &page.albums {
                    let cover = format!("{URL_PICTURE}{}", album.cover);
                    self.ensure_cover(ctx, &cover);
                    let kind = match album.kind.as_str() {
                        "single" => "Single",
                        "ep" => "EP",
                        "compile" => "Compilation",
                        _ => "Album",
                    };
                    let second = if album.year.is_empty() { kind.to_owned() } else { format!("{} · {kind}", album.year) };
                    let id = format!("dz-album-{}", album.id);
                    if self.tile(ui, &id, &cover, &album.title, &second, card, false, false) != TileAction::None {
                        self.navigate(ctx, View::CatalogueAlbum { id: album.id, title: album.title.clone() });
                    }
                }
            });
        }
    }

    fn catalogue_album_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let View::CatalogueAlbum { title, .. } = self.view.clone() else { return };
        let Some(page) = self.catalogue_album.clone() else {
            view_heading(ui, &title, None);
            loading_state(ui, t(Key::LoadingCatalogue));
            return;
        };
        let cover = format!("{URL_PICTURE}{}", page.album.cover);
        self.ensure_cover(ctx, &cover);
        let compact = ui.available_width() < NARROW;
        let layout = if compact { egui::Layout::top_down(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
        let here = page.tracks.iter().filter(|t| self.catalogue_library.contains_key(&wish_key(&t.artist, &t.title))).count();
        ui.with_layout(layout, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(SPACE_XL, SPACE_S);
            let size = if compact { 200.0 } else { HEADER_COVER };
            let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
            self.paint_cover(ui, &cover, rect, RADIUS_M);
            let column = if compact { egui::Layout::top_down(egui::Align::Center) } else { egui::Layout::top_down(egui::Align::Min) };
            ui.with_layout(column, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(t(Key::AlbumInCatalogue)).font(strong(TEXT_CAPTION)).color(ACCENT)));
                ui.add(egui::Label::new(egui::RichText::new(&page.album.title).font(strong(if compact { TEXT_HEADING } else { TEXT_DISPLAY })).color(TEXT)));
                let artist = ui.add(egui::Label::new(egui::RichText::new(&page.album.artist).size(TEXT_SMALL + 0.5).color(TEXT)).sense(egui::Sense::click()));
                if artist.clicked() && page.artist_id != 0 {
                    self.navigate(ctx, View::CatalogueArtist { id: page.artist_id, name: page.album.artist.clone() });
                }
                let mut meta = i18n::tracks(page.tracks.len());
                if !page.album.year.is_empty() {
                    meta = format!("{} · {meta}", page.album.year);
                }
                if here > 0 {
                    meta.push_str(&i18n::already_on_server(here));
                }
                ui.add(egui::Label::new(egui::RichText::new(meta).size(TEXT_SMALL).color(TEXT_WEAK)));
                ui.add_space(SPACE_S);
                let missing: Vec<CatalogueTrack> = page
                    .tracks
                    .iter()
                    .filter(|t| {
                        let key = wish_key(&t.artist, &t.title);
                        !self.catalogue_library.contains_key(&key) && !self.wishes.contains_key(&key)
                    })
                    .cloned()
                    .collect();
                if self.extensions.requests && !missing.is_empty() && accent_button(ui, Some(Icon::Download), t(Key::GetAlbum), 180.0).clicked() {
                    for track in &missing {
                        self.send_wish(ctx, &track.artist, Some(&track.title), &track.album);
                    }
                }
            });
        });
        ui.add_space(SPACE_XL);
        self.catalogue_tracks(ctx, ui, &page.tracks, false);
    }

    /// Ask the server for a track or (without `title`) all of an artist's albums.
    fn send_wish(&mut self, ctx: &egui::Context, artist: &str, title: Option<&str>, album: &str) {
        let key = wish_key(artist, title.unwrap_or_default());
        self.wishes.insert(
            key.clone(),
            Request {
                state: "queued".into(),
                ..Default::default()
            },
        );
        let (artist, title, album) = (artist.to_owned(), title.map(str::to_owned), album.to_owned());
        self.spawn(ctx, move |client| Msg::Wished(key, client.wish(&artist, title.as_deref(), &album)));
    }

    /// t(Key::RecentlyPlayed) as a row of covers that scrolls sideways.
    fn recent_strip(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        section_heading(ui, t(Key::RecentlyPlayed));
        let recent = self.recent.clone();
        egui::ScrollArea::horizontal().id_salt("recent-strip").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = SPACE_M;
                for item in recent.iter().take(12) {
                    self.ensure_cover(ctx, &item.cover);
                    let side = 112.0;
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side + 40.0), egui::Sense::click());
                    let cover = egui::Rect::from_min_size(rect.min, egui::vec2(side, side));
                    let round = item.kind == "artist";
                    let radius = if round { egui::CornerRadius::same(56) } else { RADIUS_M };
                    match (item.kind.as_str(), self.textures.get(&item.cover)) {
                        ("favorites", _) => {
                            ui.painter().rect_filled(cover, radius, accent_tint(0.25));
                            paint_icon(ui.painter(), Icon::Heart, cover.center(), 40.0, ACCENT);
                        }
                        (_, Some(texture)) => {
                            egui::Image::new(egui::load::SizedTexture::new(texture.id(), cover.size()))
                                .corner_radius(radius)
                                .paint_at(ui, cover);
                        }
                        _ => {
                            ui.painter().rect_filled(cover, radius, ELEVATED);
                        }
                    }
                    let shown = if item.kind == "favorites" { t(Key::Favorites) } else { item.name.as_str() };
                    let name = text_line(ui, shown, side, strong(TEXT_SMALL + 0.5), TEXT, egui::Align::Min);
                    ui.painter().galley(cover.left_bottom() + egui::vec2(0.0, SPACE_S), name, TEXT);
                    if response.clicked() {
                        self.open_recent(ctx, item);
                    }
                }
            });
        });
        ui.add_space(SPACE_L);
    }

    fn album_grid(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let albums = self.albums.clone();
        if albums.is_empty() {
            list_state(
                ui,
                self.ready.albums,
                Icon::Albums,
                t(Key::LoadingAlbums),
                t(Key::NoAlbums),
            );
            return;
        }
        self.album_tiles(ctx, ui, &albums, false);
    }

    /// A grid of album covers that fills the width.
    /// `years` puts the year under each title instead of the artist.
    fn album_tiles(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, albums: &[Album], years: bool) {
        let card = tile_width(ui.available_width(), SPACE_L, self.tile_ideal(), 240.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(SPACE_L, SPACE_XL);
            for album in albums {
                self.ensure_cover(ctx, &album.cover_art);
                let second = match (years, album.year) {
                    (true, Some(year)) => year.to_string(),
                    (true, None) => String::new(),
                    (false, _) => album.artist.clone(),
                };
                let action = self.tile(
                    ui,
                    &album.id,
                    &album.cover_art,
                    &album.name,
                    &second,
                    card,
                    true,
                    self.now_playing
                        .as_ref()
                        .is_some_and(|now| now.album == album.name && !album.name.starts_with('[')),
                );
                match action {
                    TileAction::Play => self.open_album(ctx, album, true),
                    TileAction::Open => self.open_album(ctx, album, false),
                    TileAction::None => {}
                }
            }
        });
    }

    /// How wide a cover tile would like to be: four or five to a row on a TV.
    fn tile_ideal(&self) -> f32 {
        if self.tv.is_some() { 128.0 } else { 176.0 }
    }

    /// Mine first, then a section per other owner whose playlists are public.
    fn playlist_grid(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        if self.playlists.is_empty() {
            list_state(
                ui,
                self.ready.playlists,
                Icon::Playlists,
                t(Key::LoadingPlaylists),
                t(Key::NoPlaylists),
            );
            return;
        }
        let (mine, others) = api::by_owner(&self.playlists, &self.settings.user);
        if !mine.is_empty() {
            if !others.is_empty() {
                section_heading(ui, t(Key::MyPlaylists));
                ui.add_space(SPACE_S);
            }
            self.playlist_tiles(ctx, ui, &mine);
        }
        for (index, (owner, playlists)) in others.iter().enumerate() {
            if index > 0 || !mine.is_empty() {
                ui.add_space(SPACE_XL);
            }
            section_heading(ui, &i18n::from_owner(owner));
            ui.add_space(SPACE_S);
            self.playlist_tiles(ctx, ui, playlists);
        }
    }

    fn playlist_tiles(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, playlists: &[Playlist]) {
        let card = tile_width(ui.available_width(), SPACE_L, self.tile_ideal(), 240.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(SPACE_L, SPACE_XL);
            for playlist in playlists {
                self.ensure_cover(ctx, &playlist.cover_art);
                let second = i18n::tracks(playlist.song_count);
                if self.tile(
                    ui,
                    &playlist.id,
                    &playlist.cover_art,
                    &playlist.name,
                    &second,
                    card,
                    false,
                    false,
                ) != TileAction::None
                {
                    self.open_playlist(ctx, playlist);
                }
            }
        });
    }

    fn artist_list(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let artists = self.artists.clone();
        if artists.is_empty() {
            list_state(
                ui,
                self.ready.artists,
                Icon::Artists,
                t(Key::LoadingArtists),
                t(Key::NoArtists),
            );
            return;
        }
        self.artist_tiles(ctx, ui, &artists);
    }

    /// Artist rows in as many columns as fit.
    fn artist_tiles(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, artists: &[Artist]) {
        let width = tile_width(ui.available_width(), SPACE_L, 250.0, 420.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(SPACE_L, SPACE_XS);
            for artist in artists {
                // Pictures load only for rows on screen, so a long list does
                // not fire hundreds of lookups at once.
                let key = artist_image_key(artist);
                let next = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, ROW_HEIGHT + SPACE_M));
                if ui.is_rect_visible(next) {
                    self.ensure_cover(ctx, &key);
                }
                let picture = self.textures.get(&key).map(|texture| texture.id());
                if artist_row(ui, artist, width, picture) {
                    self.open_artist(ctx, artist);
                }
            }
        });
    }

    fn search_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        view_heading(ui, t(Key::Search), None);
        if self.search.trim().is_empty() {
            empty_state(ui, Icon::Search, t(Key::WhatToHear), t(Key::SearchEmptyHint));
            return;
        }
        let hit = self.search_hit.clone();
        let nothing = hit.artists.is_empty() && hit.albums.is_empty() && hit.songs.is_empty();
        if !self.ready.search && nothing {
            loading_state(ui, t(Key::Searching));
            return;
        }
        let sections = self.search_sections();
        let more_on_return = sections.contains(&SearchSection::MoreOnReturn);
        if !sections.iter().any(|section| section.has_results()) {
            empty_state(
                ui,
                Icon::Search,
                t(Key::NothingFound),
                if more_on_return { i18n::search_more() } else { t(Key::TryOtherSearch) },
            );
            return;
        }
        for section in sections {
            match section {
                SearchSection::Artists => {
                    section_label(ui, t(Key::Artists));
                    ui.add_space(SPACE_XS);
                    self.artist_tiles(ctx, ui, &hit.artists);
                    ui.add_space(SPACE_M);
                }
                SearchSection::Albums => {
                    section_label(ui, t(Key::Albums));
                    ui.add_space(SPACE_XS);
                    self.album_tiles(ctx, ui, &hit.albums, false);
                    ui.add_space(SPACE_M);
                }
                SearchSection::Songs => {
                    section_label(ui, t(Key::Songs));
                    ui.add_space(SPACE_XS);
                    self.song_list(ctx, ui, &hit.songs, Columns::BOTH);
                }
                SearchSection::Podcasts(podcasts) => {
                    ui.add_space(SPACE_XL);
                    section_label(ui, t(Key::YourPodcasts));
                    ui.add_space(SPACE_XS);
                    self.podcast_tiles(ctx, ui, &podcasts);
                }
                SearchSection::NewPodcasts(podcasts) => {
                    ui.add_space(SPACE_XL);
                    section_label(ui, t(Key::Podcasts));
                    ui.add_space(SPACE_XS);
                    self.podcast_tiles(ctx, ui, &podcasts);
                }
                SearchSection::Catalogue => self.catalogue_section(ctx, ui, &hit),
                SearchSection::MoreOnReturn => {
                    ui.add_space(SPACE_L);
                    ui.add(egui::Label::new(egui::RichText::new(i18n::search_more()).size(TEXT_SMALL).color(TEXT_WEAK)).wrap());
                }
            }
        }
    }

    /// What the search page shows, in order. Music first, podcasts after it
    /// (Jeremy: podcasts kept ranking above the music): the library's
    /// artists, albums and songs; podcasts already subscribed right after
    /// them; then the catalogue's music; new podcasts from Apple's directory
    /// last. The catalogue and the podcasts answer only a search asked for
    /// with Return; typed on since, they belong to another query and stay away.
    fn search_sections(&self) -> Vec<SearchSection> {
        let hit = &self.search_hit;
        let full = !self.searched.is_empty() && self.searched == self.search.trim();
        let mut sections = Vec::new();
        if !hit.artists.is_empty() {
            sections.push(SearchSection::Artists);
        }
        if !hit.albums.is_empty() {
            sections.push(SearchSection::Albums);
        }
        if !hit.songs.is_empty() {
            sections.push(SearchSection::Songs);
        }
        if full {
            let (subscribed, new) = podcasts_by_subscription(&self.podcast_hits, &self.podcasts);
            if !subscribed.is_empty() {
                sections.push(SearchSection::Podcasts(subscribed));
            }
            let catalogue_has = self.settings.downloads
                && self.catalogue.as_ref().is_some_and(|c| !c.artists.is_empty() || !c.tracks.is_empty());
            if catalogue_has {
                sections.push(SearchSection::Catalogue);
            }
            if !new.is_empty() {
                sections.push(SearchSection::NewPodcasts(new));
            }
        } else if self.extensions.requests || self.settings.downloads {
            sections.push(SearchSection::MoreOnReturn);
        }
        sections
    }

    fn podcast_tiles(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, podcasts: &[api::Podcast]) {
        let card = tile_width(ui.available_width(), SPACE_L, 150.0, 200.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(SPACE_L, SPACE_XL);
            for podcast in podcasts {
                let cover = format!("{URL_PICTURE}{}", podcast.picture);
                self.ensure_cover(ctx, &cover);
                let id = format!("podcast-{}", podcast.feed);
                if self.tile(ui, &id, &cover, &podcast.title, &podcast.author, card, false, false) != TileAction::None {
                    self.navigate(ctx, View::Podcast { feed: podcast.feed.clone(), title: podcast.title.clone() });
                }
            }
        });
    }

    fn load_podcast(&mut self, ctx: &egui::Context, feed: &str) {
        self.podcast_checked = ctx.input(|i| i.time);
        let feed = feed.to_owned();
        self.spawn(ctx, move |client| Msg::PodcastPage(feed.clone(), client.podcast(&feed)));
    }

    /// A podcast: picture and name, subscribe and "new episodes automatically",
    /// then the episodes: play what is on the server, fetch the rest.
    fn podcast_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let View::Podcast { feed, title } = self.view.clone() else { return };
        let Some(page) = self.podcast_page.clone().filter(|page| page.podcast.feed == feed) else {
            view_heading(ui, &title, None);
            loading_state(ui, t(Key::LoadingPodcast));
            return;
        };
        // Episodes on their way: look again every few seconds.
        let now = ctx.input(|i| i.time);
        let busy = page.episodes.iter().any(|episode| matches!(episode.state.as_str(), "queued" | "loading" | "done") && !self.podcast_has(&episode.title));
        if busy {
            if now - self.podcast_checked > 5.0 {
                self.load_podcast(ctx, &feed);
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        let picture = format!("{URL_PICTURE}{}", page.podcast.picture);
        self.ensure_cover(ctx, &picture);
        let side = if is_phone(ctx) { 112.0 } else { 160.0 };
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
            self.paint_cover(ui, &picture, rect, RADIUS_L);
            ui.add_space(SPACE_M);
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width());
                ui.add(egui::Label::new(egui::RichText::new("PODCAST").font(strong(TEXT_CAPTION)).color(ACCENT)));
                ui.add(egui::Label::new(egui::RichText::new(&page.podcast.title).font(strong(TEXT_HEADING - 2.0)).color(TEXT)).wrap());
                if !page.podcast.author.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(&page.podcast.author).size(TEXT_SMALL).color(TEXT_WEAK)).wrap());
                }
            });
        });
        ui.add_space(SPACE_L);
        let mut change = None;
        if page.subscribed {
            ui.horizontal_wrapped(|ui| {
                if ui.add(egui::Button::new(egui::RichText::new(t(Key::Subscribed)).size(TEXT_BODY)).min_size(egui::vec2(0.0, CONTROL))).clicked() {
                    change = Some((false, false));
                }
                let mut auto = page.auto;
                if ui.checkbox(&mut auto, t(Key::AutoEpisodes)).changed() {
                    change = Some((true, auto));
                }
            });
        } else if accent_button(ui, None, t(Key::Subscribe), 180.0).clicked() {
            change = Some((true, true));
        }
        if let Some((subscribed, auto)) = change {
            let feed = feed.clone();
            self.spawn(ctx, move |client| Msg::PodcastPage(feed.clone(), client.podcast_subscribe(&feed, subscribed, auto)));
        }
        if !page.description.is_empty() {
            ui.add_space(SPACE_M);
            ui.add(egui::Label::new(egui::RichText::new(&page.description).size(TEXT_SMALL).color(TEXT_WEAK)).wrap());
        }
        ui.add_space(SPACE_L);
        if page.episodes.is_empty() {
            empty_state(ui, Icon::Note, t(Key::NoEpisodes), "");
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for episode in page.episodes.iter().take(100) {
            let song = self.podcast_songs.iter().find(|song| song.title == episode.title).cloned();
            let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 64.0), egui::Sense::click());
            let current = song.as_ref().is_some_and(|song| self.now_playing.as_ref().is_some_and(|now| now.id == song.id));
            if response.hovered() || response.is_pointer_button_down_on() {
                ui.painter().rect_filled(rect, RADIUS_S, hover_fill());
            }
            let action = egui::Rect::from_center_size(rect.right_center() - egui::vec2(28.0, 0.0), egui::vec2(44.0, 44.0));
            let width = action.left() - rect.left() - SPACE_M * 2.0;
            let color = if current { ACCENT } else if song.is_some() { TEXT } else { TEXT_WEAK };
            let title_line = text_line(ui, &episode.title, width, font(TEXT_BODY), color, egui::Align::Min);
            let mut meta = Vec::new();
            if episode.date > 0 {
                meta.push(day_of(episode.date));
            }
            if episode.duration > 0 {
                meta.push(format!("{} min", (episode.duration + 30) / 60));
            }
            let meta_line = text_line(ui, &meta.join(" · "), width, font(TEXT_SMALL), text_faint(), egui::Align::Min);
            let top = rect.center().y - (title_line.size().y + 2.0 + meta_line.size().y) / 2.0;
            let title_height = title_line.size().y;
            ui.painter().galley(egui::pos2(rect.left() + SPACE_M, top), title_line, color);
            ui.painter().galley(egui::pos2(rect.left() + SPACE_M, top + title_height + 2.0), meta_line, text_faint());
            match (&song, episode.state.as_str()) {
                (Some(_), _) => paint_icon(ui.painter(), if current && self.playback.playing { Icon::Pause } else { Icon::Play }, action.center(), ICON, ACCENT),
                (None, "queued" | "loading" | "done") => {
                    egui::Spinner::new().size(18.0).color(ACCENT).paint_at(ui, egui::Rect::from_center_size(action.center(), egui::vec2(18.0, 18.0)));
                }
                _ => paint_icon(ui.painter(), Icon::Download, action.center(), ICON, TEXT),
            }
            if response.clicked() {
                match song {
                    Some(_) if current => self.toggle_play(ctx),
                    Some(song) => self.play_from(ctx, std::slice::from_ref(&song), 0),
                    None if matches!(episode.state.as_str(), "" | "failed") => {
                        let (feed, guid) = (feed.clone(), episode.guid.clone());
                        self.spawn(ctx, move |client| {
                            let _ = client.podcast_episode(&feed, &guid);
                            Msg::PodcastPage(feed.clone(), client.podcast(&feed))
                        });
                    }
                    None => {}
                }
            }
        }
    }

    fn podcast_has(&self, title: &str) -> bool {
        self.podcast_songs.iter().any(|song| song.title == title)
    }

    fn album_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let album = self.album.clone();
        let songs = self.songs.clone();
        if let Some(album) = album {
            // Artist and year are known from the grid; count and length once the tracks are.
            let mut meta = vec![album.artist.clone()];
            if let Some(year) = album.year {
                meta[0].push_str(&format!(" · {year}"));
            }
            // Count and length once the tracks are in; until then what the grid already knew.
            meta.push(if songs.is_empty() {
                i18n::tracks(album.song_count)
            } else {
                track_meta(&songs)
            });
            self.detail_header(
                ctx,
                ui,
                &album.cover_art,
                "Album",
                &album.name,
                &meta,
                &songs,
            );
            ui.add_space(SPACE_S);
        }
        if songs.is_empty() {
            list_state(ui, self.ready.songs, Icon::Note, t(Key::LoadingTracks), t(Key::NoTracks));
            return;
        }
        // A sampler names each track's artist; a plain album does not repeat it.
        let album_artist = self.album.as_ref().map(|album| album.artist.clone()).unwrap_or_default();
        let mixed = songs.iter().any(|song| song.artist != album_artist);
        let columns = Columns { artist: mixed, album: false };
        self.song_list(ctx, ui, &songs, columns);
    }

    fn playlist_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, id: &str, name: &str) {
        let songs = self.songs.clone();
        let playlist = self.playlists.iter().find(|playlist| playlist.id == id).cloned();
        let cover = playlist.as_ref().map_or("", |playlist| playlist.cover_art.as_str());
        let count = playlist.as_ref().map_or(songs.len(), |playlist| playlist.song_count);
        let meta = if songs.is_empty() {
            vec![i18n::tracks(count)]
        } else {
            vec![track_meta(&songs)]
        };
        self.detail_header(ctx, ui, cover, "Playlist", name, &meta, &songs);
        ui.add_space(SPACE_S);
        if songs.is_empty() {
            list_state(ui, self.ready.songs, Icon::Note, t(Key::LoadingTracks), t(Key::NoTracks));
            return;
        }
        self.song_list(ctx, ui, &songs, Columns::BOTH);
    }

    /// Cover on the left; kind, name, meta lines and an optional play button on the right.
    fn detail_header(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        cover_id: &str,
        kind: &str,
        title: &str,
        meta: &[String],
        songs: &[Song],
    ) {
        self.ensure_cover(ctx, cover_id);
        if ui.available_width() < NARROW {
            self.detail_header_stacked(ctx, ui, cover_id, kind, title, meta, songs);
            return;
        }
        if let Some(tint) = self.tints.get(cover_id).copied() {
            header_glow(ui, tint, HEADER_COVER);
        }
        let mut row = zone(
            ui,
            egui::vec2(ui.available_width(), HEADER_COVER),
            egui::Layout::left_to_right(egui::Align::Min),
        );
        row.spacing_mut().item_spacing.x = SPACE_XL;
        let shadow = egui::Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: egui::Color32::from_black_alpha(120),
        };
        let cover = egui::Rect::from_min_size(row.cursor().min, egui::vec2(HEADER_COVER, HEADER_COVER));
        row.painter().add(shadow.as_shape(cover, RADIUS_M));
        self.cover_thumb(&mut row, cover_id, HEADER_COVER);
        let width = row.available_width().max(0.0);
        let mut info = zone(
            &mut row,
            egui::vec2(width, HEADER_COVER),
            egui::Layout::bottom_up(egui::Align::Min),
        );
        info.spacing_mut().item_spacing.y = SPACE_XS;
        // Bottom-up, so the first widget added sits at the bottom of the cover.
        if !songs.is_empty() {
            self.play_buttons(ctx, &mut info, songs);
            info.add_space(SPACE_L);
        }
        // The first meta line (the artist) carries more weight than the counts.
        for (index, line) in meta.iter().enumerate().rev() {
            let color = if index == 0 && meta.len() > 1 { TEXT } else { TEXT_WEAK };
            info.add(egui::Label::new(
                egui::RichText::new(line).size(TEXT_SMALL + 0.5).color(color),
            ));
        }
        info.add_space(SPACE_XS);
        // Long names step down a size and get two lines before they are cut.
        let width = info.available_width();
        let fits = info.painter().layout_no_wrap(title.to_owned(), strong(TEXT_DISPLAY), TEXT).size().x <= width;
        let mut job = egui::text::LayoutJob::simple(
            title.to_owned(),
            strong(if fits { TEXT_DISPLAY } else { TEXT_HEADING }),
            TEXT,
            width,
        );
        job.wrap.max_rows = 2;
        info.add(egui::Label::new(job));
        info.add(egui::Label::new(
            egui::RichText::new(kind.to_uppercase())
                .font(strong(TEXT_CAPTION))
                .color(ACCENT),
        ));
    }

    /// The detail header on a phone: the cover centered on top, then kind,
    /// title, meta and the play buttons, all centered.
    #[allow(clippy::too_many_arguments)]
    fn detail_header_stacked(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        cover_id: &str,
        kind: &str,
        title: &str,
        meta: &[String],
        songs: &[Song],
    ) {
        let width = ui.available_width();
        let side = (width * 0.7).min(260.0);
        if let Some(tint) = self.tints.get(cover_id).copied() {
            header_glow(ui, tint, side + 120.0);
        }
        let (row, _) = ui.allocate_exact_size(egui::vec2(width, side), egui::Sense::hover());
        let cover = egui::Rect::from_center_size(row.center(), egui::vec2(side, side));
        ui.painter().add(
            egui::Shadow { offset: [0, 12], blur: 32, spread: 0, color: egui::Color32::from_black_alpha(120) }
                .as_shape(cover, RADIUS_M),
        );
        self.paint_cover(ui, cover_id, cover, RADIUS_M);
        ui.add_space(SPACE_L);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = SPACE_XS;
            ui.add(egui::Label::new(egui::RichText::new(kind.to_uppercase()).font(strong(TEXT_CAPTION)).color(ACCENT)));
            let mut job = egui::text::LayoutJob::simple(title.to_owned(), strong(TEXT_HEADING), TEXT, width);
            job.wrap.max_rows = 2;
            job.halign = egui::Align::Center;
            ui.add(egui::Label::new(job));
            for (index, line) in meta.iter().enumerate() {
                let color = if index == 0 && meta.len() > 1 { TEXT } else { TEXT_WEAK };
                ui.add(egui::Label::new(egui::RichText::new(line).size(TEXT_SMALL + 0.5).color(color)));
            }
        });
        if !songs.is_empty() {
            ui.add_space(SPACE_M);
            let buttons = 168.0 + SPACE_S + CONTROL;
            ui.horizontal(|ui| {
                ui.add_space(((width - buttons) / 2.0).max(0.0));
                self.play_buttons(ctx, ui, songs);
            });
        }
        ui.add_space(SPACE_S);
    }

    fn song_list(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, songs: &[Song], columns: Columns) {
        self.song_list_first(ctx, ui, songs, songs.len(), columns);
    }

    /// The first `shown` of `songs`; a click plays from there through all of them.
    fn song_list_first(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, songs: &[Song], shown: usize, columns: Columns) {
        // A phone's width has room for title and length only.
        let columns = if ui.available_width() < NARROW { Columns { artist: false, album: false } } else { columns };
        let cells = cells(ui.available_width(), columns);
        // A phone's list needs no column captions: title and length speak for themselves.
        if cells.more.is_none() {
            song_header(ui, &cells);
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for (index, song) in songs.iter().take(shown).enumerate() {
            // An album counts its own tracks; any other list counts its rows.
            let number = if matches!(self.view, View::Album { .. }) { song.track } else { index as u64 + 1 };
            match self.song_row(ui, song, &cells, false, number) {
                RowAction::Heart => self.toggle_heart(ctx, &song.id),
                RowAction::PlayNext => self.play_next(ctx, song),
                RowAction::Enqueue => self.enqueue(ctx, song),
                RowAction::Sheet => self.sheet = Some((song.clone(), false)),
                RowAction::Remove => {}
                RowAction::Play => {
                    let current = self.now_playing.as_ref().is_some_and(|now| now.id == song.id);
                    if current && self.playback.active {
                        self.player.toggle();
                    } else {
                        self.play_from(ctx, songs, index);
                    }
                }
                RowAction::None => {}
            }
        }
    }

    /// One track: a click plays it, a click on its heart hearts it, a right
    /// click offers the queue (`queued`: the row is in the queue view itself).
    /// `number` shows in the first column (0: none).
    fn song_row(&self, ui: &mut egui::Ui, song: &Song, cells: &Cells, queued: bool, number: u64) -> RowAction {
        let touch = cells.more.is_some();
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), if touch { ROW_HEIGHT_TOUCH } else { ROW_HEIGHT }),
            egui::Sense::click(),
        );
        let current = self.now_playing.as_ref().is_some_and(|now| now.id == song.id);
        let playing = current && self.playback.playing;
        let hovered = response.hovered();
        let p = ui.painter();
        let cell = |(x, width): (f32, f32)| {
            egui::Rect::from_min_size(
                egui::pos2(rect.left() + x, rect.top()),
                egui::vec2(width, rect.height()),
            )
        };
        let text = |text: &str, rect: egui::Rect, font: egui::FontId, color: egui::Color32, halign: egui::Align| {
            let galley = text_line(ui, text, rect.width(), font, color, halign);
            galley_in(p, rect, galley, color);
        };

        if current {
            p.rect_filled(rect, RADIUS_S, accent_tint(if hovered { 0.16 } else { 0.11 }));

        } else if hovered {
            p.rect_filled(rect, RADIUS_S, hover_fill());
        }

        // The number gives way to a play control under the pointer, and to
        // bars while the track is playing.
        let number_cell = cell((0.0, INDEX_WIDTH - SPACE_M));
        let control = number_cell.right_center() - egui::vec2(ICON / 2.0 - 2.0, 0.0);
        if hovered && (playing || !current) {
            let (icon, color) = if playing { (Icon::Pause, ACCENT) } else { (Icon::Play, TEXT) };
            paint_icon(p, icon, control, ICON, color);
        } else if playing {
            paint_dancing(p, control, ICON, ACCENT, dance_time(ui.ctx(), true));
        } else if current {
            // Paused: the same bars, standing still.
            paint_dancing(p, control, ICON, ACCENT, None);
        } else if number > 0 {
            text(&number.to_string(), number_cell, font(TEXT_SMALL), text_faint(), egui::Align::Max);
        }
        text(&song.title, cell(cells.title), font(TEXT_BODY), if current { ACCENT } else { TEXT }, egui::Align::Min);
        for (column, value) in [(cells.artist, &song.artist), (cells.album, &song.album)] {
            if let Some(column) = column {
                text(value, cell(column), font(TEXT_SMALL), TEXT_WEAK, egui::Align::Min);
            }
        }
        text(
            &format_duration(song.duration),
            cell(cells.duration),
            font(TEXT_SMALL),
            TEXT_WEAK,
            egui::Align::Max,
        );
        // The heart: always shown when set, offered on hover otherwise.
        let hearted = self.hearts.contains(&song.id);
        let heart_rect = cell(cells.heart);
        let heart = ui.interact(heart_rect, response.id.with("heart"), egui::Sense::click());
        // No hover on a touch screen: the empty heart stays visible, faintly.
        if hearted || hovered || heart.hovered() || touch {
            let (icon, color) = match (hearted, heart.hovered()) {
                (true, _) => (Icon::Heart, ACCENT),
                (false, true) => (Icon::HeartOutline, TEXT),
                (false, false) => (Icon::HeartOutline, TEXT_WEAK),
            };
            paint_icon(ui.painter(), icon, heart_rect.center(), 16.0, color);
        }
        if let Some(more) = cells.more {
            let more_rect = cell(more);
            let tap = ui.interact(more_rect, response.id.with("more"), egui::Sense::click());
            for dx in [-6.0, 0.0, 6.0] {
                ui.painter().circle_filled(more_rect.center() + egui::vec2(dx, 0.0), 2.0, TEXT_WEAK);
            }
            if tap.clicked() || response.long_touched() {
                return RowAction::Sheet;
            }
        }
        let mut menu = RowAction::None;
        response.context_menu(|ui| {
            ui.set_min_width(200.0);
            if ui.button(t(Key::PlayNext)).clicked() {
                menu = RowAction::PlayNext;
                ui.close();
            }
            if !queued && ui.button(t(Key::AddToQueue)).clicked() {
                menu = RowAction::Enqueue;
                ui.close();
            }
            if queued && ui.button(t(Key::RemoveFromQueue)).clicked() {
                menu = RowAction::Remove;
                ui.close();
            }
            ui.separator();
            let hearted = self.hearts.contains(&song.id);
            if ui.button(if hearted { t(Key::Unheart) } else { t(Key::Heart) }).clicked() {
                menu = RowAction::Heart;
                ui.close();
            }
        });
        if menu != RowAction::None {
            menu
        } else if heart.clicked() {
            RowAction::Heart
        } else if response.clicked() {
            RowAction::Play
        } else {
            RowAction::None
        }
    }

    // -- covers -------------------------------------------------------------

    /// Cover as a clickable widget; a placeholder tile until the image arrives.
    fn cover(&self, ui: &mut egui::Ui, cover_id: &str, size: f32) -> egui::Response {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
        self.paint_cover(ui, cover_id, rect, RADIUS_M);
        response
    }

    /// A cover that only decorates, e.g. the thumbnail in the player bar.
    fn cover_thumb(&self, ui: &mut egui::Ui, cover_id: &str, size: f32) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        self.paint_cover(ui, cover_id, rect, RADIUS_M);
    }

    /// The cover texture if it is cached, else a quiet placeholder of the same size.
    fn paint_cover(&self, ui: &egui::Ui, cover_id: &str, rect: egui::Rect, radius: egui::CornerRadius) {
        let p = ui.painter_at(rect.expand(1.0));
        match self.textures.get(cover_id) {
            Some(texture) => {
                egui::Image::new(egui::load::SizedTexture::new(texture.id(), rect.size()))
                    .corner_radius(radius)
                    .paint_at(ui, rect);
                p.rect_stroke(rect, radius, stroke(1.0, TEXT.gamma_multiply(0.08)), egui::StrokeKind::Inside);
            }
            None => {
                p.rect_filled(rect, radius, ELEVATED);
                if !cover_id.is_empty() {
                    p.rect_filled(rect, radius, hue_of(cover_id).gamma_multiply(0.16));
                }
                // A cover on its way breathes; an empty slot stays still.
                let pulse = if self.pending_covers.contains(cover_id) && !self.failed_covers.contains(cover_id) {
                    let time = ui.input(|input| input.time) as f32;
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
                    0.5 + 0.5 * (time * 2.5).sin()
                } else {
                    0.0
                };
                p.rect_filled(rect, radius, TEXT.gamma_multiply(0.03 * pulse));
                p.rect_stroke(rect, radius, stroke(1.0, border()), egui::StrokeKind::Inside);
                paint_icon(&p, Icon::Mark, rect.center(), rect.width() * 0.26, TEXT.gamma_multiply(0.22));
            }
        }
    }

    /// Cover, title and a quieter second line under it. The whole tile opens the
    /// item; a playable one grows an accent play button over the cover on hover.
    fn tile(
        &self,
        ui: &mut egui::Ui,
        id: &str,
        cover_id: &str,
        title: &str,
        second: &str,
        size: f32,
        playable: bool,
        live: bool,
    ) -> TileAction {
        let tile_id = egui::Id::new(("klang-tile", id));
        let title_line = text_line(ui, title, size, strong(TEXT_BODY - 0.5), TEXT, egui::Align::Min);
        let second_line = text_line(ui, second, size, font(TEXT_SMALL), TEXT_WEAK, egui::Align::Min);
        let text_height = SPACE_S + title_line.size().y + 2.0 + second_line.size().y;
        let mut card = zone(
            ui,
            egui::vec2(size, size + text_height),
            egui::Layout::top_down(egui::Align::Min),
        );
        card.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

        let cover = self.cover(&mut card, cover_id, size);
        let text_rect = egui::Rect::from_min_size(
            cover.rect.left_bottom() + egui::vec2(0.0, SPACE_S),
            egui::vec2(size, text_height - SPACE_S),
        );
        // On a TV the remote stops on the cover only, not again on the title.
        let title_sense = if self.tv.is_some() { egui::Sense::hover() } else { egui::Sense::click() };
        let title_hit = card.interact(text_rect, tile_id.with("title"), title_sense);
        // Hovering anywhere on the tile counts, so the play button never flickers away.
        let hover = card
            .interact(cover.rect.union(text_rect), tile_id.with("hover"), egui::Sense::hover())
            .contains_pointer();

        let p = card.painter();
        p.galley(text_rect.min, title_line.clone(), TEXT);
        p.galley(
            text_rect.min + egui::vec2(0.0, title_line.size().y + 2.0),
            second_line,
            TEXT_WEAK,
        );

        let hover = ui.ctx().animate_bool_with_time(tile_id.with("fade"), hover, 0.12);
        let mut action = TileAction::None;
        // The album playing right now wears the dancing bars on its cover.
        if live {
            let badge = egui::Rect::from_min_size(
                cover.rect.left_bottom() + egui::vec2(SPACE_S, -SPACE_S - 28.0),
                egui::vec2(36.0, 28.0),
            );
            p.rect_filled(badge, egui::CornerRadius::same(8), egui::Color32::from_black_alpha(170));
            let time = dance_time(card.ctx(), self.playback.playing);
            paint_dancing(p, badge.center(), 18.0, ACCENT, time);
        }
        if hover > 0.01 {
            p.rect_filled(cover.rect, RADIUS_M, egui::Color32::from_black_alpha((70.0 * hover) as u8));
            p.rect_stroke(cover.rect, RADIUS_M, stroke(1.5, accent_tint(hover)), egui::StrokeKind::Outside);
            if playable {
                let button = COVER_PLAY * (0.8 + 0.2 * hover);
                let inset = egui::vec2(SPACE_M + button / 2.0, SPACE_M + button / 2.0);
                let center = cover.rect.right_bottom() - inset;
                let hit = card.interact(
                    egui::Rect::from_center_size(center, egui::vec2(COVER_PLAY, COVER_PLAY)),
                    tile_id.with("play"),
                    egui::Sense::click(),
                );
                p.circle_filled(center, button / 2.0, accent_tint(hover));
                paint_icon(p, Icon::Play, center, button * 0.5, ON_ACCENT.gamma_multiply(hover));
                if hit.hovered() {
                    p.circle_stroke(center, button / 2.0 + 2.0, stroke(2.0, accent_tint(0.35)));
                }
                if hit.clicked() {
                    action = TileAction::Play;
                }
            }
        }
        if action == TileAction::None && (cover.clicked() || title_hit.clicked()) {
            action = TileAction::Open;
        }
        if title_line.elided {
            title_hit.on_hover_text(title.to_owned());
        }
        action
    }
}

/// iOS 27 only shows windows that belong to a UIScene, and winit 0.30 makes
/// its window without one: attach it to the app's scene and show it.
#[cfg(target_os = "ios")]
fn attach_to_scene(frame: &impl raw_window_handle::HasWindowHandle) {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use raw_window_handle::RawWindowHandle;
    let Ok(handle) = frame.window_handle() else {
        return;
    };
    let RawWindowHandle::UiKit(uikit) = handle.as_raw() else {
        return;
    };
    unsafe {
        let view = uikit.ui_view.as_ptr() as *mut AnyObject;
        let window: *mut AnyObject = msg_send![view, window];
        if window.is_null() {
            return;
        }
        let current: *mut AnyObject = msg_send![window, windowScene];
        if !current.is_null() {
            return;
        }
        let application: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        let scenes: *mut AnyObject = msg_send![application, connectedScenes];
        let scene: Option<Retained<AnyObject>> = msg_send![scenes, anyObject];
        if let Some(scene) = scene {
            let _: () = msg_send![window, setWindowScene: &*scene];
            let _: () = msg_send![window, makeKeyAndVisible];
        }
    }
}

/// winit's UIView, the one egui draws into.
#[cfg(target_os = "ios")]
fn root_view(frame: &impl raw_window_handle::HasWindowHandle) -> *mut objc2::runtime::AnyObject {
    match frame.window_handle().map(|h| h.as_raw()) {
        Ok(raw_window_handle::RawWindowHandle::UiKit(uikit)) => uikit.ui_view.as_ptr() as *mut _,
        _ => std::ptr::null_mut(),
    }
}

impl eframe::App for App {

    /// In TV mode the remote's arrows, Back and Select on a text field go to
    /// the focus model (`tv`), not to egui.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(tv) = &mut self.tv {
            tv.filter(raw_input);
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "ios")]
        {
            attach_to_scene(_frame);
            native_text::begin_frame(ctx, root_view(_frame));
        }
        self.pump(ctx);
        self.account_events(ctx);
        if self.tv.is_some() {
            tv::fit_zoom(ctx);
            self.tv_input(ctx);
        }
        // Wishes on their way are checked every few seconds.
        let now = ctx.input(|i| i.time);
        if self.wishes.values().any(Request::pending) {
            if now - self.wishes_checked > 4.0 {
                self.wishes_checked = now;
                self.spawn(ctx, |client| Msg::Wishes(client.requests().unwrap_or_default()));
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        if self.refresh_search_at.is_some_and(|at| now >= at) {
            self.refresh_search_at = None;
            if matches!(self.view, View::Search) {
                // As it was searched: all of it after Return, else the library.
                if self.searched == self.search.trim() {
                    self.run_search(ctx);
                } else {
                    self.search_library(ctx);
                }
            }
        }
        // History by keyboard (⌘[ ⌘] or ⌘← ⌘→) and by the mouse's side buttons.
        let (back, forward) = ctx.input(|i| {
            let command = i.modifiers.command;
            let side = |button| i.pointer.button_pressed(button);
            (
                (command && (i.key_pressed(egui::Key::OpenBracket) || i.key_pressed(egui::Key::ArrowLeft)))
                    || side(egui::PointerButton::Extra1),
                (command && (i.key_pressed(egui::Key::CloseBracket) || i.key_pressed(egui::Key::ArrowRight)))
                    || side(egui::PointerButton::Extra2),
            )
        });
        // ⌘← in the search field moves the cursor, it does not go back.
        let typing = ctx.memory(|m| m.focused().is_some());
        let (back, forward) = (back && !typing, forward && !typing);
        if back {
            self.travel(ctx, -1);
        } else if forward {
            self.travel(ctx, 1);
        }
        self.after_typing(ctx);
        // A song waiting for its first seconds starts as soon as they are in.
        if self.stream_pending {
            self.start_when_ready(ctx);
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.take_player_failure();
        self.playback = Playback::of(&self.player, self.stream_pending);
        if self.playback.loading {
            self.watch_stall();
        }
        if self.casting.is_some() {
            self.follow_speaker(ctx);
        } else if self.extensions.echo && !self.playback.active && !self.stream_pending {
            self.watch_speakers(ctx);
        }
        // Plays count on the server: "now playing" when a song starts, a play
        // once half of it (or four minutes) was heard, as Last.fm counts.
        if self.playback.playing {
            if let Some(now) = self.now_playing.clone() {
                if self.announced.as_deref() != Some(now.id.as_str()) {
                    self.announced = Some(now.id.clone());
                    let id = now.id.clone();
                    self.spawn(ctx, move |client| {
                        let _ = client.scrobble(&id, false);
                        Msg::Done
                    });
                }
                let enough = (now.duration / 2).clamp(1, 240);
                if self.scrobbled.as_deref() != Some(now.id.as_str()) && self.playback.elapsed >= enough {
                    self.scrobbled = Some(now.id.clone());
                    let id = now.id.clone();
                    self.spawn(ctx, move |client| {
                        let _ = client.scrobble(&id, true);
                        Msg::Done
                    });
                }
            }
        }
        self.gestures(ctx);
        // The player moves through the queue itself (also in the background);
        // it only needs to know what comes next.
        self.sync_player();
        // The words come with the song, so the lyrics view opens on them (and
        // they are on disk for later).
        self.ensure_lyrics(ctx);
        // In the background nobody sees the screen, and iOS ends an app that
        // keeps the CPU busy there (80 % over a minute): the music goes on in
        // the player thread, here only the bookkeeping above, every 2 s.
        if in_background() {
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
            return;
        }
        self.draw(ctx);
        self.tv_end_frame(ctx);
        // A TV types with its own keyboard (see `tv`): the system's stays away.
        #[cfg(target_os = "android")]
        sync_soft_keyboard(ctx, self.tv.is_none());
        #[cfg(target_os = "ios")]
        native_text::end_frame();
        // Offline at start or after a hiccup: try again until the server answers.
        if let Some(at) = self.reconnect_at {
            let now = ctx.input(|i| i.time);
            if now >= at {
                self.reconnect_at = None;
                self.connect(ctx);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(at - now));
            }
        }
        // The bars in the logo and the playing row dance at 20 frames a second,
        // and only while the window is in front: each frame redraws the whole
        // window (~2 ms of CPU), so 30 a second cost about 10 % while music
        // played. 50 ms lands on every 3rd vsync at 60 Hz (every 6th at 120 Hz),
        // so frames come evenly; 40 ms fell between vsyncs and stuttered.
        if self.playback.playing && window_active(ctx) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }
}

/// How long a cover stays in memory after it was last drawn. After that only
/// the copy on disk is kept; drawn again, it is read back in a few milliseconds.
const COVER_KEEP_SECONDS: f64 = 10.0;
/// Covers are fetched at 400 px; pictures from elsewhere (artist photos) can be
/// far larger and are scaled down to this before they go to the GPU.
const COVER_MAX_PIXELS: u32 = 800;

/// The cover textures in memory: only the ones drawn in the last
/// `COVER_KEEP_SECONDS`. Every cover once kept until quit came to several
/// hundred MB after scrolling through a library.
#[derive(Default)]
struct Covers {
    textures: HashMap<String, (egui::TextureHandle, std::cell::Cell<f64>)>,
    now: std::cell::Cell<f64>,
    /// Dropped from memory; drawn again, they are read back from disk.
    dropped: HashSet<String>,
    /// Dropped covers drawn this frame: requested at the next frame.
    missed: std::cell::RefCell<HashSet<String>>,
}

impl Covers {
    /// The texture, if it is in memory; marks it as drawn now either way.
    fn get(&self, key: &str) -> Option<&egui::TextureHandle> {
        match self.textures.get(key) {
            Some((texture, used)) => {
                used.set(self.now.get());
                Some(texture)
            }
            None => {
                if self.dropped.contains(key) {
                    self.missed.borrow_mut().insert(key.to_owned());
                }
                None
            }
        }
    }

    fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// A new texture, counted as drawn at `now`.
    fn insert(&mut self, key: String, texture: egui::TextureHandle, now: f64) {
        self.dropped.remove(&key);
        self.textures.insert(key, (texture, std::cell::Cell::new(now)));
    }

    /// Starts a frame at `now`: drops covers not drawn lately (egui frees
    /// their GPU memory) and returns the dropped ones drawn since.
    fn begin_frame(&mut self, now: f64) -> Vec<String> {
        self.now.set(now);
        let dropped = &mut self.dropped;
        self.textures.retain(|key, (_, used)| {
            let keep = now - used.get() < COVER_KEEP_SECONDS;
            if !keep {
                dropped.insert(key.clone());
            }
            keep
        });
        self.missed.take().into_iter().collect()
    }
}

/// Covers come from the server a few at a time. Navidrome draws pictures
/// for about 20 requests at once, keeps 100 more waiting and answers the
/// rest "429 Too Many Requests"; klang asked for every cover of a page at
/// once (321 at Julia's first start), and each 429 was then kept on disk as
/// "this album has no cover" for a week.
const COVER_FETCHERS: usize = 5;
/// Tries per cover while the server is busy, before it waits for the next look.
const COVER_TRIES: u32 = 4;
/// A cover the server was too busy for is asked for again after this long.
const COVER_RETRY_SECONDS: f64 = 30.0;
/// What a cover file holds when there is no cover (kept for a week). An
/// empty file meant that before, also after a 429: those are asked again.
const NO_COVER: &[u8] = b"klang:no-cover";

type CoverJob = Box<dyn FnOnce(&CoverQueue) + Send>;

#[derive(Default)]
struct CoverQueue {
    state: std::sync::Mutex<CoverJobs>,
}

#[derive(Default)]
struct CoverJobs {
    /// Newest last, and taken from there: the covers on screen now go first.
    waiting: Vec<CoverJob>,
    running: usize,
    /// The server asked for a break: no cover is asked for before then.
    calm_until: Option<std::time::Instant>,
    /// The most fetches that ran at once.
    #[cfg(test)]
    peak: usize,
}

impl CoverQueue {
    fn push(self: &Arc<Self>, job: impl FnOnce(&CoverQueue) + Send + 'static) {
        let mut state = self.state.lock().unwrap();
        state.waiting.push(Box::new(job));
        if state.running < COVER_FETCHERS {
            state.running += 1;
            #[cfg(test)]
            {
                state.peak = state.peak.max(state.running);
            }
            let queue = self.clone();
            std::thread::spawn(move || queue.work());
        }
    }

    fn work(self: Arc<Self>) {
        loop {
            let job = {
                let mut state = self.state.lock().unwrap();
                match state.waiting.pop() {
                    Some(job) => job,
                    None => {
                        state.running -= 1;
                        return;
                    }
                }
            };
            job(&self);
        }
    }

    /// Wait out a break the server asked for.
    fn calm(&self) {
        loop {
            let until = self.state.lock().unwrap().calm_until;
            match until.map(|until| until.saturating_duration_since(std::time::Instant::now())) {
                Some(left) if !left.is_zero() => std::thread::sleep(left),
                _ => return,
            }
        }
    }

    /// The server was busy (try `attempt`): everyone waits a little, longer each time.
    fn back_off(&self, attempt: u32, why: &str) {
        let pause = std::time::Duration::from_millis(500 << attempt.min(4));
        let mut state = self.state.lock().unwrap();
        let now = std::time::Instant::now();
        if state.calm_until.is_none_or(|until| until <= now) {
            diag::note(format!("covers: {why}, all wait {:.1} s", pause.as_secs_f32()));
        }
        state.calm_until = Some(state.calm_until.map_or(now + pause, |until| until.max(now + pause)));
    }

    #[cfg(test)]
    fn peak(&self) -> usize {
        self.state.lock().unwrap().peak
    }
}

/// Whether a failed picture may well come on the next try: the server was
/// busy (429) or broke (5xx), or the connection did. Not "there is none".
fn cover_error_passes(error: &str) -> bool {
    let lower = error.to_lowercase();
    ["http 429", "http 408", "http 5", "http 401", "connect", "timed out", "timeout", "sending request", "dns", "decoding", "body"]
        .iter()
        .any(|hint| lower.contains(hint))
}

/// A picture for the app: from disk when it was fetched before, else from
/// the server (or the catalogue for "cat:", "artist:" and URL keys). Only
/// "there is none" is remembered; a busy server is asked again.
fn fetch_cover(client: &Client, queue: &CoverQueue, id: &str, cached: &std::path::Path) -> Msg {
    if let Ok(bytes) = std::fs::read(cached) {
        if bytes == NO_COVER {
            let fresh = std::fs::metadata(cached)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age.as_secs() < 7 * 24 * 3600);
            if fresh {
                return Msg::CoverFailed(id.to_owned());
            }
        } else if !bytes.is_empty() {
            return cover_msg(id.to_owned(), &bytes);
        }
    }
    for attempt in 0..COVER_TRIES {
        queue.calm();
        // "cat:" and "artist:" keys are pictures from outside the server.
        let fetched = if let Some(url) = id.strip_prefix(URL_PICTURE) {
            client.picture(url)
        } else if let Some(rest) = id.strip_prefix(CATALOGUE) {
            let (artist, album) = rest.split_once(SEP).unwrap_or((rest, ""));
            client.catalogue_cover(artist, album)
        } else if let Some(rest) = id.strip_prefix(ARTIST_IMAGE) {
            let (artist_id, name) = rest.split_once(SEP).unwrap_or((rest, ""));
            client.artist_image(artist_id, name)
        } else {
            client.cover(id, 400)
        };
        let _ = std::fs::create_dir_all(cached.parent().unwrap_or(std::path::Path::new(".")));
        match fetched {
            Ok(bytes) => {
                // Only a picture is kept: an answer that is none (a Subsonic
                // error comes as "200 OK") counts as "no cover", for a week.
                let message = cover_msg(id.to_owned(), &bytes);
                let picture = matches!(message, Msg::CoverImage(..));
                if !picture {
                    diag::note(format!("no cover: {} bytes that are no picture", bytes.len()));
                }
                let keep: &[u8] = if picture { &bytes } else { NO_COVER };
                let partial = cached.with_extension("partial");
                if std::fs::write(&partial, keep).is_ok() {
                    let _ = std::fs::rename(&partial, cached);
                }
                return message;
            }
            Err(error) if cover_error_passes(&error) => {
                queue.back_off(attempt, &diag::clean(&error));
            }
            Err(error) => {
                diag::note(format!("no cover: {}", diag::clean(&error)));
                let _ = std::fs::write(cached, NO_COVER);
                return Msg::CoverFailed(id.to_owned());
            }
        }
    }
    Msg::CoverLater(id.to_owned())
}

/// A cover's pixels, scaled down if huge, and its average colour.
fn decode_cover(bytes: &[u8]) -> Option<(egui::ColorImage, Option<egui::Color32>)> {
    let mut image = image::load_from_memory(bytes).ok()?;
    if image.width().max(image.height()) > COVER_MAX_PIXELS {
        image = image.thumbnail(COVER_MAX_PIXELS, COVER_MAX_PIXELS);
    }
    let rgba = image.to_rgba8();
    let (sum, count) = rgba.pixels().step_by(7).fold(([0u64; 3], 0u64), |(mut sum, count), px| {
        for channel in 0..3 {
            sum[channel] += px.0[channel] as u64;
        }
        (sum, count + 1)
    });
    let tint = (count > 0).then(|| {
        let mean = |channel: usize| (sum[channel] / count) as u8;
        egui::Color32::from_rgb(mean(0), mean(1), mean(2))
    });
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some((egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()), tint))
}

/// Decodes on the worker thread, so a page of covers coming back from disk
/// does not hold up a frame.
fn cover_msg(id: String, bytes: &[u8]) -> Msg {
    match decode_cover(bytes) {
        Some((pixels, tint)) => Msg::CoverImage(id, pixels, tint),
        None => Msg::CoverFailed(id),
    }
}

/// A day as "29.11.2026" from seconds since 1970 (UTC).
fn day_of(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{day:02}.{month:02}.{year}")
}

/// Whether the app is in the background (iPhone: home screen, lock screen,
/// another app in front). Elsewhere a hidden window simply is not drawn.
#[cfg(target_os = "ios")]
fn in_background() -> bool {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        // UIApplicationStateBackground
        !app.is_null() && { let state: isize = msg_send![app, applicationState]; state == 2 }
    }
}

#[cfg(not(target_os = "ios"))]
fn in_background() -> bool {
    false
}

/// The app icon for the window and the Dock when klang runs outside its bundle.
fn window_icon() -> egui::IconData {
    let decoded = image::load_from_memory(include_bytes!("../assets/icon/klang-256.png"))
        .map(|image| image.to_rgba8())
        .ok();
    match decoded {
        Some(rgba) => egui::IconData {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        },
        None => egui::IconData::default(),
    }
}

/// The running activity, to raise the on-screen keyboard: NativeActivity does
/// not do that by itself when a text field takes focus.
#[cfg(target_os = "android")]
static ANDROID_APP: std::sync::OnceLock<winit::platform::android::activity::AndroidApp> = std::sync::OnceLock::new();

/// Show the keyboard while egui wants text (and it is `allowed`), hide it after.
#[cfg(target_os = "android")]
fn sync_soft_keyboard(ctx: &egui::Context, allowed: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SHOWN: AtomicBool = AtomicBool::new(false);
    let wanted = allowed && ctx.output(|output| output.ime.is_some());
    if wanted != SHOWN.load(Ordering::Relaxed) {
        if let Some(app) = ANDROID_APP.get() {
            if wanted {
                app.show_soft_input(true);
            } else {
                app.hide_soft_input(true);
            }
        }
        SHOWN.store(wanted, Ordering::Relaxed);
    }
}

/// Android's entry point: the same app, laid out for the phone by its width,
/// or for the TV. eframe runs on an event loop of our own, so the remote's
/// media keys can be picked out first (`tv::Remote`).
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid as _;
    use winit::platform::run_on_demand::EventLoopExtRunOnDemand as _;
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info));
    if let Some(dir) = app.internal_data_path() {
        let _ = DATA_DIR.set(dir);
    }
    let _ = ANDROID_APP.set(app.clone());
    let mut event_loop = match winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event()
        .with_android_app(app.clone())
        .build()
    {
        Ok(event_loop) => event_loop,
        Err(error) => {
            log::error!("klang: {error}");
            return;
        }
    };
    let options = eframe::NativeOptions {
        android_app: Some(app),
        ..Default::default()
    };
    let eframe = eframe::create_native("klang", options, Box::new(|cc| Ok(Box::new(App::new(cc)))), &event_loop);
    if let Err(error) = event_loop.run_app_on_demand(&mut tv::Remote(eframe)) {
        log::error!("klang: {error}");
    }
}

/// The desktop app (and the iPhone, which starts the same binary): one window
/// with sidebar, content and player, or the phone layout when narrow.
pub fn run_desktop() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([820.0, 560.0])
            .with_title("klang")
            .with_icon(window_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "klang",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

//! The drawer and the stage share the playback timeline and highlight settings.
use super::*;
use playback::active_line;
use rust_glass::widgets::scroll::{scroll_to, set_scroll_offset};
use std::rc::Rc;

pub(super) use spotyrust_lyrics::{fill_at, interval};

// Use the playback clock so the wave freezes on pause and follows seeks.
fn wave(ms: u64, index: u64) -> f32 {
    let phase = (ms % 1200) as f32 / 1200. - index as f32 * 0.16;
    let attack = (ms.min(180) as f32 / 180.).powi(2);
    -(phase * std::f32::consts::TAU).sin() * attack
}

pub(super) fn dots(ui: &mut Ui, cx: f32, cy: f32, size: f32, color: Color, elapsed: Option<u64>) {
    draw_dots(ui, cx, cy, size, color, elapsed, 1.);
}

fn draw_dots(ui: &mut Ui, cx: f32, cy: f32, size: f32, color: Color, elapsed: Option<u64>, amplitude: f32) {
    let radius = size * 0.135;
    for i in 0..3 {
        let x = cx + (i as f32 - 1.) * size * 0.66;
        let y = cy + elapsed.map_or(0., |ms| wave(ms, i)) * size * 0.18 * amplitude;
        ui.painter().fill(rect(x-radius, y-radius, radius*2., radius*2.), radius, color);
    }
}

#[test]
fn dots_travel_left_to_right_on_playback_time() {
    for i in 0..3 {
        let peak = 300 + 192*i;
        assert_eq!(wave(0,i), 0.);
        assert!(wave(peak,i) < -0.999);
        assert!(wave(peak+600,i) > 0.999);
        assert_eq!(wave(peak,i),wave(peak+1200,i));
    }
}

impl Desk {
    pub fn verse(&mut self, ui: &mut Ui, a: Rect, song: &Track, pos: u64, big: bool, old: bool) {
        let key = Route::Lyrics(song.uri.clone());
        if !old && (song.uri.starts_with("spotify:track:") || local_files::is_local_uri(&song.uri)) {
            self.ensure(&key)
        }
        let page = self.pages.get(&key).cloned();
        let Some(Page::Lyrics(l)) = page.as_deref() else {
            if old {
                return;
            }
            if self.loading.contains_key(&key) {
                spinner(ui, a.center(), 1.);
                return;
            }
            center(ui, a, tr("Lyrics unavailable"), 21., Weight::Bold, WHITE);
            if (song.uri.starts_with("spotify:track:") || local_files::is_local_uri(&song.uri))
                && pill(
                    ui,
                    "retry",
                    Rect::from_center_size(a.center() + vec2(0., 54.), vec2(112., 36.)),
                    tr("Retry"),
                    Some(Icon::Repeat),
                    false,
                )
            {
                self.reload(key)
            }
            return;
        };
        if l.lines.is_empty() {
            center(ui, a, tr("Instrumental"), 22., Weight::Bold, MUTED);
            return;
        }
        let now = self.lyric_time(pos, old);
        let active = active_line(l, now);
        if !old && self.audio.is_playing() && !self.audio.audio_loading {
            if let Some(ms) = spotyrust_lyrics::next_line_delay(l, active, now) {
                ui.ctx.request_repaint_after(Duration::from_millis(ms.min(1000)));
            }
        }
        let sweep_time = if old { now } else { self.vocal_time(l, now) };
        let width = a.width().min(1380.);
        let immersive: bool = ui.ctx.get(Id::new("stage-idle"));
        let size = if immersive {
            (width * 0.062).clamp(34., 80.).min(a.height() * 0.24)
        } else if big {
            (width * 0.045).clamp(29., 64.)
        } else {
            20.
        } * [0.85, 1., 1.16][self.extra.lyric_size.min(2)];
        let wrap = width * if big { 0.83 } else { 0.90 };
        let style = TextStyle::new(size)
            .weight(Weight::Bold)
            .wrap(wrap)
            .align(if big {
                TextAlign::Center
            } else if l.is_rtl {
                TextAlign::Right
            } else {
                TextAlign::Left
            });
        let b = rect(a.center().x - width * 0.5, a.top(), width, a.height() - 30.);
        let provider = l
            .provider_display_name
            .as_deref()
            .or(l.provider.as_deref())
            .unwrap_or(tr("Lyrics"));
        center(
            ui,
            rect(b.left(), b.bottom() + 4., width, 24.),
            provider,
            12.,
            Weight::Medium,
            MUTED,
        );
        ui.in_rect(("verse", &song.uri, big, immersive), b, |ui| {
            let id = ui.make_id(("metric", wrap.to_bits(), size.to_bits(), l.lines.len()));
            let pad = size * 0.78;
            // Cache cumulative offsets once per layout. Scrolling then costs
            // two binary searches plus the rows that actually intersect the viewport.
            let offsets: Rc<Vec<f32>> = ui.ctx.try_get(id).unwrap_or_else(|| {
                let mut v = Vec::with_capacity(l.lines.len() + 1);
                let mut y = 0.0;
                v.push(y);
                for line in &l.lines {
                    y += ui.layout_text(&line.words, &style).size.y.max(size) + pad;
                    v.push(y);
                }
                let v = Rc::new(v);
                ui.ctx.set(id, v.clone());
                v
            });
            let height = |i: usize| offsets[i + 1] - offsets[i];
            let lead = if l.sync_type == "UNSYNCED" {
                0.
            } else {
                (b.height() - height(0)).max(0.) * 0.5
            };
            let tail = if l.sync_type == "UNSYNCED" {
                0.
            } else {
                (b.height() - height(l.lines.len()-1)).max(0.) * 0.5
            };
            let manual = ui.make_id("manual");
            if ui.ctx.input.scroll.y != 0. && ui.ctx.input.pointer.is_some_and(|p| b.contains(p)) {
                ui.ctx.set(manual, ui.ctx.time + 3.)
            }
            let resume = ui.ctx.try_get::<f64>(manual).unwrap_or(0.);
            let n = active.unwrap_or(0);
            let last = ui.ctx.try_get::<usize>(id.with("last"));
            let follow = !old
                && l.sync_type != "UNSYNCED"
                && ui.ctx.time >= resume
                && (last != Some(n) || resume > 0.);
            let fade = (b.height() * 0.22).min(size * 2.7);
            ScrollArea::new()
                .id("lines")
                .height(b.height())
                .fade(fade, fade)
                .show(ui, |ui| {
                    ui.spacing = 0.;
                    ui.space(lead);
                    let visible = visible_rows(&offsets, ui.clip.top() - ui.cursor.y,
                                               ui.clip.bottom() - ui.cursor.y);
                    ui.space(offsets[visible.start]);
                    for i in visible.clone() {
                        let line = &l.lines[i];
                        let r = row(ui, height(i));
                        if !ui.clip.intersects(&r) {
                            continue;
                        }
                        let (pressed, h) = if old {
                            (false, 0.)
                        } else {
                            let (response, h) = hit(ui, i, r, &line.words);
                            (response.clicked(), h)
                        };
                        if pressed && l.sync_type != "UNSYNCED" {
                            self.seek_active(
                                line.start_ms
                                    .saturating_add_signed(-(self.extra.offset as i64)),
                            );
                            ui.ctx.set(manual, 0.01f64)
                        }
                        let on = active == Some(i);
                        let lit = ui
                            .ctx
                            .animate_bool(id.with(("focus", i)), on, Tuning::new(0.42, 0.86))
                            .clamp(0., 1.);
                        let distance = ((r.center().y - b.center().y) / b.height()).abs();
                        let text = if line.words.trim().is_empty() {
                            "•  •  •"
                        } else {
                            &line.words
                        };
                        let layout = ui.layout_text(text, &style);
                        let origin = vec2(
                            if big {
                                b.center().x
                            } else if l.is_rtl {
                                b.right() - 8.
                            } else {
                                b.left() + 6.
                            },
                            r.center().y,
                        );
                        let x = if big {
                            origin.x - layout.size.x * 0.5
                        } else if l.is_rtl {
                            origin.x - layout.size.x
                        } else {
                            origin.x
                        };
                        let at = vec2(x, r.center().y - layout.size.y * 0.5);
                        let scale = 1.;
                        let sweep = on && !ui.ctx.theme.reduce_motion && !line.words.is_empty() && !self.extra.no_sweep && !self.extra.reduce;
                        let shade = if l.sync_type == "UNSYNCED" {
                            WHITE
                        } else {
                            let dim = (0.43 - distance * 0.78).clamp(0.16, 0.43);
                            let tint = song
                                .color
                                .map(Color::hex)
                                .unwrap_or(ACCENT)
                                .lerp(WHITE, 0.80);
                            tint.fade(dim).lerp(WHITE, h * 0.24)
                        };
                        if line.words.trim().is_empty() {
                            let motion = on && !self.extra.reduce && !ui.ctx.theme.reduce_motion;
                            let elapsed = motion.then(|| now.saturating_sub(line.start_ms));
                            let stop = l.lines.get(i + 1).map_or(song.duration_ms, |next| next.start_ms);
                            let settle = if stop > line.start_ms {
                                (stop.saturating_sub(now) as f32 / 180.).min(1.)
                            } else { 1. };
                            let color = shade.lerp(WHITE, lit.max(h * 0.50));
                            let cx = if big { origin.x } else if l.is_rtl { origin.x - size * 0.82 } else { origin.x + size * 0.82 };
                            draw_dots(ui, cx, origin.y, size, color, elapsed, settle * settle);
                            if motion && !old && self.audio.is_playing() {
                                ui.ctx.request_repaint_after(Duration::from_millis(if self.extra.eco { 33 } else { 16 }));
                            }
                        } else if sweep {
                            let length = interval(l, i, song.duration_ms);
                            ui.painter().text_scaled_fill(
                                at,
                                &layout,
                                [shade, Color::WHITE],
                                scale,
                                origin,
                                fill_at(line, sweep_time, length),
                            );
                            if !old
                                && self.audio.is_playing()
                                && now.saturating_sub(line.start_ms) < length
                            {
                                ui.ctx.request_repaint_after(Duration::from_millis(
                                    if self.extra.eco { 33 } else { 16 },
                                ))
                            }
                        } else {
                            let color = shade.lerp(WHITE, lit.max(h * 0.50));
                            ui.painter().text_scaled(at, &layout, color, scale, origin);
                        }
                    }
                    ui.space(offsets[l.lines.len()] - offsets[visible.end] + tail);
                });
            if follow {
                let y = (lead + offsets[n] + (height(n) - b.height()) * 0.5)
                    .max(0.);
                if last.is_none() {
                    set_scroll_offset(ui, "lines", vec2(0., y));
                    ui.ctx.request_repaint()
                } else {
                    scroll_to(ui, "lines", vec2(0., y))
                }
                ui.ctx.set(id.with("last"), n);
                ui.ctx.set(manual, 0f64)
            }
        });
    }
}
#[test]
#[ignore = "requires a graphics adapter"]
fn render_lyric_progress() {
    struct Demo;
    impl App for Demo {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            let a = ctx.screen;
            ctx.background().fill(a, 0., Color::hex(0x191927));
            region(ctx, "controls", a, |ui| {
                for (i, glyph) in [Icon::Shuffle, Icon::Repeat, Icon::RepeatOne, Icon::Shuffle]
                    .into_iter()
                    .enumerate()
                {
                    icon(
                        ui,
                        i,
                        rect(133. + i as f32 * 56., 10., 38., 38.),
                        glyph,
                        "",
                        i >= 2,
                    );
                }
                let line = lyrics::LyricLine {
                    words: "spotyrust".into(),
                    ..Default::default()
                };
                let layout = ui.layout_text(&line.words, &TextStyle::new(44.).weight(Weight::Bold));
                for (i, ms) in [0, 320, 480, 900].into_iter().enumerate() {
                    let p = vec2(236., 92. + 65. * i as f32);
                    ui.painter().text_scaled_fill(
                        p - layout.size * 0.5,
                        &layout,
                        [WHITE.fade(0.39), Color::WHITE],
                        1.,
                        p,
                        fill_at(&line, ms, 1000),
                    );
                }
            });
        }
    }
    let mut host = rust_glass::headless::Headless::new(472, 340, 1.).unwrap();
    host.settle(&mut Demo, 0.5);
    let frame = host.pixels();
    if let Some(path) = std::env::var_os("RUSTIFY_TEST_PREVIEW") {
        image::save_buffer(path, &frame, 472, 340, image::ColorType::Rgba8).unwrap();
    }
    let light = |y: usize| {
        frame[472 * 4 * y..472 * 4 * (y + 60)]
            .chunks_exact(4)
            .map(|p| p[0] as u64)
            .sum::<u64>()
    };
    // At halfway the left half is bright while the right half remains dim.
    let half = |y: usize, x: usize| -> i64 {
        (y..y+60).flat_map(|row| (x..x+236).map(move |col| row*472+col))
            .map(|i| frame[4*i] as i64).sum()
    };
    assert!(half(192, 0) - half(62, 0) > 3 * (half(192, 236) - half(62, 236)));
    assert!(light(62) < light(127) && light(127) < light(192) && light(192) < light(257));
}

fn visible_rows(offsets: &[f32], top: f32, bottom: f32) -> std::ops::Range<usize> {
    let count = offsets.len() - 1;
    let first = offsets.partition_point(|&y| y < top).saturating_sub(1).min(count);
    let end = offsets.partition_point(|&y| y <= bottom).min(count);
    first..end.max(first)
}

#[test]
fn visible_rows_cover_viewport() {
    let offsets = [0., 10., 35., 60., 100.];
    assert_eq!(visible_rows(&offsets, 12., 50.), 1..3);
    assert_eq!(visible_rows(&offsets, -5., 110.), 0..4);
    assert!(visible_rows(&offsets, -50., -1.).is_empty());
    assert!(visible_rows(&offsets, 101., 110.).is_empty());
}

#[test]
fn lyric_lead_applies_once_and_respects_reset() {
    let mut prefs: Extras = serde_json::from_str(r#"{"offset":-50}"#).unwrap();
    assert!(prefs.migrate_lyric_lead());
    assert_eq!(prefs.offset, -50);
    prefs.offset = 0;
    let mut restored: Extras = serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
    assert!(!restored.migrate_lyric_lead());
    assert_eq!(restored.offset, 0);
    let mut new = Extras::default();
    new.migrate_lyric_lead();
    assert_eq!(new.offset, 0);
    let mut previous = Extras { lyric_lead_applied: true, offset: 150, ..Default::default() };
    previous.migrate_lyric_lead();
    assert_eq!(previous.offset, 0);
}

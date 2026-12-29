//! Pages: what a playlist, an album, a person or a search result looks like.
use super::*;
use changes::Change;
use library::{readable, Rows};
use menus::Menu;
use rust_glass::widgets::scroll::{restore_scroll_offset, scroll_offset, scroll_position, scroll_to};
use std::hash::Hash;

/// A shared spring stretches the list around the pointer. No per-track
/// animation state survives scrolling through a long playlist.
#[derive(Clone, Copy, Default)]
pub(super) struct ScrollTrail {
    sample: Option<(f64, f32)>,
    lag: f32,
    velocity: f32,
    anchor: f32,
}

impl ScrollTrail {
    pub(super) fn padding(self) -> f32 { self.lag.abs() }

    fn step(&mut self, time: f64, offset: f32, anchor: f32) {
        let prev = self.sample.replace((time, offset));
        let Some((then, old)) = prev else { return; };
        let dt = (time - then) as f32;
        let delta = offset - old;
        if !(0.0..=0.15).contains(&dt) || delta.abs() > 320. {
            self.lag = 0.;
            self.velocity = 0.;
            return;
        }
        if self.lag == 0. && delta == 0. { return; }
        if self.lag == 0. { self.anchor = anchor; }
        // Critically damped return, integrated analytically at any refresh rate.
        // Dissipate stored motion on reversal instead of pulling against
        // the next gesture. Scale by elapsed time, not by frame count.
        if delta * self.lag < 0. {
            let brake = (-36. * dt).exp();
            self.velocity *= brake;
            self.lag *= brake;
        }
        let rate = 32.;
        let decay = (-rate * dt).exp();
        let k = self.velocity + self.lag * rate;
        self.velocity = (self.velocity - k * rate * dt) * decay;
        self.lag = (self.lag + k * dt) * decay;
        let speed = (delta.abs() / dt.max(0.001) / 1400.).min(1.);
        self.lag = (self.lag + delta * (0.055 + 0.29 * speed)).clamp(-24., 24.);
        if self.lag.abs() < 0.06 && delta == 0. && self.velocity.abs() < 2. {
            self.lag = 0.;
            self.velocity = 0.;
        }
    }

    pub(super) fn shift(self, clip: Rect, y: f32) -> Vec2 {
        if self.lag == 0. { return Vec2::ZERO; }
        let distance = ((y - self.anchor).abs() / clip.height().max(320.)).min(1.);
        vec2(0., self.lag * distance)
    }
}

#[test]
fn scrolling_trail_is_bounded_and_settles_without_per_row_state() {
    let mut trail = ScrollTrail::default();
    let clip = rect(0., 0., 500., 600.);
    trail.step(0., 200., 300.);
    trail.step(0.016, 300., 300.);
    assert_eq!(trail.padding(), 24.);
    assert_eq!(trail.shift(clip, 300.).y, 0.);
    assert_eq!(trail.shift(clip, 100.).y, 8.);
    trail.step(0.032, 200., 300.);
    assert!(trail.shift(clip, 500.).y < 0.);
    for n in 3..40 { trail.step(n as f64 * 0.016, 200., 300.); }
    assert_eq!(trail.padding(), 0.);
    trail.step(0.65, 2000., 300.);
    assert_eq!(trail.padding(), 0.);
}

#[test]
fn reverse_scroll_follows_new_direction_at_60_and_120_hz() {
    for hz in [60, 120] {
        let mut trail = ScrollTrail::default();
        let mut offset = 0.;
        let mut time = 0.;
        trail.step(time, offset, 300.);
        for (frames, speed) in [(hz/6, 750.), (hz/30, -750.), (hz/3, 0.)] {
            for _ in 0..frames {
                time += 1. / hz as f64;
                offset += speed / hz as f32;
                trail.step(time, offset, 300.);
            }
            if speed > 0. { assert!(trail.lag > 0.); }
            if speed < 0. { assert!(trail.lag < 0.); }
            if speed == 0. { assert_eq!(trail.padding(), 0.); }
        }
    }
}

/// Lines of a table get no longer than this on a very wide window.
const PAGE: f32 = 2200.;
/// Settings and other pages of text and switches.
const TEXT: f32 = 880.;
/// Height of a page head, which is also its cover.
const HEAD: f32 = 132.;
const TIGHT_HEAD: f32 = 112.;
/// Height of a compact card.
const ENTRY: f32 = 64.;
/// Below this width a page gives its covers up to keep names readable.
pub const TIGHT: f32 = 440.;
const SEARCH_FILTERS: &[&str] = &[
    "All",
    "Tracks",
    "Albums",
    "Playlists",
    "Profiles",
    "Artists",
    "Podcasts & Shows",
    "Audiobooks",
    "Authors",
];

/// What the head of a playlist, album, artist, song or podcast says.
struct Head<'a> {
    title: &'a str,
    /// Known facts only, so a missing year leaves no gap behind.
    facts: Vec<String>,
    text: String,
    art: &'a ImageSet,
    artists: &'a [ArtistRef],
    /// Account the playlist belongs to, when that is somebody else.
    owner: &'a str,
    owner_id: &'a str,
    round: bool,
    verified: bool,
    liked: bool,
    /// What saving this page stores. `None` when it cannot be saved.
    saves: Option<LibraryKind>,
    own: bool,
    /// Playlist page URI when this page can be downloaded for offline listening.
    download: Option<&'a str>,
    rows: Rows<'a>,
}
impl<'a> Head<'a> {
    fn of(p: &'a Page) -> Option<Self> {
        let count = |n: u64, one: &str, many: &str| {
            let count = format_count(n);
            tf(if n == 1 { one } else { many }, &[("count", &count)])
        };
        let long = |ms: u64| if ms < 60_000 { String::new() } else { format_duration_long(ms) };
        let (name, uri, tracks) = p.playback()?;
        let mut h = Head {
            title: name,
            facts: Vec::new(),
            text: String::new(),
            art: match p {
                Page::List(l) => &l.art,
                Page::Album(a) => &a.art,
                Page::Artist(a) => &a.art,
                Page::Track(t) => &t.art,
                Page::Show(s, _) => &s.show.art,
                _ => return None,
            },
            artists: &[],
            owner: "",
            owner_id: "",
            round: false,
            verified: false,
            liked: false,
            saves: None,
            own: false,
            download: None,
            rows: Rows { name, uri, tracks, order: None, own: None, limit: usize::MAX, art: true },
        };
        match p {
            Page::List(l) => {
                h.liked = l.uri == LIKED;
                h.own = !h.liked && l.owner == "You";
                h.saves = (!h.liked && !h.own).then_some(LibraryKind::Playlist);
                h.download = Some(&l.uri);
                h.rows.own = h.own.then_some(l);
                h.text = strip_html(&l.description);
                if h.saves.is_some() && readable(&l.owner) && l.owner != "Unknown" {
                    h.owner = &l.owner;
                    h.owner_id = &l.owner_id
                }
                h.facts = vec![count(l.total_tracks, "{count} song", "{count} songs"), long(l.total_ms)];
            }
            Page::Album(a) => {
                h.artists = &a.artists;
                h.saves = Some(LibraryKind::Album);
                h.rows.art = false;
                h.facts = vec![a.year.clone(), count(a.tracks.len() as u64, "{count} song", "{count} songs"), long(a.total_ms)];
            }
            Page::Artist(a) => {
                h.round = true;
                h.verified = a.verified;
                h.saves = Some(LibraryKind::Artist);
                h.facts = vec![
                    tf("{count} monthly listeners", &[("count", &format_count(a.monthly_listeners))]),
                    tf("{count} followers", &[("count", &format_count(a.followers))]),
                ];
            }
            Page::Track(t) => {
                h.artists = &t.artists;
                h.facts = vec![t.album.as_ref().map_or_else(String::new, |a| a.name.clone()), format_ms(t.duration_ms)];
            }
            Page::Show(s, _) => {
                let book = s.show.is_audiobook;
                h.saves = Some(if book { LibraryKind::Audiobook } else { LibraryKind::Show });
                h.text = strip_html(&s.show.description);
                h.facts = vec![
                    s.show.publisher.clone(),
                    if book {
                        count(s.total_episodes, "{count} chapter", "{count} chapters")
                    } else {
                        count(s.total_episodes, "{count} episode", "{count} episodes")
                    },
                ];
            }
            _ => (),
        }
        h.facts.retain(|f| !f.is_empty());
        if h.title.is_empty() {
            h.title = tr("Untitled");
        }
        Some(h)
    }
}
/// "2026-12-22T19:00:00Z" as "December 22", or with its `year`. Nothing for a date that is not one.
fn day(stamp: &str, year: bool) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let mut parts = stamp.split('T').next().unwrap_or_default().split('-');
    let y = parts.next().unwrap_or_default();
    let mut number = || parts.next().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    let (m, d) = (number(), number());
    if !(1..=12).contains(&m) || d == 0 {
        return String::new();
    }
    if i18n::current() != Language::English {
        return if i18n::current() == Language::Spanish {
            if year {
                format!("{d:02}/{m:02}/{y}")
            } else {
                format!("{d:02}/{m:02}")
            }
        } else if year {
            format!("{d:02}.{m:02}.{y}")
        } else {
            format!("{d:02}.{m:02}")
        };
    }
    let month = MONTHS[m - 1];
    if year { format!("{month} {d}, {y}") } else { format!("{month} {d}") }
}
/// Compact cards next to each other.
fn columns(ui: &Ui) -> usize {
    (ui.available_width() / 310.).floor().clamp(2., 4.) as usize
}
fn is_liked(uri: &str) -> bool {
    uri == LIKED || uri == LIKED_SONGS_URI
}
/// The pointer is in the visible part of `a`, whichever widget there takes the press.
fn inside(ui: &Ui, a: Rect) -> bool {
    ui.ctx.input.pointer.is_some_and(|p| a.contains(p) && ui.clip.contains(p))
}
fn fallback(c: &Card) -> Icon {
    if is_liked(&c.uri) { Icon::Heart } else { Icon::Music }
}
/// The one entry that is playing now: the last play of the song, or else of the list it comes
/// from. An evening with one record leaves both in the history many times over.
fn playing_now(items: &[RecentItem], song: &str, list: &str) -> Option<usize> {
    let last = |uri: &str| items.iter().position(|i| !uri.is_empty() && (i.uri == uri || is_liked(&i.uri) && is_liked(uri)));
    last(song).or_else(|| last(list))
}

impl Desk {
    pub fn page(&mut self, ui: &mut Ui, route: &Route, p: Option<&Page>) {
        let covers = matches!((route, p), (Route::Home(_), _) | (_, Some(Page::Library(_) | Page::Search(..) | Page::Recent(_) | Page::Browse(_) | Page::User(_))));
        let draw = |ui: &mut Ui| match (route, p) {
            (Route::Settings, _) => self.settings(ui),
            (Route::Home(id), _) => self.home(ui, route, id, p),
            (_, None) => self.pending(ui, route),
            (Route::Recents(from), Some(Page::Recent(r))) => self.recents(ui, *from, r),
            (_, Some(p)) => match p {
                Page::Library(_) => self.library_page(ui, route),
                Page::Search(s) => self.results(ui, s),
                Page::Browse(cards) => self.browse(ui, cards),
                Page::List(_) | Page::Album(_) | Page::Artist(_) | Page::Track(_) | Page::Show(..) => self.collection(ui, p),
                Page::Episode(e) => self.episode(ui, e),
                Page::User(u) => self.user(ui, route, u),
                Page::Files(ts) => self.files(ui, ts),
                _ => (),
            },
        };
        if *route == Route::Settings {
            return ui.with_max_width(TEXT, draw);
        }
        let most = if covers { f32::MAX } else if matches!(p, Some(Page::Episode(_))) { TEXT } else { PAGE };
        // Narrower pages keep the left edge of the others, so titles do not jump.
        let w = ui.available_width().min(most);
        ui.vertical(w, draw)
    }
    fn search_filters(&self, ui: &mut Ui) -> usize {
        let mut selected = self.v.search_filter;
        let full = ui.available_width();
        let gap = 8.;
        let mut lines: Vec<Vec<(usize, f32)>> = Vec::new();
        let mut line = Vec::new();
        let mut used = 0.;
        for (i, label) in SEARCH_FILTERS.iter().enumerate() {
            let w = ui.ctx.measure(tr(label), 13.5, Weight::Semibold).x + 26.;
            if !line.is_empty() && used + w > full {
                lines.push(std::mem::take(&mut line));
                used = 0.;
            }
            used += w + gap;
            line.push((i, w));
        }
        if !line.is_empty() {
            lines.push(line);
        }
        for line in lines {
            let r = row(ui, 34.);
            let mut x = r.left();
            for (i, w) in line {
                let b = rect(x, r.top() + 1., w, 32.);
                if pill(
                    ui,
                    ("search-filter", i),
                    b,
                    tr(SEARCH_FILTERS[i]),
                    None,
                    self.v.search_filter == i,
                ) {
                    selected = i;
                }
                x += w + gap;
            }
        }
        selected
    }
    /// The page of `route` in its scroll area. Search keeps its filters above
    /// the area, and every filter scrolls on its own. Returns how far the
    /// page is scrolled.
    pub fn page_view(
        &mut self,
        ui: &mut Ui,
        route: &Route,
        p: Option<&Page>,
        area: Rect,
        insets: (f32, f32),
        fade: (f32, f32),
    ) -> f32 {
        let search = matches!(route, Route::Search(q) if !q.is_empty());
        let filter = if search { self.v.search_filter } else { 0 };
        let key = (route.clone(), filter);
        let mut selected = filter;
        let mut position = 0.;
        ui.in_rect(&key, area, |ui| {
            let mut top_inset = insets.0;
            let mut view_top = area.top() + insets.0;
            if search {
                ui.spacing = 0.;
                ui.space(insets.0);
                selected = self.search_filters(ui);
                ui.space(6.);
                top_inset = 4.;
                view_top = ui.next_pos().y;
                if let Some(place) = self.v.search_scroll.get_mut(&key).filter(|_| p.is_some()) {
                    if place.resized(area.width()) || scroll_offset(ui, "page").y == 0. {
                        restore_scroll_offset(ui, "page", vec2(0., place.y));
                    }
                }
                self.v.search_list = None;
            }
            let trail_id = ui.make_id("page-scroll-trail");
            let animate = !self.extra.reduce && !ui.ctx.theme.reduce_motion && !self.v.rendering_old
                && (matches!(route, Route::Home(_)) || matches!(p, Some(Page::List(_))));
            ScrollArea::new()
                .id("page")
                .height(ui.available_height())
                .fade(fade.0, fade.1)
                .insets(top_inset, insets.1)
                .show(ui, |ui| {
                    ui.spacing = 10.;
                    let lag = if animate {
                        let mut trail: ScrollTrail = ui.ctx.get(trail_id);
                        let offset = view_top - ui.max_rect.top();
                        let anchor = ui.ctx.input.pointer.map_or(area.center().y, |p| p.y);
                        trail.step(ui.ctx.time, offset, anchor.clamp(area.top(), area.bottom().max(area.top())));
                        ui.ctx.set(trail_id, trail);
                        if trail.padding() > 0. { ui.ctx.request_repaint(); }
                        trail
                    } else { ScrollTrail::default() };
                    #[cfg(feature = "lab")]
                    if !self.v.rendering_old {
                        ui.ctx.set(Id::new("lab-trail"), lag.padding());
                    }
                    let prior = self.v.page_lag;
                    self.v.page_lag = lag;
                    self.page(ui, route, p);
                    self.v.page_lag = prior;
                });
            position = scroll_position(ui, "page").y;
            if search && p.is_some() && !self.v.rendering_old {
                let y = scroll_offset(ui, "page").y;
                if y > 0.5 {
                    let list = self
                        .v
                        .search_list
                        .map(|(k, top)| (k, top - view_top + position));
                    let place = self.v.search_scroll.entry(key.clone()).or_default();
                    place.scrolled(y);
                    if place.laid_out(list, area.width()) {
                        restore_scroll_offset(ui, "page", vec2(0., place.y));
                        ui.ctx.request_repaint();
                    }
                } else {
                    self.v.search_scroll.remove(&key);
                }
            }
        });
        // The scroll area keeps its original filter's widget ID for this frame.
        if selected != filter && !self.v.rendering_old {
            self.v.search_filter = selected;
            ui.ctx.request_repaint();
        }
        position
    }
    /// What a route shows before its page is there: the reason it failed, or its outline.
    fn pending(&mut self, ui: &mut Ui, route: &Route) {
        if let Some(why) = self.errors.get(route).copied() {
            lower(ui);
            if state(ui, Icon::Wifi, tr("Couldn’t open this page"), why, Some((tr("Try again"), Icon::Repeat))) {
                self.reload(route.clone())
            }
        } else {
            lower(ui);
        }
    }

    // ----- collections -----

    fn collection(&mut self, ui: &mut Ui, p: &Page) {
        let mut liked_list = false;
        let mut order: Option<std::rc::Rc<[usize]>> = None;
        let sorted = |ctx: &mut Context, desk: &Desk, tracks: &[Track], sort: PlaylistSortSetting| {
            if sort.key == PlaylistSort::Custom || tracks.len() < 2 { return None; }
            let owner = desk.pages.get(&desk.route).filter(|page| std::ptr::eq(page.as_ref(), p));
            Some(library::cached_order(ctx, Id::new("playlist-order"), owner, sort,
                || playlist_sort_order(tracks, sort)))
        };
        let mut sort_setting: Option<PlaylistSortSetting> = None;
        if let Page::List(l) = p {
            liked_list = l.uri == LIKED || l.uri == LIKED_SONGS_URI || self.route.uri() == LIKED;
            let sort = self.playlist_sort_for(&l.uri, liked_list);
            sort_setting = Some(sort);
            order = sorted(ui.ctx, self, &l.tracks, sort);
        }
        let Some(h) = Head::of(p) else { return };
        ui.spacing = 0.;
        self.head(ui, &h, order.as_deref());
        ui.space(12.);
        if !h.text.is_empty() {
            self.blurb(ui, h.rows.uri, &h.text, 2);
            ui.space(12.);
        }
        let own = h.own;
        match p {
            Page::Show(s, tracks) => self.episodes(ui, s, tracks),
            Page::Artist(a) => {
                if !h.rows.tracks.is_empty() {
                    section_title(ui, tr("Popular"));
                    self.some_rows(ui, h.rows, 5)
                }
                self.shelf_strip(ui, "Albums", &a.albums);
                self.shelf_strip(ui, "Singles & EPs", &a.singles);
                let bio = strip_html(&a.bio);
                if !bio.is_empty() {
                    ui.space(24.);
                    section_title(ui, tr("About"));
                    ui.space(4.);
                    self.blurb(ui, "bio", &bio, 5)
                }
            }
            _ if h.rows.tracks.is_empty() => {
                let action = own.then_some((tr("Find songs"), Icon::Search));
                if state(ui, Icon::Music, tr("No songs here yet"), if own { tr("Search for one and add it from its menu") } else { tr("Check back later") }, action) {
                    self.v.focus_search = true;
                    self.go(Route::Search(String::new()))
                }
            }
            Page::Track(t) => self.song(ui, t, h.rows),
            Page::List(l) => {
                let picked = self.playlist_sort_control(ui, &l.uri, liked_list);
                if Some(picked) != sort_setting {
                    order = sorted(ui.ctx, self, &l.tracks, picked);
                }
                ui.space(8.);
                let art = h.rows.art && ui.available_width() >= TIGHT;
                self.rows(ui, Rows { art, order: order.as_deref(), ..h.rows });
            }
            _ => {
                let art = h.rows.art && ui.available_width() >= TIGHT;
                self.rows(ui, Rows { art, order: None, ..h.rows });
                if let Page::Album(a) = p {
                    ui.space(16.);
                    para(ui, &a.copyright)
                }
            }
        }
    }
    fn playlist_sort_control(&mut self, ui: &mut Ui, uri: &str, liked: bool) -> PlaylistSortSetting {
        let current = self.playlist_sort_for(uri, liked);
        let choices: &[PlaylistSort] = if liked { &LIKED_SORTS } else { &PLAYLIST_SORTS };
        let labels: Vec<&str> = choices.iter().map(|k| playlist_sort_label(*k, liked)).collect();
        let mut idx = choices.iter().position(|k| *k == current.key).unwrap_or(0);
        let a = row(ui, 38.);
        let combo_w = (a.width() * 0.4).clamp(150., 240.);
        let combo = sub(a, 0., 2., combo_w, 34.);
        let picked = ui.in_rect(("playlist-sort", uri), combo, |ui| {
            ComboBox::new(&mut idx, &labels)
                .width(combo.width())
                .max_height(230.)
                .show(ui)
        });
        let mut next = current;
        if picked {
            if let Some(key) = choices.get(idx).copied() {
                next = PlaylistSortSetting::new(key);
            }
        }
        if next.key != PlaylistSort::Custom {
            let dir = sub(a, combo_w + 6., 3., 32., 32.);
            let label = if next.desc { tr("Descending") } else { tr("Ascending") };
            if icon(
                ui,
                ("playlist-sort-dir", uri),
                dir,
                if next.desc { Icon::ArrowDown } else { Icon::ArrowUp },
                label,
                false,
            ) {
                next.desc = !next.desc;
            }
        }
        if next != current {
            self.extra.playlist_sort.insert(uri.to_string(), next);
            self.save();
        }
        next
    }
    /// One song makes a short page, so it is shown among the rest of its album.
    fn song(&mut self, ui: &mut Ui, t: &Track, alone: Rows) {
        let album = t.album.as_ref().filter(|a| a.uri.starts_with("spotify:album:")).map(|a| Route::item(&a.uri));
        if let Some(r) = &album {
            self.ensure(r)
        }
        match album.as_ref().and_then(|r| self.pages.get(r).cloned()).as_deref() {
            Some(Page::Album(a)) if a.tracks.len() > 1 => {
                section_title(ui, &tf("From {title}", &[("title", &a.title)]));
                self.rows(ui, Rows { name: &a.title, uri: &a.uri, tracks: &a.tracks, order: None, own: None, limit: usize::MAX, art: false })
            }
            _ => {
                // Wait for the album page instead of briefly flashing the
                // single-track fallback (with cover) before the album rows.
                if album
                    .as_ref()
                    .is_some_and(|r| !self.pages.contains_key(r) && !self.errors.contains_key(r))
                {
                    return;
                }
                self.rows(ui, alone)
            }
        }
    }
    /// Where the cover of a page head is while the page is not scrolled.
    pub fn hero_slot(body: Rect, inset: f32) -> Rect {
        let w = body.width().min(PAGE);
        let z = if w < TIGHT { TIGHT_HEAD } else { HEAD };
        rect(body.left(), body.top() + inset, z, z)
    }
    /// The cover of a page head, unless it is still on its way from the card that opened the page.
    fn hero_cover(&mut self, ui: &mut Ui, a: Rect, art: &ImageSet, round: bool, fallback: Icon) {
        if !self.v.rendering_old {
            self.v.hero_current = Some((self.route.clone(), a));
            if let Some(b) = self.v.morph_back.as_mut().filter(|b| b.dest == self.route && b.hero.is_none()) {
                b.hero = Some(a)
            }
        }
        if !self.morph_hides_hero(ui.ctx.time) {
            self.cover(ui, a, art, round, fallback)
        }
    }
    /// Cover, name, facts and actions within the height of the cover.
    fn head(&mut self, ui: &mut Ui, h: &Head, order: Option<&[usize]>) {
        let tight = ui.available_width() < TIGHT;
        let (z, gap, size, line) = if tight { (TIGHT_HEAD, 16., 22., 28.) } else { (HEAD, 24., 30., 40.) };
        let a = row(ui, z);
        self.hero_cover(ui, sub(a, 0., 0., z, z), h.art, h.round, if h.liked { Icon::Heart } else { Icon::Music });
        let b = Rect { min: vec2(a.left() + z + gap, a.top()), max: a.max };
        let w = b.width();
        self.head_title(ui, sub(b, 0., 0., w, line), h.title, size, h.verified);
        let mut y = line;
        if !h.artists.is_empty() {
            let t = Track { artists: h.artists.to_vec(), ..Default::default() };
            self.artist_line(ui, ui.make_id("by"), sub(b, 0., y, w, 20.), &t, 14.);
            y += 20.;
        }
        let mut x = 0.;
        if !h.owner.is_empty() {
            x = ui.ctx.measure(h.owner, 14., Weight::Regular).x;
            if link_text_ex(ui, "owner", sub(b, 0., y, w, 20.), h.owner, 14., Weight::Regular, MUTED).0 {
                self.go(Route::User(format!("spotify:user:{}", h.owner_id)))
            }
        }
        let more = if x > 0. && !h.facts.is_empty() { ", " } else { "" };
        text(ui, sub(b, x, y, w - x, 20.), &format!("{more}{}", h.facts.join(", ")), 14., Weight::Regular, MUTED);
        self.actions(ui, sub(b, 0., z - 44., w, 44.), h, order)
    }
    fn head_title(&mut self, ui: &mut Ui, a: Rect, title: &str, size: f32, verified: bool) {
        let name = sub(a, 0., 0., a.width() - if verified { 32. } else { 0. }, a.height());
        text(ui, name, title, size, Weight::Bold, WHITE);
        let full = ui.ctx.measure(title, size, Weight::Bold).x;
        if verified {
            verified_badge(ui, vec2(a.left() + full.min(name.width()) + 18., a.center().y + 1.), size * 0.74)
        }
        if full > name.width() {
            let r = ui.interact(ui.make_id("name"), name, Sense::Hover);
            if r.hovered {
                tooltip(ui.ctx, r.id, name, title)
            }
        }
    }
    /// Play, shuffle, save and more, left-aligned in `a` (44 high).
    fn actions(&mut self, ui: &mut Ui, a: Rect, h: &Head, order: Option<&[usize]>) {
        let (name, uri, raw) = (h.rows.name, h.rows.uri, h.rows.tracks);
        // Materialize the playback queue only on Play or Shuffle.
        let queue = || -> std::borrow::Cow<'_, [Track]> {
            match order {
                None => std::borrow::Cow::Borrowed(raw),
                Some(o) => std::borrow::Cow::Owned(o.iter().filter_map(|&i| raw.get(i).cloned()).collect()),
            }
        };
        let on = self.audio.is_context_active(uri);
        let mut x = 0.;
        if !raw.is_empty() {
            if play(ui, "context", sub(a, 0., 0., 44., 44.), on && self.audio.is_playing(), on && self.audio.audio_loading) {
                if on { self.toggle() } else { self.start(name, uri, &queue(), 0) }
            }
            x = 58.;
            // Episodes have an order, and one song has nothing to shuffle.
            if raw.len() > 1 && !uri.starts_with("spotify:show:") {
                if icon(ui, "random", sub(a, 54., 2., 40., 40.), Icon::Shuffle, tr("Shuffle"), on && self.audio.shuffle) {
                    if on {
                        self.toggle_shuffle_active()
                    } else {
                        self.player.set_shuffle(true);
                        self.start(name, uri, &queue(), ui.ctx.frame as usize % raw.len())
                    }
                }
                x = 104.
            }
        }
        if let Some(kind) = h.saves {
            let saved = self.saved(uri);
            let label = match (matches!(kind, LibraryKind::Artist | LibraryKind::Show), saved) {
                (true, true) => tr("Following"),
                (true, false) => tr("Follow"),
                (false, true) => tr("Saved"),
                (false, false) => tr("Save"),
            };
            let i = if saved { Icon::Check } else { Icon::Plus };
            // In the smallest window with a side panel the words would push the menu out of the page.
            let words = a.width() >= x + 164.;
            let pressed = if words { pill(ui, "save", sub(a, x, 4., 116., 36.), label, Some(i), false) } else { icon(ui, "save", sub(a, x, 2., 40., 40.), i, label, saved) };
            if pressed {
                let item = LibraryItem { name: name.into(), uri: uri.into(), kind, art: h.art.clone(), ..Default::default() };
                self.change(ui.ctx, Change::Save(item, !saved))
            }
            x += if words { 124. } else { 44. };
        }
        if let Some(uri) = h.download {
            let uri = canonical_uri(uri);
            let active = self.download.as_ref().filter(|d| d.uri == uri);
            let (label, symbol, on, kind) = if let Some(d) = active {
                let label = if d.canceling {
                    tr("Canceling…").to_string()
                } else if d.total > 0 {
                    tf(
                        "Downloading {done} of {total}",
                        &[("done", &d.done.to_string()), ("total", &d.total.to_string())],
                    )
                } else {
                    tr("Downloading…").to_string()
                };
                (label, if d.canceling { Icon::Check } else { Icon::Close }, d.canceling, 1u8)
            } else if self.is_downloaded(&uri) {
                (tr("Downloaded").to_string(), Icon::Check, true, 2)
            } else {
                (tr("Download").to_string(), Icon::Download, false, 0)
            };
            let pill_w = ui.ctx.measure(&label, 14., Weight::Semibold).x + 51.;
            let words = a.width() >= x + pill_w + 48.;
            let icon_only = !words && a.width() >= x + 44. + 40. + 4.;
            if words || icon_only {
                let w = if words { pill_w.max(96.) } else { 40. };
                let pressed = if words {
                    pill(ui, "download", sub(a, x, 4., w, 36.), &label, Some(symbol), on)
                } else {
                    icon(ui, "download", sub(a, x, 2., 40., 40.), symbol, &label, on)
                };
                if pressed {
                    match kind {
                        1 => self.cancel_download(ui.ctx, &uri),
                        2 => self.remove_download(ui.ctx, &uri),
                        _ => self.start_download(ui.ctx, &uri),
                    }
                }
                x += w + 8.;
            }
        }
        if icon(ui, "more", sub(a, x, 2., 40., 40.), Icon::Ellipsis, tr("More options"), false) {
            self.popup(ui.ctx, Menu::Details(uri.into(), name.into(), h.own))
        }
    }
    /// Running text cut to a few lines, with a way to read the rest.
    fn blurb(&mut self, ui: &mut Ui, key: &str, s: &str, lines: usize) {
        let w = ui.available_width().min(680.);
        let open = self.v.opened.contains(key);
        let short = clamp(ui, s, 13.5, Weight::Regular, w, lines);
        let whole = ui.layout_text(s, &TextStyle::new(13.5).wrap(w));
        let l = if open { whole.clone() } else { short.clone() };
        let a = row(ui, l.size.y);
        ui.painter().text(a.min, &l, MUTED);
        if whole.size.y > short.size.y + 1. {
            let a = row(ui, 24.);
            if link_text_ex(ui, ("read", key), a, if open { tr("Show less") } else { tr("Show more") }, 13., Weight::Semibold, WHITE).0 && !self.v.opened.remove(key) {
                self.v.opened.insert(key.into());
            }
        }
    }
    /// The first rows, and the rest in place when asked for.
    fn some_rows(&mut self, ui: &mut Ui, list: Rows, few: usize) {
        let (all, key) = (list.tracks.len(), format!("{:?}", self.route));
        let open = self.v.opened.contains(&key);
        let art = ui.available_width() >= TIGHT;
        self.rows(ui, Rows { limit: if open { usize::MAX } else { few }, art, ..list });
        if all > few {
            ui.space(8.);
            let label = if open {
                tr("Show fewer").to_string()
            } else {
                tf("Show all {count} songs", &[("count", &all.to_string())])
            };
            let w = ui.ctx.measure(&label, 13., Weight::Semibold).x + 28.;
            let a = row(ui, 32.);
            if chip(ui, ("all", &key), sub(a, 0., 0., w, 32.), &label, 13., false) && !self.v.opened.remove(&key) {
                self.v.opened.insert(key);
            }
        }
    }
    fn episodes(&mut self, ui: &mut Ui, s: &ShowPage, tracks: &[Track]) {
        section_title(ui, if s.show.is_audiobook { tr("Chapters") } else { tr("Episodes") });
        ui.space(4.);
        if s.episodes.is_empty() {
            state(ui, Icon::Mic, tr("Nothing here yet"), tr("New episodes show up on this page"), None);
        }
        for (i, (e, t)) in s.episodes.iter().zip(tracks).enumerate() {
            let b = sub(row(ui, 68.), 0., 0., ui.available_width(), 66.);
            if !ui.clip.intersects(&b) {
                continue;
            }
            self.v.menu_target(ui.ctx, b, || Menu::track(t.clone(), None));
            let (r, _) = hit(ui, ("episode", &e.uri), b, &e.name);
            let on = self.current(&e.uri);
            let h = ui.ctx.animate_bool(r.id.with("inside"), r.hovered || self.over(ui, b), Tuning::SNAP);
            ui.painter().fill(b, 14., Color::white(0.075 * h).lerp(ACCENT.fade(0.13), on as u8 as f32));
            self.cover(ui, sub(b, 8., 7., 52., 52.), &e.art, false, Icon::Mic);
            let w = b.width() - 76. - 64.;
            text(ui, sub(b, 76., 12., w, 22.), &e.name, 15., Weight::Semibold, if on { ACCENT } else { WHITE });
            text(ui, sub(b, 76., 35., w, 20.), &self.episode_facts(e), 13., Weight::Regular, MUTED);
            let old = ui.opacity;
            if !on {
                ui.opacity *= h
            }
            let pressed = play(ui, ("play", i), sub(b, b.width() - 52., 14., 38., 38.), self.playing(&e.uri), on && self.audio.audio_loading);
            ui.opacity = old;
            if pressed {
                self.play_index(&s.show.name, &s.show.uri, tracks, i, ui.ctx.time)
            } else if r.clicked() {
                self.open(ui.ctx, &e.uri)
            } else if r.secondary_clicked {
                self.popup(ui.ctx, Menu::track(t.clone(), None))
            }
        }
        self.paging(ui, s.next_offset, 40)
    }
    fn episode_facts(&self, e: &podcast::Episode) -> String {
        let video = if e.is_video { tr("plays as audio") } else { "" };
        [day(&e.release_date, true), format_duration_long(e.duration_ms), video.into()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
    }
    fn episode(&mut self, ui: &mut Ui, e: &podcast::Episode) {
        ui.spacing = 0.;
        let tight = ui.available_width() < TIGHT;
        let (z, gap, size, line) = if tight { (TIGHT_HEAD, 16., 20., 28.) } else { (HEAD, 24., 26., 40.) };
        let a = row(ui, z);
        self.hero_cover(ui, sub(a, 0., 0., z, z), &e.art, false, Icon::Mic);
        let b = Rect { min: vec2(a.left() + z + gap, a.top()), max: a.max };
        let w = b.width();
        self.head_title(ui, sub(b, 0., 0., w, line), if e.name.is_empty() { tr("Untitled") } else { &e.name }, size, false);
        if link_text_ex(ui, "show", sub(b, 0., line, w, 20.), &e.show_name, 14., Weight::Regular, MUTED).0 {
            self.open(ui.ctx, &e.show_uri)
        }
        text(ui, sub(b, 0., line + 20., w, 20.), &self.episode_facts(e), 14., Weight::Regular, MUTED);
        let t = e.as_track();
        let c = sub(b, 0., z - 44., w, 44.);
        let on = self.current(&e.uri);
        if play(ui, "play", sub(c, 0., 0., 44., 44.), self.playing(&e.uri), on && self.audio.audio_loading) {
            if on { self.toggle() } else { self.single(&t) }
        }
        if pill(ui, "queue", sub(c, 58., 4., 134., 36.), tr("Add to queue"), Some(Icon::Queue), false) {
            self.queue_track_active(&t, false);
            ui.ctx.toast(Some(Icon::Check), tr("Added to queue"))
        }
        self.heart(ui, "like", sub(c, 198., 4., 36., 36.), &t, 1.);
        if icon(ui, "more", sub(c, 236., 2., 40., 40.), Icon::Ellipsis, tr("More options"), false) {
            self.popup(ui.ctx, Menu::track(t, None))
        }
        ui.space(20.);
        if !e.playable {
            para(ui, tr("This title may need a separate purchase or subscription."));
            ui.space(12.);
        }
        para(ui, &strip_html(&e.description))
    }
    /// Newer and older pages of a list that comes in pieces of `size`.
    fn paging(&mut self, ui: &mut Ui, next: Option<u64>, size: u64) {
        let (at, route): (u64, Box<dyn Fn(u64) -> Route>) = match self.route.clone() {
            Route::Item(u, n) => (n, Box::new(move |i| Route::Item(u.clone(), i))),
            Route::Recents(n) => (n, Box::new(Route::Recents)),
            _ => return,
        };
        let older = next.filter(|n| *n > at);
        if at == 0 && older.is_none() {
            return;
        }
        ui.space(24.);
        let a = row(ui, 32.);
        if at > 0 && chip(ui, "newer", sub(a, 0., 0., 88., 32.), tr("Newer"), 13., false) {
            self.go(route(at.saturating_sub(size)))
        }
        if let Some(n) = older {
            if chip(ui, "older", sub(a, if at > 0 { 96. } else { 0. }, 0., 88., 32.), tr("Older"), 13., false) {
                self.go(route(n))
            }
        }
    }

    // ----- home, recents, people -----

    fn home(&mut self, ui: &mut Ui, route: &Route, id: &str, p: Option<&Page>) {
        let h = match p {
            Some(Page::Home(h)) => Some(h),
            _ => None,
        };
        if let Some(h) = h.filter(|h| !h.chips.is_empty()) {
            self.v.chips = h.chips.clone();
        }
        ui.spacing = 0.;
        let mut chips: Vec<_> = self.v.chips.iter().map(|c| (c.id.clone(), tr(&c.label).to_string())).collect();
        if !chips.iter().any(|c| c.0.is_empty()) {
            chips.insert(0, (String::new(), tr("All").into()))
        }
        let labels: Vec<_> = chips.iter().map(|c| c.1.as_str()).collect();
        let active = chips.iter().position(|c| c.0 == id).unwrap_or(0);
        if let Some(n) = self.choices(ui, "facets", &labels, active) {
            let target_id = chips[n].0.clone();
            let target = Route::Home(target_id);
            if let Some(h) = h {
                let wait_for_load = !self.pages.contains_key(&target);
                self.v.home_prev = Some(h.clone());
                self.v.home_dir = if n >= active { 1. } else { -1. };
                self.v.home_fade_only = wait_for_load;
                self.v.home_at = ui.ctx.time;
                self.v.home_pending = true;
            }
            self.v.next_transition = Some(Transition::None);
            self.go(target);
            return;
        }
        ui.space(16.);
        let Some(h) = h else { return self.pending(ui, route) };
        if h.sections.is_empty() {
            self.v.home_prev = None;
            state(ui, Icon::Music, tr("Nothing in this category yet"), tr("Choose another one above"), None);
            return;
        }
        if self.v.home_pending {
            self.v.home_at = if self.v.home_fade_only {
                self.v.loading_done.unwrap_or(ui.ctx.time)
            } else {
                ui.ctx.time
            };
            self.v.home_pending = false;
        }
        let w = ui.available_width();
        let top = ui.next_pos().y;
        let reduce = self.extra.reduce;
        let switching = self.v.home_prev.is_some();
        let fade_only = switching && self.v.home_fade_only;
        let t = if switching && !reduce {
            ((ui.ctx.time - self.v.home_at) / 0.24).clamp(0., 1.) as f32
        } else {
            1.
        };
        if t < 1. {
            ui.ctx.request_repaint();
        }
        let dir = if self.v.home_dir == 0. { 1. } else { self.v.home_dir };
        let eased = 1. - (1. - t).powi(3);
        let new_alpha = if switching && !reduce {
            if fade_only {
                eased
            } else {
                0.84 + 0.16 * eased
            }
        } else {
            1.
        };
        let new_off = if switching && !reduce && !fade_only {
            dir * 12. * (1. - eased)
        } else {
            0.
        };
        let old_alpha = if switching && !reduce && t < 1. { 1. - t } else { 0. };
        let entered = self.v.entered;
        if switching {
            self.v.entered = f64::NEG_INFINITY;
        }
        let mut old_h = 0.;
        if old_alpha > 0.001 {
            if let Some(prev) = self.v.home_prev.clone() {
                old_h = self.home_layer(ui, &prev, vec2(-dir * 8. * eased, 0.), old_alpha, top, w, 0);
            }
        }
        let new_h = self.home_layer(ui, h, vec2(new_off, 0.), new_alpha, top, w, 1);
        self.v.entered = entered;
        ui.allocate(vec2(w, new_h.max(old_h)));
        if t >= 1. {
            self.v.home_prev = None;
            self.v.home_fade_only = false;
        }
    }
    fn home_body(&mut self, ui: &mut Ui, h: &HomeData) {
        let Some(first) = h.sections.first() else {
            return;
        };
        let cols = columns(ui);
        let n = first.cards.len();
        let n = if n > cols { n - n % cols } else { n };
        for (i, b) in cells(ui, n, cols, vec2(12., 8.), ENTRY) {
            let b = b.translate(self.v.page_lag.shift(ui.clip, b.center().y));
            if !b.intersects(&ui.clip) { continue; }
            let c = &first.cards[i];
            self.entry(ui, i, b, c, self.audio.is_context_active(&c.uri))
        }
        for s in &h.sections[1..] {
            self.shelf_strip(ui, &s.title, &s.cards);
        }
    }
    fn home_layer(
        &mut self,
        ui: &mut Ui,
        h: &HomeData,
        off: Vec2,
        alpha: f32,
        top: f32,
        w: f32,
        tag: u8,
    ) -> f32 {
        let (layer, id, clip, mask, opacity, surface) =
            (ui.layer, ui.id, ui.clip, ui.mask, ui.opacity, ui.surface);
        let mut dui = Ui::new(
            ui.ctx,
            layer,
            id.with(("home-layer", tag)),
            rect(ui.max_rect.min.x + off.x, top + off.y, w, 6000.),
        );
        dui.clip = clip;
        dui.mask = mask;
        dui.opacity = opacity * alpha;
        dui.surface = surface;
        dui.spacing = 0.;
        dui.enabled = tag == 1;
        let entered = self.v.entered;
        if tag == 0 {
            self.v.entered = f64::NEG_INFINITY;
        }
        self.home_body(&mut dui, h);
        self.v.entered = entered;
        dui.used().height()
    }
    /// A line of choices, one of them taken. Returns another one when it is pressed.
    fn choices(&mut self, ui: &mut Ui, key: &'static str, labels: &[&str], on: usize) -> Option<usize> {
        let widths: Vec<f32> = labels.iter().map(|l| ui.ctx.measure(l, 13.5, Weight::Semibold).x + 28.).collect();
        let at = flow(&widths, 8., ui.available_width());
        let a = row(ui, 32. + 40. * at.last().map_or(0, |p| p.1) as f32);
        let mut picked = None;
        for (n, label) in labels.iter().enumerate() {
            let b = sub(a, at[n].0, at[n].1 as f32 * 40., widths[n], 32.);
            if chip(ui, (key, label), b, label, 13.5, n == on) && n != on {
                picked = Some(n)
            }
        }
        picked
    }
    /// What was played, day by day.
    fn recents(&mut self, ui: &mut Ui, from: u64, r: &RecentsPage) {
        ui.spacing = 0.;
        page_title(ui, tr("Recents"));
        if r.items.is_empty() && from == 0 {
            state(ui, Icon::Clock, tr("Nothing played yet"), tr("What you play shows up here"), None);
            return;
        }
        let cols = columns(ui);
        let song = self.audio.now_playing.as_ref().map_or("", |t| &t.uri);
        let now = playing_now(&r.items, song, &self.audio.context_uri);
        let mut before = 0;
        for group in r.items.chunk_by(|a, b| day(&a.added_at, false) == day(&b.added_at, false)) {
            let title = day(&group[0].added_at, false);
            ui.space(20.);
            section_title(ui, if title.is_empty() { tr("Earlier") } else { &title });
            ui.space(8.);
            for (n, b) in cells(ui, group.len(), cols, vec2(12., 8.), ENTRY) {
                let i = &group[n];
                let round = i.kind == EntityKind::Artist;
                let c = Card { uri: i.uri.clone(), kind: i.kind, title: i.title.clone(), subtitle: i.subtitle.clone(), art: i.art.clone(), color: i.color, round, track: None };
                self.entry(ui, before + n, b, &c, now == Some(before + n))
            }
            before += group.len();
        }
        self.paging(ui, r.next_offset, 50)
    }
    fn user(&mut self, ui: &mut Ui, route: &Route, p: &UserProfileView) {
        ui.spacing = 0.;
        let tight = ui.available_width() < TIGHT;
        let (z, gap, size, line) = if tight { (TIGHT_HEAD, 16., 22., 28.) } else { (HEAD, 24., 30., 40.) };
        let a = row(ui, z);
        self.hero_cover(ui, sub(a, 0., 0., z, z), &p.image, true, Icon::User);
        let b = Rect { min: vec2(a.left() + z + gap, a.top()), max: a.max };
        let w = b.width();
        let name = [&p.display_name, &p.username].into_iter().find(|n| !n.is_empty()).map_or(tr("Listener"), String::as_str);
        self.head_title(ui, sub(b, 0., 0., w, line), name, size, false);
        let lists = p.total_public_playlists.max(p.public_playlists.len() as u64);
        let facts = tf(
            "{followers} followers, {following} following, {playlists} public playlists",
            &[
                ("followers", &format_count(p.followers)),
                ("following", &format_count(p.following)),
                ("playlists", &format_count(lists)),
            ],
        );
        text(ui, sub(b, 0., line, w, 20.), &facts, 14., Weight::Regular, MUTED);
        let about = [&p.pronouns, &p.location].into_iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(", ");
        text(ui, sub(b, 0., line + 20., w, 20.), &about, 14., Weight::Regular, MUTED);
        if !p.is_current_user {
            let on = p.is_following;
            if pill(ui, "follow", sub(b, 0., z - 40., 126., 36.), if on { tr("Following") } else { tr("Follow") }, Some(if on { Icon::Check } else { Icon::Plus }), false) {
                let uri = match route {
                    Route::User(u) if p.uri.is_empty() => u.clone(),
                    _ => p.uri.clone(),
                };
                self.change(ui.ctx, Change::Follow(uri, !on))
            }
        }
        let bio = strip_html(&p.bio);
        if !bio.is_empty() {
            ui.space(12.);
            self.blurb(ui, "bio", &bio, 3)
        }
        for (label, cards) in [("Public playlists", &p.public_playlists), ("Recently played artists", &p.recent_artists), ("Followers", &p.followers_list), ("Following", &p.following_list)] {
            self.shelf_strip(ui, tr(label), cards);
        }
        if [&p.public_playlists, &p.recent_artists, &p.followers_list, &p.following_list].iter().all(|l| l.is_empty()) {
            state(ui, Icon::User, tr("Nothing shared"), tr("This listener has no public playlists"), None);
        }
    }

    // ----- search -----

    fn browse(&mut self, ui: &mut Ui, cards: &[BrowseCard]) {
        ui.spacing = 0.;
        page_title(ui, tr("Browse"));
        ui.space(12.);
        let cols = (ui.available_width() / 236.).floor().max(2.) as usize;
        for (i, b) in cells(ui, cards.len(), cols, vec2(12., 12.), 96.) {
            let c = &cards[i];
            let title = i18n::label(&c.title);
            let (r, h) = hit(ui, (&c.uri, &c.title), b, title);
            let col = Color::hex(c.color);
            ui.painter().gradient(b, 18., col.lerp(WHITE, 0.10 * h), col.lerp(INK, 0.6), vec2(0.6, 1.));
            self.cover(ui, sub(b, b.width() - 80., 16., 64., 64.), &c.art, false, Icon::Music);
            text(ui, sub(b, 16., 12., b.width() - 108., 28.), title, 17., Weight::Bold, WHITE);
            if r.clicked() {
                self.go(Route::Search(c.title.clone()))
            }
        }
    }
    fn empty_filter(&mut self, ui: &mut Ui, filter: usize) {
        let label = tr(SEARCH_FILTERS[filter]);
        let title = tf("No results in {label}", &[("label", label)]);
        state(
            ui,
            Icon::Search,
            &title,
            tr("Try another filter or query."),
            None,
        );
    }
    fn tile_grid(&mut self, ui: &mut Ui, key: &'static str, cards: &[Card], label: Option<&str>) {
        if let Some(label) = label {
            section_title(ui, tr(label));
            ui.space(8.);
        }
        self.v.search_list = Some((ListKind::Cards, ui.next_pos().y));
        let w = ui.available_width();
        let cols = ((w + 18.) / (self.look.card + 18.)).round().max(2.) as usize;
        let z = (w + 18.) / cols as f32 - 18.;
        for (i, b) in cells(ui, cards.len(), cols, vec2(18., 20.), z + 46.) {
            self.tile(
                ui,
                (key, "tile", i),
                b,
                &cards[i],
                self.card_target(&cards[i]),
            )
        }
    }
    fn results(&mut self, ui: &mut Ui, s: &SearchData) {
        ui.spacing = 0.;
        let filter = self.v.search_filter.min(SEARCH_FILTERS.len() - 1);
        let route = self.route.clone();
        match filter {
            0 => {
                let kinds: Vec<(&'static str, &Vec<Card>)> = [
                    ("Podcasts & shows", &s.podcasts),
                    ("Episodes", &s.episodes),
                    ("Audiobooks", &s.audiobooks),
                    ("Artists", &s.artists),
                    ("Albums", &s.albums),
                    ("Playlists", &s.playlists),
                    ("Profiles", &s.profiles),
                    ("Authors", &s.authors),
                ]
                .into_iter()
                .filter(|k| !k.1.is_empty())
                .collect();
                if s.top.is_none() && s.tracks.is_empty() && kinds.is_empty() {
                    return self.no_results(ui);
                }
                let shown = if ui.available_width() >= 760. && s.top.is_some() {
                    4
                } else {
                    5
                };
                self.best_results(ui, s, &kinds);
                if s.tracks.len() > shown {
                    ui.space(24.);
                    section_title(ui, tr("All songs"));
                    ui.space(8.);
                    self.v.search_list = Some((ListKind::Tracks, ui.next_pos().y));
                    let art = ui.available_width() >= TIGHT;
                    self.rows(
                        ui,
                        Rows {
                            name: tr("Search"),
                            uri: "",
                            tracks: &s.tracks,
                            order: None,
                            own: None,
                            limit: usize::MAX,
                            art,
                        },
                    );
                    self.search_more(ui, &route, s, SearchGroup::Tracks);
                }
            }
            1 => {
                if s.tracks.is_empty() {
                    return self.empty_filter(ui, filter);
                }
                section_title(ui, tr("Tracks"));
                ui.space(8.);
                self.v.search_list = Some((ListKind::Tracks, ui.next_pos().y));
                let art = ui.available_width() >= TIGHT;
                self.rows(
                    ui,
                    Rows {
                        name: tr("Search"),
                        uri: "",
                        tracks: &s.tracks,
                        order: None,
                        own: None,
                        limit: usize::MAX,
                        art,
                    },
                );
                self.search_more(ui, &route, s, SearchGroup::Tracks);
            }
            6 => {
                if s.episodes.is_empty() {
                    if s.podcasts.is_empty() {
                        return self.empty_filter(ui, filter);
                    }
                    self.tile_grid(ui, "podcasts", &s.podcasts, Some("Podcasts & shows"));
                    self.search_more(ui, &route, s, SearchGroup::Podcasts);
                } else {
                    if !s.podcasts.is_empty() {
                        let near = self.shelf_strip(ui, "Podcasts & shows", &s.podcasts);
                        let group = SearchGroup::Podcasts;
                        if self.v.search_errors.contains_key(&(route.clone(), group)) {
                            self.search_more(ui, &route, s, group);
                        } else if near {
                            self.load_more(&route, s, group);
                        }
                    }
                    ui.space(20.);
                    self.tile_grid(ui, "episodes", &s.episodes, Some("Episodes"));
                    self.search_more(ui, &route, s, SearchGroup::Episodes);
                }
            }
            _ => {
                let (label, key, cards, group) = match filter {
                    2 => ("Albums", "albums", &s.albums, SearchGroup::Albums),
                    3 => ("Playlists", "playlists", &s.playlists, SearchGroup::Playlists),
                    4 => ("Profiles", "profiles", &s.profiles, SearchGroup::Profiles),
                    5 => ("Artists", "artists", &s.artists, SearchGroup::Artists),
                    7 => ("Audiobooks", "audiobooks", &s.audiobooks, SearchGroup::Audiobooks),
                    _ => ("Authors", "authors", &s.authors, SearchGroup::Authors),
                };
                if cards.is_empty() {
                    return self.empty_filter(ui, filter);
                }
                self.tile_grid(ui, key, cards, Some(label));
                self.search_more(ui, &route, s, group);
            }
        }
    }
    /// The end of an endless list: loads the next page before the reader gets
    /// here, and shows progress or a way to try again.
    fn search_more(&mut self, ui: &mut Ui, route: &Route, s: &SearchData, group: SearchGroup) {
        if !s.next.contains_key(&group) {
            return;
        }
        let a = row(ui, 64.);
        let key = (route.clone(), group);
        if let Some(e) = self.v.search_errors.get(&key).copied() {
            text(
                ui,
                sub(a, 0., 12., a.width() - 140., 40.),
                e,
                14.,
                Weight::Medium,
                MUTED,
            );
            let b = sub(a, a.width() - 122., 13., 122., 38.);
            if pill(
                ui,
                ("search-retry", group),
                b,
                tr("Try again"),
                Some(Icon::Repeat),
                false,
            ) {
                self.v.search_errors.remove(&key);
                self.load_more(route, s, group)
            }
            return;
        }
        if a.top() - ui.clip.bottom() < ui.clip.height() * 2. {
            self.load_more(route, s, group)
        }
        if a.intersects(&ui.clip) {
            spinner(ui, a.center(), 0.8)
        }
    }
    fn load_more(&mut self, route: &Route, s: &SearchData, group: SearchGroup) {
        let (Route::Search(q), Some(&offset)) = (route, s.next.get(&group)) else {
            return;
        };
        let key = (route.clone(), group);
        if self.v.rendering_old
            || self.v.search_errors.contains_key(&key)
            || !self.v.search_loading.insert(key)
        {
            return;
        }
        self.jobs
            .search_more(route.clone(), q.clone(), group, offset)
    }
    fn best_results(&mut self, ui: &mut Ui, s: &SearchData, kinds: &[(&'static str, &Vec<Card>)]) {
        let best = s.top.as_ref().map(|t| match t {
            TopResult::Card(c) => c.clone(),
            TopResult::Track(t) => as_card(t),
        });
        let songs = |limit| Rows { name: tr("Search"), uri: "", tracks: &s.tracks, order: None, own: None, limit, art: true };
        let row_h = self.look.row;
        if let (true, Some(c), false) = (ui.available_width() >= 760., &best, s.tracks.is_empty()) {
            let n = s.tracks.len().min(4);
            let left = 296.;
            // `rows` shows its column names above this width. The card ends where four rows end.
            let names = if ui.available_width() - left - 24. > 640. { 26. } else { 0. };
            let tall = names + 4. * row_h - 2.;
            let a = row(ui, 40. + (names + n as f32 * row_h).max(tall));
            text(ui, sub(a, 0., 0., left, 32.), tr("Best match"), 20., Weight::Bold, WHITE);
            self.best(ui, sub(a, 0., 40., left, tall), c);
            ui.in_rect("songs", sub(a, left + 24., 0., a.width() - left - 24., a.height()), |ui| {
                ui.spacing = 0.;
                section_title(ui, tr("Songs"));
                ui.space(8.);
                self.rows(ui, songs(4))
            });
        } else {
            if let Some(c) = &best {
                section_title(ui, tr("Best match"));
                ui.space(8.);
                let a = row(ui, 128.);
                self.best(ui, a, c);
                ui.space(20.);
            }
            if !s.tracks.is_empty() {
                section_title(ui, tr("Songs"));
                ui.space(8.);
                self.rows(ui, songs(5))
            }
        }
        for (label, cards) in kinds {
            // The best match is on the page already.
            let only = cards.len() == 1 && best.as_ref().is_some_and(|b| b.uri == cards[0].uri);
            if !only {
                self.shelf_strip(ui, label, cards);
            }
        }
    }
    fn no_results(&mut self, ui: &mut Ui) {
        lower(ui);
        let title = tf(
            "Nothing found for “{query}”",
            &[("query", &ellipsize(self.v.query.trim(), 40))],
        );
        if state(ui, Icon::Search, &title, tr("Check the spelling, or paste a Spotify link"), Some((tr("Clear search"), Icon::Close))) {
            self.v.query.clear();
            self.v.focus_search = true;
            self.route = Route::Search(String::new());
            let r = self.route.clone();
            self.ensure(&r)
        }
    }
    fn best(&mut self, ui: &mut Ui, b: Rect, c: &Card) {
        let tall = b.height() > 160.;
        let z = if tall { b.height() - 96. } else { 96. };
        let art = sub(b, 16., 16., z, z);
        self.card(ui, "best", b, c, self.card_target(c), (art, c.round), |d, ui, r, h| {
            ui.painter().fill(b, 20., Color::white(0.07 + 0.05 * h));
            d.cover(ui, art, &c.art, c.round, fallback(c));
            let (x, y, w) = if tall { (16., z + 24., b.width() - 32. - 52. * h) } else { (132., 34., b.width() - 148. - 60. * h) };
            text(ui, sub(b, x, y, w, 30.), item_title(&c.uri, &c.title), 22., Weight::Bold, WHITE);
            text(ui, sub(b, x, y + 30., w, 20.), &i18n::subtitle(&strip_html(&c.subtitle)), 14., Weight::Regular, MUTED);
            d.card_play(ui, r.id, sub(b, b.width() - 60., if tall { b.height() - 60. } else { 42. }, 44., 44.), c, h.max(d.plays(c)))
        })
    }

    // ----- cards -----

    /// What every card does: opens, plays, shows its menu. `draw` paints it and returns whether
    /// its play button was pressed. `art` is where the cover starts when the page opens.
    fn card(&mut self, ui: &mut Ui, key: impl Hash, b: Rect, c: &Card, menu: Menu, art: (Rect, bool), draw: impl FnOnce(&mut Self, &mut Ui, &Response, f32) -> bool) {
        self.v.menu_target(ui.ctx, b, || menu.clone());
        let (r, _) = hit(ui, key, b, item_title(&c.uri, &c.title));
        let inside = r.held || r.hovered || self.over(ui, b);
        let h = ui.ctx.animate_bool(r.id.with("inside"), inside, Tuning::SNAP).clamp(0., 1.);
        if draw(self, ui, &r, h) {
            self.choose(ui.ctx, c, true)
        } else if r.clicked() {
            if !self.morph_card(c, art, fallback(c)) {
                self.choose(ui.ctx, c, false)
            }
        } else if r.secondary_clicked {
            self.popup(ui.ctx, menu)
        }
    }
    /// Cover, title and subtitle. `b` is as wide as the cover and 46 taller.
    pub fn tile(&mut self, ui: &mut Ui, key: impl Hash, b: Rect, c: &Card, menu: Menu) {
        let w = b.width();
        let art = sub(b, 0., 0., w, w);
        self.card(ui, key, b, c, menu, (art, c.round), |d, ui, r, h| {
            let down = press(ui, r);
            d.cover(ui, art.shrink(down * 2.), &c.art, c.round, fallback(c));
            let on = d.audio.is_context_active(&c.uri);
            text(ui, sub(b, 1., w + 7., w - 2., 21.), item_title(&c.uri, &c.title), 14.5, Weight::Semibold, if on { ACCENT } else { WHITE });
            text(ui, sub(b, 1., w + 27., w - 2., 19.), &i18n::subtitle(&strip_html(&c.subtitle)), 13., Weight::Regular, MUTED);
            let z = (w * 0.26).clamp(36., 48.);
            d.card_play(ui, r.id, sub(b, w - z - 9., w - z - 9., z, z), c, h.max(d.plays(c)))
        })
    }
    /// A compact card: cover, name, one grey line. It is the `n`-th on its page, where the same
    /// one may come again, and `on` marks what is playing.
    fn entry(&mut self, ui: &mut Ui, n: usize, b: Rect, c: &Card, on: bool) {
        let art = sub(b, 4., 4., ENTRY - 8., ENTRY - 8.);
        self.card(ui, ("entry", n, &c.uri), b, c, self.card_target(c), (art, false), |d, ui, r, h| {
            ui.painter().fill(b, 10., Color::white(0.07 + 0.06 * h));
            // Square for artists too, so a grid of these keeps one left edge.
            d.cover(ui, art, &c.art, false, fallback(c));
            let w = b.width() - 82. - 44. * h.max(on as u8 as f32);
            text(ui, sub(b, 72., 10., w, 22.), item_title(&c.uri, &c.title), 15., Weight::Semibold, if on { ACCENT } else { WHITE });
            text(ui, sub(b, 72., 33., w, 19.), &i18n::subtitle(&strip_html(&c.subtitle)), 13., Weight::Regular, MUTED);
            let a = sub(b, b.width() - 48., 14., 36., 36.);
            if on && h < 0.99 {
                let old = ui.opacity;
                ui.opacity *= 1. - h;
                bars(ui, a.center(), 15., d.audio.is_playing());
                ui.opacity = old;
            }
            d.card_play(ui, r.id, a, c, h)
        })
    }
    fn shelf_strip(&mut self, ui: &mut Ui, title: &str, cards: &[Card]) -> bool {
        if cards.is_empty() {
            return false;
        }
        ui.space(24.);
        // Up to the glass on both sides, where the scroll area of the page ends.
        let (x, clip) = (ui.next_pos().x, ui.clip);
        let bleed = (x - clip.left() - 6., clip.right() - x - ui.available_width() - 6.);
        ui.spacing = 8.;
        let near = self.strip(ui, title, cards, self.look.card, bleed);
        ui.spacing = 0.;
        near
    }
    /// A titled row of tiles that scrolls sideways. `bleed` lets it run past the column on both sides.
    /// Returns whether the row is scrolled all the way to its end.
    fn strip(&mut self, ui: &mut Ui, title: &str, cards: &[Card], w: f32, bleed: (f32, f32)) -> bool {
        let gap = 18.;
        let head = row(ui, 34.);
        let a = row(ui, w + 50.);
        let shift = self.v.page_lag.shift(ui.clip, head.center().y);
        let (head, a) = (head.translate(shift), a.translate(shift));
        if !head.union(a).intersects(&ui.clip) {
            return false;
        }
        let mut near = false;
        text(ui, sub(head, 0., 0., head.width() - 90., 34.), tr(title), 20., Weight::Bold, WHITE);
        let content = cards.len() as f32 * (w + gap) - gap;
        let view = rect(a.left() - bleed.0, a.top(), a.width() + bleed.0 + bleed.1, a.height());
        let max = (content - a.width()).max(0.);
        ui.in_rect(("strip", title), view, |ui| {
            let x = scroll_offset(ui, "strip").x;
            if max > 1. {
                for (i, ic, label, on) in [(0., Icon::ChevronLeft, "Scroll left", x > 1.), (1., Icon::ChevronRight, "Scroll right", x < max - 1.)] {
                    let b = sub(head, head.width() - 72. + i * 38., 0., 34., 34.);
                    if !on {
                        ui.painter().icon(b.center(), 19., ic, Color::white(0.26))
                    } else if icon(ui, label, b, ic, tr(label), false) {
                        let page = ((a.width() + gap) / (w + gap)).floor().max(1.) * (w + gap);
                        scroll_to(ui, "strip", vec2((x + page * (i * 2. - 1.)).clamp(0., max), 0.))
                    }
                }
            }
            ScrollArea::horizontal().id("strip").height(view.height()).show(ui, |ui| {
                ui.spacing = 0.;
                let area = ui.allocate(vec2(content + bleed.0 + bleed.1, view.height()));
                for (i, c) in cards.iter().enumerate() {
                    let b = sub(area, bleed.0 + i as f32 * (w + gap), 0., w, w + 46.);
                    if b.intersects(&ui.clip) {
                        self.tile(ui, i, b, c, self.card_target(c))
                    }
                }
            });
            let x = scroll_offset(ui, "strip").x;
            near = x > 1.
                && content > a.width()
                && x + a.width() >= content - 4. * (w + gap);
        });
        near
    }
    /// The pointer is over `a` and nothing floats in between, whichever widget inside takes the press.
    pub fn over(&self, ui: &Ui, a: Rect) -> bool {
        let above = |p| {
            self.v.menu.is_some()
                || [Self::sort_id(), Self::more_id()].iter().any(|id| ui.ctx.popup_open(*id))
                || self.v.search_history_open
                || self.v.floating.iter().any(|r| r.contains(p))
                || self.dj.open && self.dj.bounds.contains(p)
        };
        inside(ui, a) && !ui.ctx.input.pointer.is_some_and(above)
    }
    pub fn heart(&mut self, ui: &mut Ui, key: impl Hash, a: Rect, t: &Track, shown: f32) {
        if local_files::is_local_uri(&t.uri) || t.narration.is_some() {
            return;
        }
        let on = self.saved(&t.uri);
        let (r, h) = hit(ui, key, a, if on { tr("Remove from Liked Songs") } else { tr("Add to Liked Songs") });
        let c = if on { PINK.fade(0.86 + 0.14 * h) } else { MUTED.lerp(WHITE, h).fade(shown.max(h)) };
        let d = press(ui, &r);
        ui.painter().icon(a.center(), 17. + h - d * 2., Icon::Heart, c);
        if r.clicked() {
            self.like(ui.ctx, t)
        }
    }
    /// Artist names as links. Returns whether one of them took a right click.
    pub fn artist_line(&mut self, ui: &mut Ui, id: Id, a: Rect, t: &Track, size: f32) -> bool {
        let mut targets = Vec::new();
        let hit = artist_links(ui, id, a, &t.artists, &t.artist_names, size, Weight::Regular, MUTED, &mut targets);
        for (r, artist) in targets {
            self.v.menu_target(ui.ctx, r, || Menu::artist(artist));
        }
        match hit {
            Some(h) if h.secondary => {
                self.popup(ui.ctx, Menu::artist(h.artist));
                true
            }
            Some(h) => {
                self.v.expanded = false;
                self.open(ui.ctx, &h.artist.uri);
                false
            }
            None => false,
        }
    }

    // ----- the cover that flies from a card to the page it opens -----

    fn morph_hides_hero(&self, now: f64) -> bool {
        self.v.cover_morph.as_ref().is_some_and(|m| {
            if m.reverse {
                self.v.rendering_old
            } else if !self.v.rendering_old && m.dest_route == self.route {
                let x = if m.at >= 0. {
                    ((now - m.at).max(0.) / MORPH_DURATION).clamp(0., 1.) as f32
                } else {
                    0.
                };
                let fade = if self.v.page_in_at > 0. {
                    ((now - self.v.page_in_at) / MORPH_DURATION).clamp(0., 1.) as f32
                } else {
                    x
                };
                fade < 0.999
            } else {
                false
            }
        })
    }
    pub(crate) fn morph_open_overlay(
        &mut self,
        route: Route,
        art: ImageSet,
        round: bool,
        fallback: Icon,
        from: Rect,
    ) -> bool {
        self.morph_open(route, art, round, fallback, from, false)
    }
    fn morph_open(
        &mut self,
        route: Route,
        art: ImageSet,
        round: bool,
        fallback: Icon,
        from: Rect,
        remember: bool,
    ) -> bool {
        if route.uri() == rustify_core::dj::URI {
            return false;
        }
        if !matches!(route, Route::Item(_, _) | Route::User(_)) || route == self.route {
            return false;
        }
        let origin = self.route.clone();
        let round = [round, matches!(route, Route::User(_)) || route.uri().starts_with("spotify:artist:")];
        self.v.cover_morph = Some(CoverMorph {
            art: art.clone(),
            round,
            fallback,
            from,
            to: Rect::default(),
            dest_route: route.clone(),
            at: -1.,
            reverse: false,
        });
        self.v.morph_back = remember.then(|| MorphBack {
            origin,
            dest: route.clone(),
            art,
            round,
            fallback,
            card: from,
            hero: None,
        });
        self.v.next_transition = Some(Transition::Morph);
        self.go(route);
        true
    }
    fn morph_card(
        &mut self,
        c: &Card,
        (cover, round): (Rect, bool),
        fallback: Icon,
    ) -> bool {
        if c.track.is_some() {
            return false;
        }
        let Some(route) = Route::link(&c.uri) else {
            return false;
        };
        if !matches!(route, Route::Item(_, _) | Route::User(_)) || route == self.route {
            return false;
        }
        if let Route::Search(q) = &self.route {
            let q = q.clone();
            self.extra.remember(&q);
            self.remember_history(recent_item_from_card(c));
        }
        self.morph_open(route, c.art.clone(), round, fallback, cover, true)
    }
    pub(crate) fn draw_cover_morph(
        &mut self,
        ui: &mut Ui,
        body: Option<Rect>,
        hero: Rect,
        page_ready: bool,
        scroll_y: f32,
    ) {
        if self.extra.reduce {
            self.v.cover_morph = None;
            return;
        }
        if let Some(m) = &mut self.v.cover_morph {
            if m.at < 0. {
                m.at = ui.ctx.time;
            }
            if !m.reverse && m.to.width() < 1. {
                m.to = hero;
            }
        } else {
            return;
        }
        let m = self.v.cover_morph.clone().unwrap();
        let target = if m.reverse {
            m.to
        } else {
            m.to.translate(vec2(0., -scroll_y))
        };
        let x = ((ui.ctx.time - m.at).max(0.) / MORPH_DURATION).clamp(0., 1.) as f32;
        let late_page = self.v.page_in_at > 0.0;
        let fade_t = if page_ready {
            if late_page {
                ((ui.ctx.time - self.v.page_in_at) / MORPH_DURATION).clamp(0., 1.) as f32
            } else {
                x
            }
        } else {
            0.
        };
        if page_ready && late_page && fade_t < 1. {
            ui.ctx.request_repaint();
        }
        if x < 1. {
            ui.ctx.request_repaint();
        }
        let e = 1. - (1. - x).powi(3);
        let lerp = |a: f32, b: f32| a + (b - a) * e;
        let a = Rect {
            min: vec2(lerp(m.from.min.x, target.min.x), lerp(m.from.min.y, target.min.y)),
            max: vec2(lerp(m.from.max.x, target.max.x), lerp(m.from.max.y, target.max.y)),
        };
        let [from, to] = m.round.map(|r| r as u8 as f32);
        if let Some(body) = body {
            let old_clip = ui.clip;
            let old_mask = ui.mask;
            let view = Rect {
                min: vec2(body.min.x - 30., body.min.y),
                max: vec2(body.max.x + 30., body.max.y),
            };
            ui.clip = old_clip.intersect(view);
            ui.mask = ui.painter().add_mask(
                view,
                0.,
                false,
                rust_glass::paint::Feather {
                    top: 14.,
                    ..Default::default()
                },
            );
            self.morph_cover(ui, a, &m.art, lerp(from, to), m.fallback, 1.);
            ui.clip = old_clip;
            ui.mask = old_mask;
        } else {
            self.morph_cover(ui, a, &m.art, lerp(from, to), m.fallback, 1.);
        }
    }

    // ----- opening and playing -----

    fn choose(&mut self, ctx: &mut Context, c: &Card, autoplay: bool) {
        if let Route::Search(q) = &self.route {
            let q = q.clone();
            self.extra.remember(&q);
            self.remember_history(recent_item_from_card(c));
        }
        if let Some(t) = &c.track {
            if self.current(&t.uri) {
                if self.v.recent_start.as_ref().is_some_and(|(uri, at)| uri == &t.uri && ctx.time - *at < 0.45) {
                    return;
                }
                self.toggle()
            } else if self.track_blocked(t) {
                ctx.toast(Some(Icon::Warning), tr("This artist is blocked."));
            } else {
                let page = self.pages.get(&self.route).cloned();
                let context =
                    page.as_deref()
                        .and_then(Page::playback)
                        .and_then(|(label, uri, tracks)| {
                            let idx = tracks.iter().position(|x| x.uri == t.uri)?;
                            (tracks.len() > 1)
                                .then(|| (label.to_string(), uri.to_string(), tracks.to_vec(), idx))
                        });
                self.v.recent_start = Some((t.uri.clone(), ctx.time));
                if let Some((label, uri, ts, idx)) = context {
                    self.start(&label, &uri, &ts, idx);
                } else {
                    self.single(t);
                }
            }
        } else if autoplay {
            if self.current(&c.uri) {
                // Its button says Pause, also when the song came from a list.
                self.toggle()
            } else if let Some(r) = Route::link(&c.uri) {
                self.play_route(ctx, r)
            } else if c.uri.starts_with("spotify:author:") || c.uri.starts_with("spotify:genre:") {
                self.go(Route::Search(c.title.clone()))
            } else {
                self.open(ctx, &c.uri)
            }
        } else if c.uri.starts_with("spotify:author:") || c.uri.starts_with("spotify:genre:") {
            self.go(Route::Search(c.title.clone()));
        } else {
            self.open(ctx, &c.uri)
        }
    }
    /// 1 while the card plays, 0 otherwise.
    fn plays(&self, c: &Card) -> f32 {
        self.playing(if is_liked(&c.uri) { LIKED } else { &c.uri }) as u8 as f32
    }
    /// The play button of a card, as visible as `shown` says.
    fn card_play(&self, ui: &mut Ui, id: Id, b: Rect, c: &Card, shown: f32) -> bool {
        // Register the same target on every frame, even when the overlay is transparent.
        let u = if is_liked(&c.uri) { LIKED } else { &c.uri };
        let busy = self.v.pending_play.as_ref().is_some_and(|r| r.uri() == u);
        let old = ui.opacity;
        let key = id.with("play-overlay");
        if !busy {
            ui.opacity *= shown
        }
        let clicked = play(ui, key, b, self.plays(c) > 0., busy);
        ui.opacity = old;
        clicked
    }
    fn card_target(&self, c: &Card) -> Menu {
        if let Some(t) = &c.track {
            Menu::track(t.clone(), None)
        } else if c.kind == EntityKind::Artist || c.uri.starts_with("spotify:artist:") {
            Menu::artist(ArtistRef {
                uri: c.uri.clone(),
                name: c.title.clone(),
            })
        } else {
            Menu::Details(c.uri.clone(), c.title.clone(), false)
        }
    }
}
#[test]
fn play_target_survives_hover_and_press() {
    use rust_glass::input::Event::*;
    let mut ctx = Context::new();
    let mut clicks = 0;
    for n in 0..90 {
        let events = match n {
            1 => vec![PointerMoved(vec2(60., 50.))],
            21 => vec![PointerMoved(vec2(170., 50.))],
            60 => vec![PointerDown],
            70 => vec![PointerUp],
            _ => vec![],
        };
        ctx.begin_frame(vec2(400., 200.), 1., n as f64 / 60., &events);
        let a = rect(20., 20., 180., 60.);
        region(&mut ctx, "page", a, |ui| {
            let (r, _) = hit(ui, "song", a, "Song");
            let over = inside(ui, a);
            let h = ui.ctx.animate_bool(r.id.with("inside"), over, Tuning::SNAP);
            assert!(!r.clicked());
            if n > 22 {
                assert!(h > 0.95)
            }
            if play(
                ui,
                r.id.with("play-overlay"),
                rect(150., 30., 40., 40.),
                false,
                false,
            ) {
                clicks += 1
            }
        });
        ctx.end_frame()
    }
    assert_eq!(clicks, 1)
}

#[test]
fn what_plays_is_marked_once_in_the_history() {
    let items: Vec<_> = ["spotify:track:a", LIKED_SONGS_URI, "spotify:track:b", LIKED_SONGS_URI, "spotify:track:a", "spotify:album:x"]
        .map(|uri| RecentItem { uri: uri.into(), ..Default::default() })
        .into();
    assert_eq!(playing_now(&items, "spotify:track:a", LIKED), Some(0), "the last play of the song");
    assert_eq!(playing_now(&items, "spotify:track:new", LIKED), Some(1), "the list when the song is not there");
    assert_eq!(playing_now(&items, "spotify:track:new", ""), None);
    assert_eq!(playing_now(&items, "", ""), None);
}
#[test]
fn a_page_with_missing_fields_shows_only_what_is_known() {
    let tracks = vec![Track { uri: "spotify:track:x".into(), ..Default::default() }];
    let page = Page::Album(AlbumPage { tracks, ..Default::default() });
    let h = Head::of(&page).unwrap();
    assert_eq!(h.title, "Untitled");
    assert_eq!(h.facts, ["1 song"]);
    let owned = |owner: &str| Page::List(PlaylistPage { title: "Mix".into(), owner: owner.into(), ..Default::default() });
    assert_eq!(Head::of(&owned("Loop Collective")).unwrap().owner, "Loop Collective");
    assert_eq!(Head::of(&owned("31abcdefghijklmnopqrstuvw0xy")).unwrap().owner, "");
    assert!(Head::of(&owned("You")).unwrap().own);
}
#[test]
fn a_day_reads_like_one() {
    assert_eq!(day("2026-12-02T19:00:00Z", false), "December 2");
    assert_eq!(day("2024-01-31", true), "January 31, 2024");
    assert_eq!(day("2026-13-02", false), "");
    assert_eq!(day("", true), "");
}
#[test]
fn the_flying_cover_lands_where_the_head_draws_it() {
    let body = rect(328., 0., 988., 844.);
    assert_eq!(Desk::hero_slot(body, 24.), rect(328., 24., HEAD, HEAD));
    // A very wide page keeps its left edge.
    let wide = rect(0., 0., PAGE + 200., 900.);
    assert_eq!(Desk::hero_slot(wide, 0.).left(), 0.);
    assert_eq!(Desk::hero_slot(rect(0., 0., TIGHT - 1., 500.), 0.).width(), TIGHT_HEAD);
}

//! A compact library browser. Only presentation choices are saved, in the active profile.
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

use rune::{El, ScrollSpec, TextEdit, TextStyle, col, el, row, text_input};
use serde::{Deserialize, Serialize};

use crate::{
    discovery::CatalogTab,
    model::{ArtistView, PlaylistView},
    preferences::Language,
    state::{Page, State},
    view::{ACCENT, LINE, MUTED, PRIMARY, artwork, c, feedback, ink, label},
};

const MAX_KEYS: usize = 96;
const MAX_BYTES: u64 = 64 * 1024;
const STATE_NAME: &str = "library-rail.json";
const BASE: u32 = 0x10212a;
const HOVER: u32 = 0x18343d;
const CONTROL: u32 = 0x1a303b;
const WHITE: u32 = 0xf3f8f6;
const SUBTLE: u32 = 0xa8bfc5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Playlists,
    Artists,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Sort {
    #[default]
    Recent,
    Name,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Stored {
    sort: Sort,
    pins: Vec<String>,
    recent: Vec<String>,
    spotify_artists: Vec<ArtistBookmark>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtistBookmark {
    name: String,
    uri: String,
}

fn valid_artist_bookmark(name: &str, uri: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 160
        && !name.chars().any(char::is_control)
        && uri
            .strip_prefix("spotify:artist:")
            .is_some_and(|id| id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

pub struct LibraryRail {
    pub query: TextEdit,
    filter: Filter,
    menu: Option<String>,
    data: Stored,
}

impl Default for LibraryRail {
    fn default() -> Self {
        Self {
            query: TextEdit::new(""),
            filter: Filter::All,
            menu: None,
            data: Stored::default(),
        }
    }
}

impl LibraryRail {
    pub fn load_in(root: &Path) -> Result<Self, String> {
        let path = root.join(STATE_NAME);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Ok(m) if m.is_file() && m.len() <= MAX_BYTES => {}
            _ => return Err("The library sidebar settings file isn’t a valid local file.".into()),
        }
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|_| "Couldn’t read the library sidebar settings.".to_string())?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("The library sidebar settings file is too large.".into());
        }
        let mut data: Stored = serde_json::from_slice(&bytes)
            .map_err(|_| "The library sidebar settings file is invalid.".to_string())?;
        clean_keys(&mut data.pins);
        clean_keys(&mut data.recent);
        let mut seen = HashSet::new();
        let pins: HashSet<_> = data.pins.iter().map(String::as_str).collect();
        data.spotify_artists.retain(|a| {
            valid_artist_bookmark(&a.name, &a.uri)
                && pins.contains(stable_key("spotify-artist", &a.uri).as_str())
                && seen.insert(a.uri.clone())
        });
        data.spotify_artists.truncate(MAX_KEYS);
        Ok(Self {
            data,
            ..Self::default()
        })
    }

    pub fn save_in(&self, root: &Path) -> Result<(), String> {
        fn write(root: &Path, stored: &Stored) -> io::Result<()> {
            fs::create_dir_all(root)?;
            let path = root.join(STATE_NAME);
            if let Ok(metadata) = fs::symlink_metadata(&path)
                && !metadata.is_file()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "not a regular file",
                ));
            }
            let mut tmp = tempfile::NamedTempFile::new_in(root)?;
            serde_json::to_writer(tmp.as_file_mut(), stored)?;
            tmp.as_file_mut().flush()?;
            tmp.persist(path)?;
            Ok(())
        }
        write(root, &self.data).map_err(|_| "Couldn’t save the library sidebar settings.".into())
    }

    fn pinned(&self, key: &str) -> bool {
        self.data.pins.iter().any(|entry| entry == key)
    }

    fn toggle_pin(&mut self, key: &str) {
        if let Some(index) = self.data.pins.iter().position(|entry| entry == key) {
            self.data.pins.remove(index);
        } else if valid_key(key) {
            self.data.pins.insert(0, key.to_owned());
            self.data.pins.truncate(MAX_KEYS);
        }
    }

    fn toggle_target_pin(&mut self, key: &str, target: &Target) {
        self.toggle_pin(key);
        let pins: HashSet<_> = self.data.pins.iter().map(String::as_str).collect();
        self.data
            .spotify_artists
            .retain(|a| pins.contains(stable_key("spotify-artist", &a.uri).as_str()));
        if let Target::SpotifyArtist(artist) = target
            && pins.contains(key)
            && valid_artist_bookmark(&artist.name, &artist.uri)
            && !self
                .data
                .spotify_artists
                .iter()
                .any(|a| a.uri == artist.uri)
        {
            self.data.spotify_artists.push(ArtistBookmark {
                name: artist.name.clone(),
                uri: artist.uri.clone(),
            });
        }
    }

    fn touch(&mut self, key: &str) {
        if valid_key(key) {
            self.data.recent.retain(|entry| entry != key);
            self.data.recent.insert(0, key.to_owned());
            self.data.recent.truncate(MAX_KEYS);
        }
        self.menu = None;
    }

    fn toggle_filter(&mut self, filter: Filter) {
        self.filter = if self.filter == filter {
            Filter::All
        } else {
            filter
        };
        self.menu = None;
    }

    fn toggle_menu(&mut self, key: &str) {
        self.menu = if self.menu.as_deref() == Some(key) {
            None
        } else {
            Some(key.to_owned())
        };
    }
}

fn valid_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn clean_keys(keys: &mut Vec<String>) {
    let mut seen = HashSet::new();
    keys.retain(|key| valid_key(key) && seen.insert(key.clone()));
    keys.truncate(MAX_KEYS);
}

fn stable_key(kind: &str, id: &str) -> String {
    let bytes = openssl::sha::sha256(format!("{kind}\0{id}").as_bytes());
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Clone)]
enum Target {
    Playlist(usize, PlaylistView),
    Liked,
    SpotifyArtist(ArtistView),
    CatalogArtist(String),
    Files,
}

impl Target {
    fn web_uri(&self) -> Option<String> {
        match self {
            Self::Playlist(_, playlist) => Some(playlist.uri.clone()),
            Self::Liked => Some("spotify:collection:tracks".to_owned()),
            Self::SpotifyArtist(artist) => Some(artist.uri.clone()),
            Self::CatalogArtist(_) | Self::Files => None,
        }
    }

    fn open(&self, s: &mut State) {
        match self {
            Self::Playlist(_, playlist) => s.select_playlist(playlist.clone()),
            Self::Liked => s.navigate(Page::Liked),
            Self::SpotifyArtist(artist) => {
                s.search_spotify_artist(artist.name.clone(), artist.uri.clone())
            }
            Self::CatalogArtist(artist) => {
                s.discovery.group(CatalogTab::Artists, artist.clone());
                s.navigate(Page::Catalog);
            }
            Self::Files => s.navigate(Page::Local),
        }
    }

    fn play_uri(&self, premium: bool) -> Option<String> {
        match self {
            Self::Playlist(_, playlist) if premium => Some(playlist.uri.clone()),
            _ => None,
        }
    }

    fn active(&self, s: &State) -> bool {
        match self {
            Self::Playlist(_, playlist) => {
                s.page == Page::Playlist
                    && s.selected
                        .as_ref()
                        .is_some_and(|selected| selected.id == playlist.id)
            }
            Self::Liked => s.page == Page::Liked,
            Self::Files => s.page == Page::Local,
            Self::SpotifyArtist(artist) => {
                s.page == Page::Search
                    && s.spotify_artist_uri.as_deref() == Some(artist.uri.as_str())
            }
            Self::CatalogArtist(artist) => {
                s.page == Page::Catalog
                    && s.discovery
                        .group
                        .as_ref()
                        .is_some_and(|(tab, name)| *tab == CatalogTab::Artists && name == artist)
            }
        }
    }
}

struct Entry {
    key: String,
    title: String,
    normalized: String,
    subtitle: String,
    artist: bool,
    target: Target,
}

impl Entry {
    fn new(kind: &str, id: &str, title: String, subtitle: String, target: Target) -> Self {
        let artist = matches!(target, Target::SpotifyArtist(_) | Target::CatalogArtist(_));
        let normalized = lower(&title);
        Self {
            key: stable_key(kind, id),
            title,
            normalized,
            subtitle,
            artist,
            target,
        }
    }

    fn filter(&self, filter: Filter) -> bool {
        match filter {
            Filter::All => true,
            Filter::Playlists => matches!(self.target, Target::Playlist(..) | Target::Liked),
            Filter::Artists => self.artist,
        }
    }
}

fn entries(s: &State, t: Language) -> Vec<Entry> {
    let mut entries = Vec::new();
    if s.account.is_some() {
        entries.push(Entry::new(
            "local",
            "liked",
            t.tr("Liked Songs", "Canciones que te gustan").into(),
            t.tr("Playlist · Spotify", "Lista · Spotify").into(),
            Target::Liked,
        ));
        for (i, playlist) in s.playlists.iter().enumerate() {
            let playlist_label = t.tr("Playlist", "Lista");
            let subtitle = if playlist.owner.trim().is_empty() {
                format!("{playlist_label} · Spotify")
            } else {
                format!("{playlist_label} · {}", playlist.owner)
            };
            entries.push(Entry::new(
                "spotify-playlist",
                &playlist.id,
                playlist.name.clone(),
                subtitle,
                Target::Playlist(i, playlist.clone()),
            ));
        }
        let mut seen = HashSet::new();
        for artist in s
            .results
            .artists
            .iter()
            .filter(|a| seen.insert(a.uri.as_str()))
            .take(24)
        {
            entries.push(Entry::new(
                "spotify-artist",
                &artist.uri,
                artist.name.clone(),
                t.tr("Artist · Spotify search", "Artista · Búsqueda de Spotify")
                    .into(),
                Target::SpotifyArtist(artist.clone()),
            ));
        }
        for artist in s
            .library_rail
            .data
            .spotify_artists
            .iter()
            .filter(|a| seen.insert(a.uri.as_str()))
        {
            entries.push(Entry::new(
                "spotify-artist",
                &artist.uri,
                artist.name.clone(),
                t.tr("Artist · Spotify bookmark", "Artista · Marcador de Spotify")
                    .into(),
                Target::SpotifyArtist(ArtistView {
                    name: artist.name.clone(),
                    uri: artist.uri.clone(),
                }),
            ));
        }
    }
    if !s.library.entries().is_empty() {
        let n = s.library.entries().len();
        let subtitle = if n == 1 {
            t.tr("1 saved file", "1 archivo guardado").to_owned()
        } else {
            format!("{n} {}", t.tr("saved files", "archivos guardados"))
        };
        entries.push(Entry::new(
            "local",
            "files",
            t.tr("Local files", "Archivos locales").into(),
            subtitle,
            Target::Files,
        ));
    }
    let mut seen = HashSet::new();
    for record in s.discovery.catalog.entries() {
        if !seen.insert(record.artist.as_str()) {
            continue;
        }
        entries.push(Entry::new(
            "catalog-artist",
            &record.artist,
            record.artist.clone(),
            t.tr("Artist · Sillypee catalog", "Artista · Catálogo de Sillypee")
                .into(),
            Target::CatalogArtist(record.artist.clone()),
        ));
    }
    entries
}

fn lower(text: &str) -> String {
    text.chars()
        .take(256)
        .flat_map(char::to_lowercase)
        .collect()
}

fn matches(query: &str, title: &str, subtitle: &str) -> bool {
    let subtitle = lower(subtitle);
    query
        .split_whitespace()
        .all(|query| title.contains(query) || subtitle.contains(query))
}

fn order(entries: &mut [Entry], state: &LibraryRail) {
    let ranks = |keys: &[String]| {
        keys.iter()
            .enumerate()
            .map(|(order, key)| (key.clone(), order))
            .collect::<HashMap<_, _>>()
    };
    let pin = ranks(&state.data.pins);
    let recent = ranks(&state.data.recent);
    entries.sort_by(|a, b| {
        let rank = |ranks: &HashMap<String, usize>, e: &Entry| {
            ranks.get(e.key.as_str()).copied().unwrap_or(usize::MAX)
        };
        let pin_order = rank(&pin, a).cmp(&rank(&pin, b));
        if !pin_order.is_eq() {
            return pin_order;
        }
        match state.data.sort {
            Sort::Recent => rank(&recent, a).cmp(&rank(&recent, b)),
            Sort::Name => a.normalized.cmp(&b.normalized),
        }
    });
}

pub fn render(s: &State, compact: bool) -> El {
    let t = s.preferences.language;
    let rail = &s.library_rail;
    let mut list = entries(s, t);
    let query = lower(&rail.query.text);
    list.retain(|e| e.filter(rail.filter) && matches(&query, &e.normalized, &e.subtitle));
    order(&mut list, rail);
    let mut items = col().w_full().gap(1.);
    for entry in list.iter().take(160) {
        items = items.child(entry_row(entry, s, compact, t));
    }
    if list.is_empty() {
        items = items.child(
            label(
                if !query.trim().is_empty() {
                    t.tr("No matches", "Sin coincidencias")
                } else {
                    t.tr("Nothing in this view", "No hay elementos en esta vista")
                },
                11.,
                510.,
                MUTED,
            )
            .px(4.)
            .py(9.)
            .wrap(),
        );
    } else if list.len() > 160 {
        items = items.child(
            label(
                t.tr("Search to see more", "Busca para ver más"),
                11.,
                500.,
                MUTED,
            )
            .wrap(),
        );
    }

    let expanded = s.library_rail_expanded;
    let size_label = if expanded {
        t.tr("Collapse library", "Contraer biblioteca")
    } else {
        t.tr("Expand library", "Ampliar biblioteca")
    };
    let mut header = row()
        .w_full()
        .center_y()
        .gap(if compact { 3. } else { 5. })
        .child(
            label(
                if compact {
                    t.tr("Library", "Biblioteca")
                } else {
                    t.tr("Your Library", "Tu biblioteca")
                },
                if compact { 13. } else { 15. },
                730.,
                WHITE,
            )
            .grow(1.)
            .min_w(0.)
            .truncate_fade(),
        );
    header = header
        .child(control(
            "library-create",
            if compact {
                "+"
            } else {
                t.tr("+ Create", "+ Crear")
            },
            t.tr("Create a Sillypee playlist", "Crear una lista de Sillypee"),
            false,
            |s| {
                s.discovery.tab(CatalogTab::Share);
                s.navigate(Page::Catalog);
            },
        ))
        .child(control(
            "library-toggle-width",
            if expanded { "←" } else { "→" },
            size_label,
            false,
            |s| {
                s.library_rail_expanded = !s.library_rail_expanded;
            },
        ));

    let chips = row()
        .w_full()
        .center_y()
        .gap(4.)
        .child(control(
            "library-filter-playlists",
            if compact {
                t.tr("Lists", "Listas")
            } else {
                t.tr("Playlists", "Listas")
            },
            t.tr("Filter to playlists", "Mostrar solo listas"),
            rail.filter == Filter::Playlists,
            |s| s.library_rail.toggle_filter(Filter::Playlists),
        ))
        .child(control(
            "library-filter-artists",
            t.tr("Artists", "Artistas"),
            t.tr("Filter to artists", "Mostrar solo artistas"),
            rail.filter == Filter::Artists,
            |s| s.library_rail.toggle_filter(Filter::Artists),
        ));

    let toolbar = row()
        .w_full()
        .center_y()
        .gap(4.)
        .child(
            text_input(&rail.query, TextStyle::new(11., 530.))
                .key("library-search")
                .label(t.tr("Search your library", "Buscar en tu biblioteca"))
                .placeholder(t.tr("Search", "Buscar"), c(SUBTLE))
                .single_line()
                .h(26.)
                .grow(1.)
                .min_w(34.)
                .radius(6.)
                .px(6.)
                .fill(c(CONTROL))
                .color(c(WHITE))
                .focus_ring(1., 1., c(ACCENT))
                .on_edit(|s: &mut State| &mut s.library_rail.query),
        )
        .child(control(
            "library-sort",
            match rail.data.sort {
                Sort::Recent => t.tr("Recents", "Recientes"),
                Sort::Name => "A–Z",
            },
            t.tr("Change library order", "Cambiar el orden"),
            false,
            |s| {
                s.library_rail.data.sort = match s.library_rail.data.sort {
                    Sort::Recent => Sort::Name,
                    Sort::Name => Sort::Recent,
                };
                s.library_rail.menu = None;
                s.save_library_rail();
            },
        ));

    col()
        .key("library-rail")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .radius(9.)
        .fill(c(BASE))
        .padding(if compact { 6. } else { 9. })
        .gap(6.)
        .child(header)
        .child(chips)
        .child(toolbar)
        .child(
            col()
                .key("library-rail-scroll")
                .w_full()
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec::default())
                .child(items),
        )
}

fn control(
    key: impl Into<String>,
    title: &str,
    accessible: &str,
    active: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    feedback(
        el().key(key.into())
            .role("button")
            .label(accessible.to_owned())
            .focusable(true).press_on_return().focus_ring(1., 0., c(ACCENT))
            .h(26.)
            .px(7.)
            .center()
            .radius(13.)
            .fill(c(if active { ACCENT } else { CONTROL }))
            .hover(c(if active { 0xc9ffe8 } else { HOVER }))
            .child(label(title, 11., 690., if active { BASE } else { WHITE }))
            .on_press(action),
    )
}

fn entry_row(entry: &Entry, s: &State, compact: bool, t: Language) -> El {
    let size = if compact { 34. } else { 40. };
    let pinned = s.library_rail.pinned(&entry.key);
    let active = entry.target.active(s);
    let open = entry.target.clone();
    let play = entry.target.play_uri(s.premium);
    let web = entry.target.web_uri();
    let key = entry.key.clone();
    let row_key = match &entry.target {
        Target::Playlist(i, _) => format!("library-{i}"),
        _ => format!("library-row-{key}"),
    };
    let text_open = open.clone();
    let text_key = key.clone();
    let context_key = key.clone();
    let art_key = key.clone();
    let art_uri = play.clone();
    let art_web = web.clone();
    let art_open = open.clone();
    let art_label = if play.is_some() {
        t.tr("Play playlist", "Reproducir lista")
    } else if web.is_some() {
        t.tr("Open on Spotify", "Abrir en Spotify")
    } else {
        t.tr("Open item", "Abrir elemento")
    };
    let art = row_cover(entry, size);
    let art_button = if play.is_some() || web.is_some() {
        el().key(format!("library-cover-{key}"))
            .role("button")
            .label(art_label)
            .focusable(true).press_on_return().focus_ring(1., 0., c(ACCENT))
            .size(size, size)
            .radius(if entry.artist { size / 2. } else { 4. })
            .child(art)
            .child(
                el().absolute(0., 0.)
                    .size(size, size)
                    .radius(if entry.artist { size / 2. } else { 4. })
                    .fill(c(0x111111).alpha(0.72))
                    .center()
                    .group_opacity(0., 1.)
                    .child(label(
                        if play.is_some() { "▶" } else { "↗" },
                        15.,
                        730.,
                        0xffffff,
                    )),
            )
            .on_press(move |s: &mut State| {
                remember(s, &art_key);
                if let Some(uri) = &art_uri {
                    s.play_context(uri.clone());
                } else if let Some(uri) = &art_web {
                    s.open(uri.clone());
                } else {
                    art_open.open(s);
                }
            })
    } else {
        art
    };

    let mut meta = col()
        .key(row_key)
        .role("button")
        .label(entry.title.clone())
        .focusable(true).press_on_return().focus_ring(1., 0., c(ACCENT))
        .grow(1.)
        .min_w(0.)
        .gap(2.)
        .child(
            label(
                entry.title.clone(),
                12.,
                if active { 715. } else { 620. },
                if active { ACCENT } else { PRIMARY },
            )
            .truncate_fade(),
        );
    let subtitle = if pinned {
        format!("{} · {}", t.tr("Pinned", "Fijado"), entry.subtitle)
    } else {
        entry.subtitle.clone()
    };
    meta = meta
        .child(label(subtitle, 10., 540., SUBTLE).truncate_fade())
        .on_press(move |s: &mut State| {
            remember(s, &text_key);
            text_open.open(s);
        });
    let action_key = key.clone();
    let expanded = s.library_rail.menu.as_deref() == Some(&key);
    let touch_key = key.clone();
    let base = row()
        .w_full()
        .center_y()
        .gap(if compact { 4. } else { 7. })
        .h(size + 6.)
        .px(3.)
        .radius(6.)
        .fill(c(if active || expanded { HOVER } else { BASE }))
        .hover(c(HOVER))
        .hover_group()
        .on_secondary_press(move |s: &mut State, _, _| s.library_rail.toggle_menu(&context_key))
        .on_long_press(move |s: &mut State, _, _| s.library_rail.menu = Some(touch_key.clone()))
        .child(art_button)
        .child(meta)
        .child(control(
            format!("library-actions-{key}"),
            "⋯",
            t.tr("Library item actions", "Acciones del elemento"),
            expanded,
            move |s| s.library_rail.toggle_menu(&action_key),
        ));
    if !expanded {
        return base;
    }

    let pin_key = key.clone();
    let pin_target = entry.target.clone();
    let menu_open_key = key.clone();
    let mut pane = col()
        .w_full()
        .gap(2.)
        .px(4.)
        .py(5.)
        .radius(6.)
        .fill(c(CONTROL))
        .child(menu_item(
            format!("library-pin-{key}"),
            if pinned {
                t.tr("Unpin", "Desfijar")
            } else {
                t.tr("Pin to library", "Fijar en biblioteca")
            },
            move |s| {
                s.library_rail.toggle_target_pin(&pin_key, &pin_target);
                s.library_rail.menu = None;
                s.save_library_rail();
            },
        ))
        .child(menu_item(
            format!("library-open-{key}"),
            t.tr("Open in Sillypee", "Abrir en Sillypee"),
            move |s| {
                remember(s, &menu_open_key);
                open.open(s);
            },
        ));
    if let Some(uri) = play {
        let row_key = key.clone();
        pane = pane.child(menu_item(
            format!("library-play-{key}"),
            t.tr("Play playlist", "Reproducir lista"),
            move |s| {
                remember(s, &row_key);
                s.play_context(uri.clone());
            },
        ));
    }
    if let Some(uri) = web {
        let row_key = key.clone();
        pane = pane.child(menu_item(
            format!("library-web-{key}"),
            t.tr("Open on Spotify", "Abrir en Spotify"),
            move |s| {
                remember(s, &row_key);
                s.open(uri.clone());
            },
        ));
    }
    col().w_full().gap(2.).child(base).child(pane)
}

fn remember(s: &mut State, key: &str) {
    s.library_rail.touch(key);
    s.save_library_rail();
}

fn menu_item(key: String, title: &str, action: impl Fn(&mut State) + 'static) -> El {
    feedback(
        row()
            .key(key)
            .role("button")
            .label(title.to_owned())
            .focusable(true).press_on_return().focus_ring(1., 0., c(ACCENT))
            .w_full()
            .h(28.)
            .center_y()
            .px(6.)
            .radius(4.)
            .hover(c(HOVER))
            .child(label(title, 11., 630., WHITE).truncate_fade())
            .on_press(action),
    )
}

fn row_cover(entry: &Entry, size: f32) -> El {
    if matches!(entry.target, Target::Playlist(..)) {
        return artwork(size, ink(&entry.title));
    }
    let backgrounds = [0x343945, 0x263e3d, 0x463039, 0x3c384b, 0x443c2f];
    let (glyph, background, foreground) = match &entry.target {
        Target::Liked => ("♥".into(), 0x49358a, 0xe3dfff),
        Target::Files => ("♪".into(), 0x304333, 0xc9e9cb),
        Target::Playlist(..) => ("♫".into(), backgrounds[ink(&entry.title)], 0xe2e2e4),
        _ => {
            let initial = entry
                .title
                .chars()
                .find(|ch| ch.is_alphanumeric())
                .map_or_else(|| "?".into(), |ch| ch.to_uppercase().to_string());
            (initial, backgrounds[ink(&entry.title)], 0xe2e2e4)
        }
    };
    el().size(size, size)
        .radius(if entry.artist { size / 2. } else { 4. })
        .fill(c(background))
        .border(1., c(LINE).alpha(0.25))
        .center()
        .child(label(
            glyph,
            if entry.artist { 13. } else { 16. },
            720.,
            foreground,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artist(name: &str) -> Entry {
        Entry::new(
            "artist",
            name,
            name.into(),
            "Artist · Sillypee catalog".into(),
            Target::CatalogArtist(name.into()),
        )
    }

    #[test]
    fn pinned_first_then_recent_or_name() {
        let mut rows = vec![artist("Charlie"), artist("Alpha"), artist("Beta")];
        let mut rail = LibraryRail::default();
        rail.touch(&rows[2].key);
        rail.toggle_pin(&rows[0].key);
        order(&mut rows, &rail);
        assert_eq!(
            rows.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(),
            ["Charlie", "Beta", "Alpha"]
        );
        rail.data.sort = Sort::Name;
        order(&mut rows, &rail);
        assert_eq!(
            rows.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(),
            ["Charlie", "Alpha", "Beta"]
        );
    }

    #[test]
    fn persistence_is_per_profile_without_plain_artist_names() {
        let shared = tempfile::tempdir().unwrap();
        let first = shared.path().join("first");
        let second = shared.path().join("second");
        let id = stable_key("artist", "An example private artist name");
        let mut rail = LibraryRail::default();
        rail.toggle_pin(&id);
        rail.touch(&id);
        rail.save_in(&first).unwrap();
        assert!(LibraryRail::load_in(&first).unwrap().pinned(&id));
        assert!(!LibraryRail::load_in(&second).unwrap().pinned(&id));
        let saved = fs::read_to_string(first.join(STATE_NAME)).unwrap();
        assert!(!saved.contains("private artist"));
    }

    #[test]
    fn pinned_spotify_artist_remains_bookmarked_after_search_changes() {
        let area = tempfile::tempdir().unwrap();
        let uri = "spotify:artist:63MQldklfxkjYDoUE4Tppz";
        let key = stable_key("spotify-artist", uri);
        let target = Target::SpotifyArtist(ArtistView {
            name: "Example artist".into(),
            uri: uri.into(),
        });
        let mut rail = LibraryRail::default();
        rail.toggle_target_pin(&key, &target);
        rail.save_in(area.path()).unwrap();
        let mut loaded = LibraryRail::load_in(area.path()).unwrap();
        assert_eq!(loaded.data.spotify_artists[0].uri, uri);
        loaded.toggle_target_pin(&key, &target);
        assert!(loaded.data.spotify_artists.is_empty());
    }

    #[test]
    fn chips_filter_kinds_and_search_terms() {
        let e = artist("Björk");
        assert!(!e.filter(Filter::Playlists));
        assert!(e.filter(Filter::Artists));
        assert!(matches(&lower("BJÖRK catalog"), &e.normalized, &e.subtitle));
        assert!(!matches(
            &lower("Björk Spotify"),
            &e.normalized,
            &e.subtitle
        ));
    }
}

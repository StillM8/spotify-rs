//! The egui front-end: login screen, sidebar, content area and player bar.

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Vec2,
};

use crate::backend::{Backend, Cmd, Ev, RepeatMode};
use crate::config::AppConfig;
use crate::model::{PlaybackView, PlaylistView, SearchResults, TrackView};
use crate::theme::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Home,
    Search,
    Playlist,
    Liked,
    Queue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    Info,
    Error,
}

struct Toast {
    text: String,
    kind: ToastKind,
    at: Instant,
}

pub struct App {
    backend: Backend,
    cfg: AppConfig,
    client_id: String,
    redirect_uri: String,
    auth_url: Option<String>,
    logging_in: bool,
    show_advanced: bool,

    logged_in: bool,
    user_name: String,
    can_play: bool,

    view: View,
    search_query: String,
    search: SearchResults,
    searching: bool,

    playlists: Vec<PlaylistView>,
    selected_playlist: Option<PlaylistView>,
    tracks: Vec<TrackView>,
    tracks_total: u32,
    loading_tracks: bool,

    liked_tracks: Vec<TrackView>,
    liked_total: u32,
    loading_liked: bool,

    queue_current: Option<TrackView>,
    queue_upcoming: Vec<TrackView>,

    repeat_mode: RepeatMode,
    shuffle_on: bool,

    playback: Option<PlaybackView>,
    playback_at: Option<Instant>,
    devices: Vec<crate::model::DeviceView>,
    volume: f32,
    volume_dragging: bool,
    seek_preview: Option<f64>,
    last_play_uri: Option<String>,
    last_playback_poll: Instant,

    status: Option<Toast>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::theme::apply(&cc.egui_ctx);
        let cfg = AppConfig::load();
        let builtin = crate::config::BUILTIN_CLIENT_ID;
        let client_id = if cfg.client_id.trim().is_empty() {
            builtin.to_string()
        } else {
            cfg.client_id.clone()
        };
        let ctx = cc.egui_ctx.clone();
        let backend = Backend::spawn(move || ctx.request_repaint());
        Self {
            backend,
            client_id,
            redirect_uri: cfg.redirect_uri.clone(),
            cfg,
            auth_url: None,
            logging_in: false,
            show_advanced: false,
            logged_in: false,
            user_name: String::new(),
            can_play: false,
            view: View::Home,
            search_query: String::new(),
            search: SearchResults::default(),
            searching: false,
            playlists: Vec::new(),
            selected_playlist: None,
            tracks: Vec::new(),
            tracks_total: 0,
            loading_tracks: false,
            liked_tracks: Vec::new(),
            liked_total: 0,
            loading_liked: false,
            queue_current: None,
            queue_upcoming: Vec::new(),
            repeat_mode: RepeatMode::Off,
            shuffle_on: false,
            playback: None,
            playback_at: None,
            devices: Vec::new(),
            volume: 70.0,
            volume_dragging: false,
            seek_preview: None,
            last_play_uri: None,
            last_playback_poll: Instant::now(),
            status: None,
        }
    }

    fn toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.status = Some(Toast {
            text: text.into(),
            kind,
            at: Instant::now(),
        });
    }

    fn poll_events(&mut self) {
        while let Ok(ev) = self.backend.rx.try_recv() {
            match ev {
                Ev::AuthUrl(url) => {
                    self.auth_url = Some(url);
                }
                Ev::LoggedIn(name) => {
                    self.logged_in = true;
                    self.logging_in = false;
                    self.user_name = name;
                    self.can_play = false;
                    self.toast(ToastKind::Info, "Logged in to Spotify");
                }
                Ev::PlayerReady => self.can_play = true,
                Ev::NeedsPremium => {
                    self.can_play = false;
                }
                Ev::RateLimited => {
                    self.show_advanced = true;
                }
                Ev::LoggedOut => {
                    self.logged_in = false;
                    self.logging_in = false;
                    self.user_name.clear();
                    self.last_play_uri = None;
                    self.can_play = false;
                    self.playlists.clear();
                    self.selected_playlist = None;
                    self.tracks.clear();
                    self.tracks_total = 0;
                    self.liked_tracks.clear();
                    self.liked_total = 0;
                    self.queue_current = None;
                    self.queue_upcoming.clear();
                    self.playback = None;
                    self.devices.clear();
                    self.search = SearchResults::default();
                    self.view = View::Home;
                    self.toast(ToastKind::Info, "Logged out");
                }
                Ev::Playlists(list) => self.playlists = list,
                Ev::PlaylistTracks {
                    playlist_id,
                    tracks,
                    total,
                    offset,
                } => {
                    if self
                        .selected_playlist
                        .as_ref()
                        .is_some_and(|p| p.id == playlist_id)
                    {
                        if offset == 0 {
                            self.tracks = tracks;
                        } else {
                            self.tracks.extend(tracks);
                        }
                        self.tracks_total = total;
                        self.loading_tracks = false;
                    }
                }
                Ev::Liked {
                    tracks,
                    total,
                    offset,
                } => {
                    if offset == 0 {
                        self.liked_tracks = tracks;
                    } else {
                        self.liked_tracks.extend(tracks);
                    }
                    self.liked_total = total;
                    self.loading_liked = false;
                }
                Ev::Queue { current, upcoming } => {
                    self.queue_current = current;
                    self.queue_upcoming = upcoming;
                }
                Ev::Search(results) => {
                    self.search = results;
                    self.searching = false;
                }
                Ev::Playback(playback) => {
                    if !self.volume_dragging
                        && let Some(volume) = playback.as_ref().and_then(|p| p.volume)
                    {
                        self.volume = f32::from(volume);
                    }
                    self.playback = playback;
                    self.playback_at = Some(Instant::now());
                    self.seek_preview = None;
                }
                Ev::Devices(devices) => self.devices = devices,
                Ev::Status(message) => self.toast(ToastKind::Info, message),
                Ev::Error(message) => {
                    self.logging_in = false;
                    self.searching = false;
                    self.loading_tracks = false;
                    self.toast(ToastKind::Error, message);
                }
            }
        }
    }

    // ------------------------------------------------------------- actions

    fn start_login(&mut self) {
        if self.logging_in {
            return;
        }
        if self.client_id.trim().is_empty() {
            self.toast(ToastKind::Error, "Enter your Spotify Client ID first");
            return;
        }
        self.cfg.client_id = self.client_id.trim().to_string();
        self.cfg.redirect_uri = self.redirect_uri.trim().to_string();
        self.auth_url = None;
        self.logging_in = true;
        self.backend.send(Cmd::Login {
            client_id: self.cfg.client_id.clone(),
            redirect_uri: self.cfg.redirect_uri.clone(),
        });
    }

    fn do_search(&mut self) {
        let query = self.search_query.trim().to_string();
        if query.is_empty() {
            return;
        }
        self.searching = true;
        self.view = View::Search;
        self.backend.send(Cmd::Search(query));
    }

    fn open_playlist(&mut self, playlist: PlaylistView) {
        self.selected_playlist = Some(playlist.clone());
        self.tracks.clear();
        self.tracks_total = playlist.track_count;
        self.loading_tracks = true;
        self.view = View::Playlist;
        self.backend.send(Cmd::LoadPlaylist {
            id: playlist.id,
            offset: 0,
        });
    }

    fn open_liked(&mut self) {
        self.view = View::Liked;
        if self.liked_tracks.is_empty() {
            self.loading_liked = true;
            self.backend.send(Cmd::LoadLiked { offset: 0 });
        }
    }

    fn open_queue(&mut self) {
        self.view = View::Queue;
        self.backend.send(Cmd::LoadQueue);
    }

    fn toggle_play(&mut self) {
        match &self.playback {
            Some(p) if p.is_playing => self.backend.send(Cmd::Pause),
            _ => self.backend.send(Cmd::Resume),
        }
    }

    fn send_play_uris(&mut self, uris: Vec<String>, offset_uri: Option<String>) {
        let Some(uri) = offset_uri.as_ref().or_else(|| uris.first()).cloned() else {
            return;
        };
        self.last_play_uri = Some(uri.clone());
        if self.can_play {
            self.backend.send(Cmd::PlayUris { uris, offset_uri });
        } else {
            self.backend.open_spotify(&uri);
        }
    }

    fn send_play_context(&mut self, uri: String) {
        self.last_play_uri = Some(uri.clone());
        if self.can_play {
            self.backend.send(Cmd::PlayContext(uri));
        } else {
            self.backend.open_spotify(&uri);
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if !self.logged_in || !self.can_play || ctx.egui_wants_keyboard_input() {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
            self.toggle_play();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
            self.backend.send(Cmd::Next);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
            self.backend.send(Cmd::Prev);
        }
    }

    // ------------------------------------------------------------- screens

    fn login_screen(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            let rect = ui.max_rect();
            ui.painter().circle_filled(
                rect.right_top() + Vec2::new(-120.0, 60.0),
                220.0,
                Color32::from_rgba_unmultiplied(0x1d, 0xb9, 0x54, 16),
            );
            ui.painter().circle_filled(
                rect.left_bottom() + Vec2::new(80.0, -80.0),
                180.0,
                Color32::from_rgba_unmultiplied(0x1d, 0xb9, 0x54, 12),
            );
        });

        egui::Area::new(egui::Id::unique("login-card"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ui.ctx(), |ui| {
                egui::Frame::default()
                    .fill(PANEL)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(28))
                    .stroke(Stroke::new(1.0, BORDER))
                    .show(ui, |ui| {
                        ui.set_width(430.0);
                        ui.vertical_centered(|ui| {
                            logo_mark(ui, 54.0);
                            ui.add_space(12.0);
                            ui.label(RichText::new("Spotify-rs").size(30.0).strong().color(TEXT));
                            ui.label(
                                RichText::new("A native Spotify client written in Rust")
                                    .size(13.0)
                                    .color(MUTED),
                            );
                        });

                        ui.add_space(22.0);
                        if self.show_advanced || self.client_id.trim().is_empty() {
                            text_field(
                                ui,
                                "CLIENT ID",
                                &mut self.client_id,
                                "Paste your Spotify app Client ID",
                            );
                            ui.add_space(10.0);
                            text_field(ui, "REDIRECT URI", &mut self.redirect_uri, "");
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(
                                    "Add this exact redirect URI to your app \
                                     (developer.spotify.com/dashboard).",
                                )
                                .size(11.0)
                                .color(MUTED),
                            );
                            ui.add_space(18.0);
                        }

                        let label = if self.logging_in {
                            "Waiting for Spotify…"
                        } else {
                            "Log in with Spotify"
                        };
                        let button = egui::Button::new(
                            RichText::new(label)
                                .size(15.0)
                                .strong()
                                .color(Color32::BLACK),
                        )
                        .fill(ACCENT)
                        .corner_radius(CornerRadius::same(24))
                        .min_size(Vec2::new(ui.available_width(), 44.0));
                        if ui.add(button).clicked() {
                            self.start_login();
                        }

                        if self.logging_in {
                            ui.add_space(12.0);
                            ui.vertical_centered(|ui| {
                                ui.spinner();
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("Finish signing in to Spotify in your browser")
                                        .size(12.0)
                                        .color(MUTED),
                                );
                            });
                        } else if self.auth_url.is_none() {
                            ui.add_space(8.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("You'll sign in on spotify.com in your browser.")
                                        .size(11.0)
                                        .color(MUTED),
                                );
                            });
                        }
                        ui.vertical_centered(|ui| {
                            if ui
                                .small_button("Open Spotify without signing in here")
                                .clicked()
                            {
                                self.backend.open_spotify("spotify:");
                            }
                        });
                        if let Some(url) = &self.auth_url {
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("Browser didn't open? Open this link:")
                                    .size(11.0)
                                    .color(MUTED),
                            );
                            ui.add(
                                egui::Label::new(RichText::new(url).size(10.0).color(ACCENT))
                                    .truncate(),
                            );
                        }

                        ui.add_space(10.0);
                        ui.vertical_centered(|ui| {
                            if self.show_advanced {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Back").size(10.0).color(MUTED),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    self.show_advanced = false;
                                }
                            } else if !self.client_id.trim().is_empty()
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Use a different Spotify app")
                                                .size(10.0)
                                                .color(MUTED),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                            {
                                self.show_advanced = true;
                            }
                        });
                    });
            });
    }

    // ------------------------------------------------------------ main shell

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("sidebar")
            .exact_size(236.0)
            .resizable(false)
            .frame(
                egui::Frame::default()
                    .fill(SIDEBAR)
                    .inner_margin(Margin::symmetric(12, 16)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    logo_mark(ui, 26.0);
                    ui.label(RichText::new("Spotify-rs").size(18.0).strong().color(TEXT));
                });
                ui.add_space(14.0);

                if nav_item(ui, "Home", self.view == View::Home) {
                    self.view = View::Home;
                }
                if nav_item(ui, "Search", self.view == View::Search) {
                    self.view = View::Search;
                }
                if nav_item(ui, "Liked Songs", self.view == View::Liked) {
                    self.open_liked();
                }
                if nav_item(ui, "Queue", self.view == View::Queue) {
                    self.open_queue();
                }

                if !self.can_play {
                    ui.add_space(8.0);
                    if ui
                        .small_button("Enable in-app playback (Premium)")
                        .clicked()
                    {
                        self.backend.send(Cmd::EnablePlayer);
                    }
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("PLAYLISTS").size(10.0).strong().color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Reload").size(10.0).color(MUTED))
                                    .frame(false),
                            )
                            .clicked()
                        {
                            self.backend.send(Cmd::LoadPlaylists);
                        }
                    });
                });
                ui.separator();

                let mut to_open = None;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.playlists.is_empty() {
                            ui.label(
                                RichText::new("No playlists loaded yet")
                                    .size(12.0)
                                    .color(MUTED),
                            );
                        }
                        for playlist in &self.playlists {
                            let selected = self
                                .selected_playlist
                                .as_ref()
                                .is_some_and(|s| s.id == playlist.id);
                            if ui
                                .selectable_label(
                                    selected,
                                    RichText::new(&playlist.name).size(13.0),
                                )
                                .clicked()
                            {
                                to_open = Some(playlist.clone());
                            }
                        }
                    });
                if let Some(playlist) = to_open {
                    self.open_playlist(playlist);
                }

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Log out").size(12.0).color(MUTED))
                                .frame(false),
                        )
                        .clicked()
                    {
                        self.backend.send(Cmd::Logout);
                    }
                    if !self.user_name.is_empty() {
                        ui.label(
                            RichText::new(&self.user_name)
                                .size(12.0)
                                .color(TEXT)
                                .strong(),
                        );
                        ui.label(RichText::new("LOGGED IN").size(9.0).color(MUTED));
                    }
                });
            });
    }

    fn player_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("player-bar")
            .exact_size(96.0)
            .frame(
                egui::Frame::default()
                    .fill(PLAYER)
                    .inner_margin(Margin::symmetric(18, 10))
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .show(ui, |ui| {
                if !self.can_play {
                    ui.vertical_centered(|ui| {
                        ui.add_space(7.0);
                        if ui
                            .button(RichText::new("Open in Spotify").color(ACCENT))
                            .clicked()
                        {
                            let uri = self
                                .last_play_uri
                                .clone()
                                .unwrap_or_else(|| "spotify:".into());
                            self.backend.open_spotify(&uri);
                        }
                        ui.label(
                            RichText::new("Playback stays in the official Spotify app.")
                                .size(11.0)
                                .color(MUTED),
                        );
                    });
                    return;
                }
                let width = ui.available_width();
                let play = self.playback.clone().unwrap_or_default();

                ui.horizontal_centered(|ui| {
                    // Now playing (left).
                    ui.allocate_ui_with_layout(
                        Vec2::new(width * 0.27, 62.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            art_placeholder(ui, 48.0, &play.track_name);
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&play.track_name)
                                            .size(14.0)
                                            .strong()
                                            .color(TEXT),
                                    )
                                    .truncate(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&play.artists).size(12.0).color(MUTED),
                                    )
                                    .truncate(),
                                );
                            });
                        },
                    );

                    // Transport + progress (center).
                    ui.allocate_ui_with_layout(
                        Vec2::new(width * 0.45, 66.0),
                        Layout::top_down(Align::Center),
                        |ui| {
                            ui.horizontal(|ui| {
                                let shuffle_color = if self.shuffle_on { ACCENT } else { MUTED };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Shuffle").size(9.0).color(shuffle_color),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    self.shuffle_on = !self.shuffle_on;
                                    self.backend.send(Cmd::Shuffle(self.shuffle_on));
                                }
                                if icon_button(ui, Icon::Prev, 28.0, false).clicked() {
                                    self.backend.send(Cmd::Prev);
                                }
                                if play.is_playing {
                                    if icon_button(ui, Icon::Pause, 38.0, true).clicked() {
                                        self.backend.send(Cmd::Pause);
                                    }
                                } else if icon_button(ui, Icon::Play, 38.0, true).clicked() {
                                    self.backend.send(Cmd::Resume);
                                }
                                if icon_button(ui, Icon::Next, 28.0, false).clicked() {
                                    self.backend.send(Cmd::Next);
                                }
                                let repeat_label = match self.repeat_mode {
                                    RepeatMode::Off => "Repeat",
                                    RepeatMode::Context => "Repeat all",
                                    RepeatMode::Track => "Repeat 1",
                                };
                                let repeat_color = if self.repeat_mode == RepeatMode::Off {
                                    MUTED
                                } else {
                                    ACCENT
                                };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(repeat_label)
                                                .size(9.0)
                                                .color(repeat_color),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    self.repeat_mode = self.repeat_mode.next();
                                    self.backend.send(Cmd::Repeat(self.repeat_mode));
                                }
                            });

                            let elapsed = self
                                .playback_at
                                .map(|t| t.elapsed().as_millis() as u32)
                                .unwrap_or(0);
                            let shown = if play.is_playing {
                                play.progress_ms.saturating_add(elapsed)
                            } else {
                                play.progress_ms
                            }
                            .min(play.duration_ms);
                            let duration = play.duration_ms.max(1) as f64;
                            let mut value = self.seek_preview.unwrap_or(shown as f64).min(duration);
                            let slider_width = (width * 0.45).min(420.0);
                            let response = ui.add_sized(
                                [slider_width, 12.0],
                                egui::Slider::new(&mut value, 0.0..=duration).show_value(false),
                            );
                            if response.dragged() {
                                self.seek_preview = Some(value);
                            }
                            if response.drag_stopped() {
                                self.backend.send(Cmd::Seek(value as u32));
                                self.seek_preview = None;
                            }
                            ui.horizontal(|ui| {
                                ui.set_width(slider_width);
                                ui.label(
                                    RichText::new(fmt_duration(shown)).size(10.0).color(MUTED),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(fmt_duration(play.duration_ms))
                                            .size(10.0)
                                            .color(MUTED),
                                    );
                                });
                            });
                        },
                    );

                    // Devices + volume (right).
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut volume = self.volume;
                        let response = ui.add_sized(
                            [90.0, 16.0],
                            egui::Slider::new(&mut volume, 0.0..=100.0).show_value(false),
                        );
                        self.volume = volume;
                        self.volume_dragging = response.dragged();
                        if response.drag_stopped() || response.clicked() {
                            self.backend.send(Cmd::SetVolume(volume as u8));
                        }
                        ui.label(RichText::new("VOL").size(9.0).color(MUTED));

                        let active_name = self
                            .devices
                            .iter()
                            .find(|d| d.is_active)
                            .map(|d| d.name.clone())
                            .or_else(|| self.playback.as_ref().map(|p| p.device_name.clone()))
                            .filter(|n| !n.is_empty())
                            .unwrap_or_else(|| "No device".to_string());
                        egui::ComboBox::from_id_salt("device-combo")
                            .selected_text(RichText::new(active_name).size(11.0))
                            .width(140.0)
                            .show_ui(ui, |ui| {
                                if self.devices.is_empty() {
                                    ui.label(
                                        RichText::new("No devices online").size(11.0).color(MUTED),
                                    );
                                }
                                for device in &self.devices {
                                    if ui
                                        .selectable_label(device.is_active, &device.name)
                                        .clicked()
                                        && let Some(id) = &device.id
                                    {
                                        self.backend.send(Cmd::Transfer(id.clone()));
                                    }
                                }
                            });
                    });
                });
            });
    }

    fn main_panel(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(24, 16)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let search_width = (ui.available_width() - 96.0).max(120.0);
                    let response = ui.add_sized(
                        [search_width, 30.0],
                        egui::TextEdit::singleline(&mut self.search_query)
                            .hint_text("Search Spotify…")
                            .margin(Margin::symmetric(10, 6)),
                    );
                    if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.do_search();
                    }
                    let button =
                        egui::Button::new(RichText::new("Search").strong().color(Color32::BLACK))
                            .fill(ACCENT)
                            .min_size(Vec2::new(80.0, 30.0));
                    if ui.add(button).clicked() {
                        self.do_search();
                    }
                });
                ui.add_space(12.0);

                match self.view {
                    View::Home => self.home_view(ui),
                    View::Search => self.search_view(ui),
                    View::Playlist => self.playlist_view(ui),
                    View::Liked => self.liked_view(ui),
                    View::Queue => self.queue_view(ui),
                }
            });
    }

    // --------------------------------------------------------------- views

    fn home_view(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Home").size(26.0).strong().color(TEXT));
        ui.label(
            RichText::new("Pick a playlist on the left, or search for something.")
                .size(13.0)
                .color(MUTED),
        );
        ui.add_space(16.0);

        ui.label(RichText::new("Your playlists").size(17.0).strong());
        ui.add_space(4.0);
        let mut to_open = None;
        if self.playlists.is_empty() {
            ui.label(RichText::new("No playlists yet.").size(12.0).color(MUTED));
        }
        ui.horizontal_wrapped(|ui| {
            for playlist in &self.playlists {
                let button = egui::Button::new(RichText::new(&playlist.name).size(13.0))
                    .fill(PANEL)
                    .min_size(Vec2::new(170.0, 40.0));
                if ui.add(button).clicked() {
                    to_open = Some(playlist.clone());
                }
            }
        });
        if let Some(playlist) = to_open {
            self.open_playlist(playlist);
        }

        if !self.can_play {
            return;
        }
        ui.add_space(18.0);
        ui.label(RichText::new("Devices").size(17.0).strong());
        ui.add_space(4.0);
        let mut transfer = None;
        if self.devices.is_empty() {
            ui.label(
                RichText::new(
                    "No devices online. Open Spotify on your phone or computer, then reload.",
                )
                .size(12.0)
                .color(MUTED),
            );
        }
        for device in &self.devices {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&device.name)
                        .size(13.0)
                        .color(if device.is_active { ACCENT } else { TEXT }),
                );
                if device.is_active {
                    ui.label(RichText::new("active").size(10.0).color(ACCENT));
                } else if ui.small_button("Connect").clicked() {
                    transfer = device.id.clone();
                }
            });
        }
        if let Some(id) = transfer {
            self.backend.send(Cmd::Transfer(id));
        }
        if ui.button("Refresh devices").clicked() {
            self.backend.send(Cmd::LoadDevices);
        }
    }

    fn search_view(&mut self, ui: &mut egui::Ui) {
        if self.searching {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Searching…").color(MUTED));
            });
            return;
        }
        if self.search.tracks.is_empty()
            && self.search.albums.is_empty()
            && self.search.artists.is_empty()
        {
            ui.label(
                RichText::new("Search for tracks, albums or artists above.")
                    .size(13.0)
                    .color(MUTED),
            );
            return;
        }

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !self.search.tracks.is_empty() {
                    section_title(ui, "Tracks");
                    let mut play = None;
                    for (index, track) in self.search.tracks.iter().enumerate() {
                        if track_row(ui, index, track, Some(self.can_play)) {
                            play = Some(track.uri.clone());
                        }
                    }
                    if let Some(uri) = play {
                        let uris = self.search.tracks.iter().map(|t| t.uri.clone()).collect();
                        self.send_play_uris(uris, Some(uri));
                    }
                }

                if !self.search.albums.is_empty() {
                    section_title(ui, "Albums");
                    let mut play = None;
                    for (index, album) in self.search.albums.iter().enumerate() {
                        if collection_row(ui, index, &album.name, &album.artists, self.can_play) {
                            play = Some(album.uri.clone());
                        }
                    }
                    if let Some(uri) = play {
                        self.send_play_context(uri);
                    }
                }

                if !self.search.artists.is_empty() {
                    section_title(ui, "Artists");
                    let mut play = None;
                    for (index, artist) in self.search.artists.iter().enumerate() {
                        if collection_row(ui, index, &artist.name, "Artist", self.can_play) {
                            play = Some(artist.uri.clone());
                        }
                    }
                    if let Some(uri) = play {
                        self.send_play_context(uri);
                    }
                }
            });
    }

    fn playlist_view(&mut self, ui: &mut egui::Ui) {
        let Some(playlist) = self.selected_playlist.clone() else {
            ui.label(RichText::new("Select a playlist.").color(MUTED));
            return;
        };

        ui.horizontal(|ui| {
            art_placeholder(ui, 112.0, &playlist.name);
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("PLAYLIST").size(10.0).strong().color(MUTED));
                ui.label(
                    RichText::new(&playlist.name)
                        .size(34.0)
                        .strong()
                        .color(TEXT),
                );
                ui.label(
                    RichText::new(format!("{} · {} tracks", playlist.owner, self.tracks_total))
                        .size(12.0)
                        .color(MUTED),
                );
                ui.add_space(10.0);
                let play_button = egui::Button::new(
                    RichText::new(if self.can_play {
                        "Play"
                    } else {
                        "Open in Spotify"
                    })
                    .strong()
                    .color(Color32::BLACK),
                )
                .fill(ACCENT)
                .corner_radius(CornerRadius::same(18))
                .min_size(Vec2::new(84.0, 32.0));
                if ui.add(play_button).clicked() {
                    self.send_play_context(playlist.uri.clone());
                }
            });
        });
        ui.add_space(8.0);
        ui.separator();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.loading_tracks {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Loading tracks…").color(MUTED));
                    });
                }
                let mut play = None;
                for (index, track) in self.tracks.iter().enumerate() {
                    if track_row(ui, index, track, Some(self.can_play)) {
                        play = Some(track.uri.clone());
                    }
                }
                if let Some(uri) = play {
                    let uris = self.tracks.iter().map(|t| t.uri.clone()).collect();
                    self.send_play_uris(uris, Some(uri));
                }
                if !self.loading_tracks && self.tracks_total as usize > self.tracks.len() {
                    ui.add_space(6.0);
                    if ui
                        .button(format!(
                            "Load more ({} of {})",
                            self.tracks.len(),
                            self.tracks_total
                        ))
                        .clicked()
                    {
                        self.loading_tracks = true;
                        self.backend.send(Cmd::LoadPlaylist {
                            id: playlist.id.clone(),
                            offset: self.tracks.len() as u32,
                        });
                    }
                }
            });
    }

    fn liked_view(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            art_placeholder(ui, 96.0, "Liked Songs");
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("COLLECTION").size(10.0).strong().color(MUTED));
                ui.label(RichText::new("Liked Songs").size(30.0).strong().color(TEXT));
                ui.label(
                    RichText::new(format!("{} tracks", self.liked_total))
                        .size(12.0)
                        .color(MUTED),
                );
                ui.add_space(8.0);
                let play_button = egui::Button::new(
                    RichText::new(if self.can_play {
                        "Play"
                    } else {
                        "Open in Spotify"
                    })
                    .strong()
                    .color(Color32::BLACK),
                )
                .fill(ACCENT)
                .corner_radius(CornerRadius::same(18))
                .min_size(Vec2::new(84.0, 32.0));
                if ui.add(play_button).clicked() {
                    if self.can_play {
                        let uris = self.liked_tracks.iter().map(|t| t.uri.clone()).collect();
                        self.send_play_uris(uris, None);
                    } else {
                        self.backend.open_spotify("spotify:collection:tracks");
                    }
                }
            });
        });
        ui.add_space(8.0);
        ui.separator();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.loading_liked {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Loading liked songs…").color(MUTED));
                    });
                }
                let mut play = None;
                for (index, track) in self.liked_tracks.iter().enumerate() {
                    if track_row(ui, index, track, Some(self.can_play)) {
                        play = Some(track.uri.clone());
                    }
                }
                if let Some(uri) = play {
                    let uris = self.liked_tracks.iter().map(|t| t.uri.clone()).collect();
                    self.send_play_uris(uris, Some(uri));
                }
                if !self.loading_liked && self.liked_total as usize > self.liked_tracks.len() {
                    ui.add_space(6.0);
                    if ui
                        .button(format!(
                            "Load more ({} of {})",
                            self.liked_tracks.len(),
                            self.liked_total
                        ))
                        .clicked()
                    {
                        self.loading_liked = true;
                        self.backend.send(Cmd::LoadLiked {
                            offset: self.liked_tracks.len() as u32,
                        });
                    }
                }
            });
    }

    fn queue_view(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Queue").size(26.0).strong().color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Refresh").clicked() {
                    self.backend.send(Cmd::LoadQueue);
                }
            });
        });
        ui.add_space(6.0);

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                section_title(ui, "Now playing");
                match &self.queue_current {
                    Some(track) => {
                        track_row(ui, 0, track, None);
                    }
                    None => {
                        ui.label(RichText::new("Nothing playing").size(12.0).color(MUTED));
                    }
                }
                section_title(ui, "Next up");
                if self.queue_upcoming.is_empty() {
                    ui.label(RichText::new("The queue is empty").size(12.0).color(MUTED));
                }
                for (index, track) in self.queue_upcoming.iter().enumerate() {
                    track_row(ui, index, track, None);
                }
            });
    }

    fn toast_overlay(&self, ctx: &egui::Context) {
        let Some(toast) = &self.status else {
            return;
        };
        let fill = match toast.kind {
            ToastKind::Info => ACCENT,
            ToastKind::Error => DANGER,
        };
        let text_color = match toast.kind {
            ToastKind::Info => Color32::BLACK,
            ToastKind::Error => Color32::WHITE,
        };
        egui::Area::new(egui::Id::unique("toast"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -112.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(fill)
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&toast.text).size(13.0).color(text_color));
                    });
            });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_events();

        if let Some(toast) = &self.status {
            let lifetime = match toast.kind {
                ToastKind::Info => Duration::from_secs(5),
                ToastKind::Error => Duration::from_secs(10),
            };
            if toast.at.elapsed() > lifetime {
                self.status = None;
            }
        }

        if self.logged_in {
            let interval = if self.playback.is_some() {
                Duration::from_secs(4)
            } else {
                Duration::from_secs(12)
            };
            if self.can_play && self.last_playback_poll.elapsed() > interval {
                self.last_playback_poll = Instant::now();
                self.backend.send(Cmd::RefreshPlayback);
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        self.shortcuts(&ctx);

        if self.logged_in {
            self.player_bar(ui);
            self.sidebar(ui);
            self.main_panel(ui);
        } else {
            self.login_screen(ui);
        }

        self.toast_overlay(&ctx);
    }
}

// ---------------------------------------------------------------- widgets

fn text_field(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    ui.label(RichText::new(label).size(10.0).strong().color(MUTED));
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(10, 8)),
    );
}

fn nav_item(ui: &mut egui::Ui, label: &str, selected: bool) -> bool {
    ui.selectable_label(selected, RichText::new(label).size(14.0))
        .clicked()
}

fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).size(18.0).strong().color(TEXT));
    ui.add_space(2.0);
}

fn logo_mark(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), size / 2.0, ACCENT);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "S",
        egui::FontId::proportional(size * 0.55),
        Color32::BLACK,
    );
}

fn art_placeholder(ui: &mut egui::Ui, size: f32, seed: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let hash = seed.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    let color = ART_PALETTE[hash % ART_PALETTE.len()];
    ui.painter().rect_filled(rect, CornerRadius::same(6), color);
    let letter = seed
        .chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('♪')
        .to_uppercase()
        .to_string();
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        letter,
        egui::FontId::proportional(size * 0.4),
        Color32::from_rgba_unmultiplied(255, 255, 255, 200),
    );
}

fn track_row(ui: &mut egui::Ui, index: usize, track: &TrackView, play_here: Option<bool>) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.set_min_height(38.0);
        ui.add_sized(
            [26.0, 18.0],
            egui::Label::new(
                RichText::new(format!("{}", index + 1))
                    .size(12.0)
                    .color(MUTED),
            ),
        );
        if let Some(play_here) = play_here
            && item_action(ui, play_here)
        {
            clicked = true;
        }
        ui.add_space(6.0);
        let title_width = (ui.available_width() * 0.45).max(140.0);
        ui.allocate_ui_with_layout(
            Vec2::new(title_width, 34.0),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.add(
                    egui::Label::new(RichText::new(&track.name).size(13.5).color(TEXT)).truncate(),
                );
                ui.add(
                    egui::Label::new(RichText::new(&track.artists).size(11.0).color(MUTED))
                        .truncate(),
                );
            },
        );
        ui.add(egui::Label::new(RichText::new(&track.album).size(12.0).color(MUTED)).truncate());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(fmt_duration(track.duration_ms))
                    .size(12.0)
                    .color(MUTED),
            );
        });
    });
    ui.separator();
    clicked
}

fn collection_row(
    ui: &mut egui::Ui,
    index: usize,
    title: &str,
    subtitle: &str,
    play_here: bool,
) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.set_min_height(34.0);
        ui.add_sized(
            [26.0, 18.0],
            egui::Label::new(
                RichText::new(format!("{}", index + 1))
                    .size(12.0)
                    .color(MUTED),
            ),
        );
        if item_action(ui, play_here) {
            clicked = true;
        }
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.add(egui::Label::new(RichText::new(title).size(13.5).color(TEXT)).truncate());
            ui.add(egui::Label::new(RichText::new(subtitle).size(11.0).color(MUTED)).truncate());
        });
    });
    ui.separator();
    clicked
}

fn item_action(ui: &mut egui::Ui, play_here: bool) -> bool {
    if play_here {
        icon_button(ui, Icon::Play, 24.0, false).clicked()
    } else {
        ui.small_button("Open in Spotify").clicked()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Icon {
    Play,
    Pause,
    Prev,
    Next,
}

fn icon_button(ui: &mut egui::Ui, icon: Icon, size: f32, filled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();

    let background = if filled {
        if hovered { ACCENT_HOVER } else { ACCENT }
    } else if hovered {
        Color32::from_rgb(0x2c, 0x2c, 0x2c)
    } else {
        Color32::TRANSPARENT
    };
    let foreground = if filled {
        Color32::BLACK
    } else if hovered {
        ACCENT_HOVER
    } else {
        TEXT
    };

    if background != Color32::TRANSPARENT {
        painter.circle_filled(rect.center(), size / 2.0, background);
    }

    let center = rect.center();
    let s = size * 0.26;
    match icon {
        Icon::Play => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(center.x - s * 0.7, center.y - s),
                    egui::pos2(center.x - s * 0.7, center.y + s),
                    egui::pos2(center.x + s, center.y),
                ],
                foreground,
                Stroke::NONE,
            ));
        }
        Icon::Pause => {
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(center.x - s * 0.8, center.y - s),
                    Vec2::new(s * 0.55, s * 2.0),
                ),
                CornerRadius::same(1),
                foreground,
            );
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(center.x + s * 0.25, center.y - s),
                    Vec2::new(s * 0.55, s * 2.0),
                ),
                CornerRadius::same(1),
                foreground,
            );
        }
        Icon::Prev | Icon::Next => {
            let dir = if icon == Icon::Prev { -1.0 } else { 1.0 };
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(center.x + dir * s, center.y - s),
                    egui::pos2(center.x + dir * s, center.y + s),
                    egui::pos2(center.x - dir * s * 0.6, center.y),
                ],
                foreground,
                Stroke::NONE,
            ));
            let bar_x = center.x - dir * s * 0.95;
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(bar_x - s * 0.18, center.y - s),
                    Vec2::new(s * 0.36, s * 2.0),
                ),
                CornerRadius::same(1),
                foreground,
            );
        }
    }

    response
}

fn fmt_duration(ms: u32) -> String {
    let total = ms / 1000;
    format!("{}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
mod tests {
    use super::fmt_duration;

    #[test]
    fn formats_durations() {
        assert_eq!(fmt_duration(0), "0:00");
        assert_eq!(fmt_duration(65_000), "1:05");
        assert_eq!(fmt_duration(225_123), "3:45");
    }
}

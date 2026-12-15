use crate::{
    spotify_shelf,
    state::State,
    view::{ACCENT, CARD, LINE, MUTED, PRIMARY, SIDE, button, c, display, label},
};
use rune::{El, TextStyle, Tx, col, el, row, text_input};

pub fn render(s: &State) -> El {
    let shelf = &s.spotify_shelf;
    let mut page = col().key("spotify-shelf").w_full().gap(13.)
        .child(row().w_full().center_y().gap(13.).child(spotify_icon()).child(display("Spotify Library", 30.).grow(1.).min_w(0.)))
        .child(label("Your Spotify library is separate from device files and music servers. Playback opens in Spotify.", 13., 530., MUTED).wrap());
    if let Some(snapshot) = &shelf.snapshot {
        page = page
            .child(
                label(
                    "Up to 20 items per section. Open Spotify for the full library.",
                    12.,
                    540.,
                    MUTED,
                )
                .wrap(),
            )
            .child(
                row().gap(7.).child(
                    button("spotify-shelf-disconnect", "Disconnect", false, |s| {
                        s.spotify_shelf.cancel()
                    })
                    .h(44.),
                ),
            )
            .child(section(
                "Playlists",
                &snapshot.playlists,
                "https://open.spotify.com/collection/playlists",
            ))
            .child(section(
                "Saved albums",
                &snapshot.albums,
                "https://open.spotify.com/collection/albums",
            ))
            .child(section(
                "Liked songs",
                &snapshot.tracks,
                "https://open.spotify.com/collection/tracks",
            ));
    } else if shelf.pending() {
        page = page.child(
            row().child(
                button("spotify-shelf-cancel", "Cancel sign-in", false, |s| {
                    s.spotify_shelf.cancel()
                })
                .h(44.),
            ),
        );
    } else {
        page = page.child(
            col().key("spotify-personal-config").w_full().gap(9.).padding(14.).radius(12.).fill(c(SIDE)).border(1., c(LINE))
                .child(label("Personal preview", 15., 700., PRIMARY))
                .child(label("Use a Spotify developer app you control. Spotify limits Personal access to the owner and approved users.", 13., 530., MUTED).wrap())
                .child(label(format!("Register this redirect: {}", spotify_shelf::REDIRECT_TO_REGISTER), 12., 600., ACCENT).wrap())
                .child(text_input(&shelf.client_id, TextStyle::new(13., 530.))
                    .key("spotify-shelf-client").label("Spotify Client ID")
                    .placeholder("Client ID only, not the client secret", c(MUTED)).single_line()
                    .h(43.).w_full().px(9.).py(10.).radius(8.).fill(c(CARD)).color(c(PRIMARY))
                    .focus_ring(1., 1., c(ACCENT)).on_edit(|s: &mut State| &mut s.spotify_shelf.client_id))
                .child(row().gap(7.)
                    .child(button("spotify-shelf-signin", "Sign in with Spotify", true, |_| {}).h(44.)
                        .on_press(|s: &mut State, tx: &mut Tx| match s.spotify_shelf.start(s.worker_wake.clone()) {
                            Ok(url) => {
                                if let Some(root) = s.profile_root()
                                    && s.spotify_shelf.remember_client(&root).is_err() {
                                    s.spotify_shelf.message = "Continue on Spotify’s page. The Client ID couldn’t be saved.".into();
                                }
                                if tx.open_url_then(url.as_str(), |s: &mut State, result, _| {
                                    if result.is_err() {
                                        s.spotify_shelf.cancel();
                                        s.spotify_shelf.message = "Couldn’t open Spotify sign-in.".into();
                                    }
                                }).is_err() {
                                    s.spotify_shelf.cancel();
                                    s.spotify_shelf.message = "Couldn’t open Spotify sign-in.".into();
                                }
                            }
                            Err(error) => s.spotify_shelf.message = error,
                        }))));
        page = page.child(
            row().child(
                outbound(
                    "spotify-developer-dashboard",
                    "Spotify Developer Dashboard",
                    "https://developer.spotify.com/dashboard/",
                )
                .h(44.),
            ),
        );
    }
    if !shelf.message.is_empty() {
        page = page.child(label(&shelf.message, 13., 600., ACCENT).wrap());
    }
    page
}

fn spotify_icon() -> El {
    use std::sync::OnceLock;
    static PIXELS: OnceLock<Option<rune::Pixels>> = OnceLock::new();
    match PIXELS.get_or_init(|| {
        let limits = rune::ImageLimits::new()
            .with_max_side(128)
            .with_max_pixels(16384);
        let rgba = rune::raster_rgba_cover(
            include_bytes!("../assets/spotify-white-icon.png"),
            96,
            limits,
        )
        .ok()?;
        let pixels = rune::Pixels::new();
        pixels.replace(96, 96, rgba);
        Some(pixels)
    }) {
        Some(pixels) => el()
            .size(27., 27.)
            .shrink_by(0.)
            .pixels_fit(pixels, rune::SurfaceFit::Fit),
        None => el(),
    }
}

fn section(
    title: &str,
    result: &Result<Vec<spotify_shelf::Item>, String>,
    collection: &'static str,
) -> El {
    let mut body = col()
        .w_full()
        .gap(5.)
        .child(label(title, 17., 700., PRIMARY));
    match result {
        Ok(list) if list.is_empty() => {
            body = body.child(label("Nothing to show here yet.", 13., 520., MUTED))
        }
        Ok(list) => {
            for (i, item) in list.iter().enumerate() {
                let href = item.href.clone();
                let access_label = format!("Open {} on Spotify", item.title);
                body = body.child(
                    row()
                        .key(format!("spotify-shelf-{title}-{i}"))
                        .role("button")
                        .label(access_label)
                        .focusable(true)
                        .w_full()
                        .min_h(47.)
                        .center_y()
                        .gap(8.)
                        .padding(8.)
                        .radius(8.)
                        .fill(c(SIDE))
                        .hover(c(CARD))
                        .focus_ring(1., 1., c(ACCENT))
                        .child(
                            col()
                                .grow(1.)
                                .min_w(0.)
                                .gap(3.)
                                .child(label(&item.title, 14., 675., PRIMARY).truncate_fade())
                                .child(if item.subtitle.is_empty() {
                                    el()
                                } else {
                                    label(&item.subtitle, 12., 520., MUTED).truncate_fade()
                                }),
                        )
                        .child(label("Spotify ↗", 11., 700., 0x1ed760))
                        .on_press(move |s: &mut State, tx: &mut Tx| open(s, tx, &href)),
                );
            }
        }
        Err(error) => body = body.child(label(error, 13., 520., MUTED).wrap()),
    }
    body.child(
        row().child(
            outbound(
                format!("spotify-shelf-more-{title}"),
                "Open in Spotify",
                collection,
            )
            .h(44.),
        ),
    )
}

fn outbound(key: impl Into<String>, title: &str, href: &'static str) -> El {
    button(key, title, false, |_| {}).on_press(move |s: &mut State, tx: &mut Tx| open(s, tx, href))
}

fn open(s: &mut State, tx: &mut Tx, href: &str) {
    if href.starts_with("https://open.spotify.com/") {
        s.source.cancel_playback();
    }
    if tx
        .open_url_then(href, |s: &mut State, result, _| {
            if result.is_err() {
                s.spotify_shelf.message = "Couldn’t open the link.".into();
            }
        })
        .is_err()
    {
        s.spotify_shelf.message = "Couldn’t open the link.".into();
    }
}

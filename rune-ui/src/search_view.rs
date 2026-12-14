//! One search page, with clear boundaries between local files, catalog records and providers.
use std::collections::HashSet;
use std::path::Path;

use rune::{El, col, el, row};

use crate::catalog::Recording;
use crate::discovery::CatalogTab;
use crate::preferences::Language;
use crate::state::{Page, State};
use crate::view::{
    ACCENT, HOVER, LINE, MUTED, PRIMARY, SIDE, artwork, button, c, display, ink, kicker, label,
    local_sleeve,
};

const MAX_QUERY_CHARS: usize = 240;
const TRACK_LIMIT: usize = 8;
const GROUP_LIMIT: usize = 6;

pub fn render(s: &State, compact: bool, hover_reveal: bool) -> El {
    let language = s.preferences.language;
    let raw = s.query.text.trim();
    let query: String = raw.chars().take(MAX_QUERY_CHARS).collect();
    let heading = language.tr("Search", "Buscar");
    let base = col().w_full().gap(14.).child(
        col()
            .gap(5.)
            .child(kicker(
                language.tr("FIND SOMETHING TO PLAY", "ENCUENTRA QUÉ ESCUCHAR"),
                ACCENT,
            ))
            .child(display(heading, if compact { 32. } else { 39. }))
            .child(
                label(
                    if query.is_empty() {
                        language
                            .tr(
                                "Find songs, releases and artists from the search box above.",
                                "Busca canciones, álbumes y artistas en la barra superior.",
                            )
                            .to_owned()
                    } else {
                        format!(
                            "{} “{}”",
                            language.tr("Results for", "Resultados para"),
                            query.chars().take(90).collect::<String>(),
                        )
                    },
                    13.,
                    510.,
                    MUTED,
                )
                .w_full()
                .truncate_fade(),
            ),
    );
    if query.is_empty() {
        return base.child(label(
            language.tr(
                "Your saved files and catalog are searchable without signing in.",
                "Puedes buscar en los archivos guardados y el catálogo sin iniciar sesión.",
            ),
            13.,
            510.,
            MUTED,
        ));
    }

    let query_terms = normalized(&query);
    let catalog_hits = if query_terms.is_empty() {
        Vec::new()
    } else {
        s.discovery.catalog.search(&query)
    };
    let (mut body, local_count) = local_results(base, s, language, &query_terms);
    let catalog_count = catalog_hits.len();
    if catalog_count > 0 {
        body = catalog_results(body, &catalog_hits, language, &query_terms);
    }

    let (provider, spotify_count) = spotify_results(body, s, language, hover_reveal);
    body = provider;
    if local_count + catalog_count + spotify_count == 0 && !s.pending {
        body = body.child(crate::motion::reveal(
            label(
                language.tr(
                    "No matches in your files or catalog. Try fewer words or search a music provider.",
                    "No hay coincidencias en tus archivos o catálogo. Prueba menos palabras o busca en un proveedor.",
                ),
                13.,
                510.,
                MUTED,
            )
            .wrap().key("search-empty"),
            0., 4., 0.18,
        ));
    }

    let server_query = query.clone();
    body.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(10.)
            .padding(10.)
            .radius(12.)
            .fill(c(SIDE))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(4.)
                    .child(kicker(language.tr("YOUR SERVER", "TU SERVIDOR"), ACCENT))
                    .child(
                        label(
                            language.tr(
                                "Search your OpenSubsonic music source separately.",
                                "Busca también en tu biblioteca OpenSubsonic.",
                            ),
                            12.,
                            500.,
                            MUTED,
                        )
                        .truncate_fade(),
                    ),
            )
            .child(button(
                "search-on-server",
                language.tr("Search server", "Buscar en servidor"),
                false,
                move |s| s.find_catalog_on_server(&server_query),
            )),
    )
}

fn local_results(mut body: El, s: &State, language: Language, query: &str) -> (El, usize) {
    let mut section = group(language.tr("ON THIS DEVICE", "EN ESTE DISPOSITIVO"));
    let mut count = 0;
    if !query.is_empty() {
        for entry in s.library.entries() {
            let Some(name) = local_title(&entry.path) else {
                continue;
            };
            if !matches_terms(&name, query) {
                continue;
            }
            count += 1;
            if count > TRACK_LIMIT {
                break;
            }
            let path = entry.path.clone();
            let image = local_sleeve(s, &path, 35., ink(&name));
            section = section.child(result_row(
                image,
                name,
                format!(
                    "{} · {}",
                    entry.format(),
                    language.tr("Saved file", "Archivo guardado")
                ),
                button(
                    format!("local-search-{}", count - 1),
                    language.tr("Play", "Reproducir"),
                    true,
                    move |s| s.play_local(path.clone()),
                ),
            ));
        }
    }
    if count > TRACK_LIMIT {
        section = section.child(limit_note(language));
    }
    if count > 0 {
        body = body.child(section);
    }
    (body, count)
}

fn catalog_results(mut body: El, hits: &[&Recording], language: Language, query: &str) -> El {
    let mut artist_names = HashSet::new();
    let mut artists = Vec::new();
    let mut album_names = HashSet::new();
    let mut albums = Vec::new();
    for record in hits {
        if artists.len() < GROUP_LIMIT
            && matches_terms(&record.artist, query)
            && artist_names.insert(normalized(&record.artist))
        {
            artists.push(*record);
        }
        if albums.len() < GROUP_LIMIT
            && matches_terms(&record.album, query)
            && album_names.insert(normalized(&record.album))
        {
            albums.push(*record);
        }
        if artists.len() >= GROUP_LIMIT && albums.len() >= GROUP_LIMIT {
            break;
        }
    }

    for (items, tab, heading) in [
        (
            &artists,
            CatalogTab::Artists,
            language.tr("CATALOG ARTISTS", "ARTISTAS DEL CATÁLOGO"),
        ),
        (
            &albums,
            CatalogTab::Albums,
            language.tr("CATALOG ALBUMS", "ÁLBUMES DEL CATÁLOGO"),
        ),
    ] {
        if items.is_empty() {
            continue;
        }
        let mut section = group(heading);
        for (i, record) in items.iter().enumerate() {
            let (title, subtitle, key) = if tab == CatalogTab::Artists {
                (
                    record.artist.clone(),
                    language
                        .tr(
                            "All catalog recordings by this artist",
                            "Grabaciones de este artista en el catálogo",
                        )
                        .to_owned(),
                    format!("search-catalog-artist-{i}"),
                )
            } else {
                (
                    record.album.clone(),
                    record.artist.clone(),
                    format!("search-catalog-album-{i}"),
                )
            };
            let name = title.clone();
            section = section.child(result_row(
                record_art(record),
                title,
                subtitle,
                button(key, language.tr("Browse", "Ver más"), false, move |s| {
                    s.discovery.group(tab, name.clone());
                    s.navigate(Page::Catalog);
                }),
            ));
        }
        body = body.child(section);
    }

    let mut recordings = group(language.tr("CATALOG RECORDINGS", "GRABACIONES DEL CATÁLOGO"));
    for (i, record) in hits.iter().take(TRACK_LIMIT).enumerate() {
        let id = record.id.clone();
        recordings = recordings.child(result_row(
            record_art(record),
            record.title.clone(),
            format!("{} · {}", record.artist, record.album),
            button(
                format!("search-catalog-recording-{i}"),
                language.tr("Details", "Detalles"),
                false,
                move |s| {
                    s.choose_catalog(id.clone());
                    s.navigate(Page::Catalog);
                },
            ),
        ));
    }
    if hits.len() > TRACK_LIMIT {
        recordings = recordings.child(limit_note(language));
    }
    body.child(recordings)
}

fn spotify_results(mut body: El, s: &State, language: Language, hover_reveal: bool) -> (El, usize) {
    if s.account.is_none() {
        return (
            body.child(label(
                language.tr(
                    "Connect Spotify to include its search results.",
                    "Conecta Spotify para incluir sus resultados.",
                ),
                12.,
                500.,
                MUTED,
            )),
            0,
        );
    }
    if s.pending {
        return (
            body.child(label(
                language.tr("Searching Spotify…", "Buscando en Spotify…"),
                12.,
                500.,
                MUTED,
            )),
            0,
        );
    }
    if !s.searched || !current_provider_query(s.spotify_search_query.as_deref(), &s.query.text) {
        return (
            body.child(label(
                language.tr(
                    "Press Enter to include Spotify results.",
                    "Pulsa Intro para incluir los resultados de Spotify.",
                ),
                12.,
                500.,
                MUTED,
            )),
            0,
        );
    }

    let count = s.results.artists.len() + s.results.tracks.len() + s.results.albums.len();
    if let Some(uri) = s.spotify_artist_uri.as_ref() {
        let uri = uri.clone();
        let name: String = s.query.text.trim().chars().take(90).collect();
        body = body.child(
            group(language.tr("SPOTIFY ARTIST", "ARTISTA DE SPOTIFY")).child(result_row(
                artwork(35., ink(&name)),
                name,
                language.tr(
                    "Filtered to this artist",
                    "Búsqueda filtrada por este artista",
                ),
                button(
                    "search-spotify-artist-page",
                    language.tr("Open artist page", "Abrir página del artista"),
                    false,
                    move |s| s.open(uri.clone()),
                ),
            )),
        );
    } else if !s.results.artists.is_empty() {
        let mut section = group(language.tr("SPOTIFY ARTISTS", "ARTISTAS DE SPOTIFY"));
        for (i, artist) in s.results.artists.iter().take(GROUP_LIMIT).enumerate() {
            let name = artist.name.clone();
            let search_uri = artist.uri.clone();
            let web_uri = artist.uri.clone();
            section = section.child(result_row(
                artwork(35., ink(&artist.name)),
                artist.name.clone(),
                language.tr(
                    "Browse music by this artist",
                    "Explora música de este artista",
                ),
                row()
                    .center_y()
                    .gap(6.)
                    .child(button(
                        format!("search-spotify-artist-{i}"),
                        language.tr("View tracks", "Ver canciones"),
                        true,
                        move |s| s.search_spotify_artist(name.clone(), search_uri.clone()),
                    ))
                    .child(button(
                        format!("search-spotify-artist-web-{i}"),
                        "Spotify",
                        false,
                        move |s| s.open(web_uri.clone()),
                    )),
            ));
        }
        body = body.child(section);
    }
    if !s.results.tracks.is_empty() {
        use crate::row_actions as actions;
        let mut section = group(language.tr("SPOTIFY TRACKS", "CANCIONES DE SPOTIFY"));
        for (i, track) in s.results.tracks.iter().take(TRACK_LIMIT).enumerate() {
            let verb = if s.premium {
                language.tr("Play", "Reproducir")
            } else {
                language.tr("Open in Spotify", "Abrir en Spotify")
            };
            let glyph = if s.premium { "play" } else { "open" };
            let base = result_row(
                actions::sleeve(
                    artwork(44., ink(&track.album)),
                    44.,
                    format!("open-track-{i}"),
                    format!("{verb}: {}", track.name),
                    glyph,
                    true,
                    false,
                    hover_reveal,
                    move |s| s.play_selection(i),
                ),
                &track.name,
                format!("{} · {}", track.artists, track.album),
                el(),
            )
            .key(format!("search-track-row-{i}"))
            .radius(9.)
            .hover(c(HOVER));
            let mut items = vec![actions::item(
                format!("search-track-menu-play-{i}"),
                verb,
                glyph,
                true,
                move |s| s.play_selection(i),
            )];
            if s.premium {
                let uri = track.uri.clone();
                items.push(actions::item(
                    format!("search-track-menu-web-{i}"),
                    "Open in Spotify Web Player",
                    "open",
                    true,
                    move |s| s.open(uri.clone()),
                ));
            }
            section = section.child(actions::attach(
                s,
                format!("search-track-{i}-{}", track.uri),
                format!("search-track-actions-{i}"),
                &track.name,
                base,
                items,
            ));
        }
        if s.results.tracks.len() > TRACK_LIMIT {
            section = section.child(limit_note(language));
        }
        body = body.child(section);
    }
    if !s.results.albums.is_empty() {
        let mut section = group(language.tr("SPOTIFY ALBUMS", "ÁLBUMES DE SPOTIFY"));
        for (i, album) in s.results.albums.iter().take(GROUP_LIMIT).enumerate() {
            let uri = album.uri.clone();
            section = section.child(result_row(
                artwork(35., ink(&album.name)),
                album.name.clone(),
                album.artists.clone(),
                button(
                    format!("search-spotify-album-{i}"),
                    if s.premium {
                        language.tr("Play album", "Reproducir álbum")
                    } else {
                        language.tr("Open online", "Abrir en la web")
                    },
                    false,
                    move |s| s.play_context(uri.clone()),
                ),
            ));
        }
        body = body.child(section);
    }

    if count == 0 {
        body = body.child(label(
            language.tr("No matches on Spotify.", "No hay coincidencias en Spotify."),
            12.,
            500.,
            MUTED,
        ));
    }
    (body, count)
}

fn current_provider_query(received: Option<&str>, query: &str) -> bool {
    received.is_some_and(|seen| seen.trim().to_lowercase() == query.trim().to_lowercase())
}

fn group(heading: &'static str) -> El {
    col()
        .w_full()
        .gap(6.)
        .padding(10.)
        .radius(13.)
        .fill(c(SIDE))
        .border(1., c(LINE).alpha(0.65))
        .child(kicker(heading, ACCENT))
}

fn result_row(cover: El, title: impl Into<String>, subtitle: impl Into<String>, action: El) -> El {
    row()
        .w_full()
        .center_y()
        .gap(9.)
        .padding(4.)
        .child(cover)
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(3.)
                .child(label(title, 13., 690., PRIMARY).truncate_fade())
                .child(label(subtitle, 11., 500., MUTED).truncate_fade()),
        )
        .child(action)
}

fn limit_note(language: Language) -> El {
    label(
        language.tr(
            "Showing the top matches. Add a title or artist to narrow it down.",
            "Se muestran las mejores coincidencias. Añade un título o artista para afinar.",
        ),
        11.,
        510.,
        MUTED,
    )
    .wrap()
}

fn record_art(record: &Recording) -> El {
    artwork(
        35.,
        record
            .cover
            .as_ref()
            .map_or_else(|| ink(&record.album), |cover| cover.palette),
    )
}

fn local_title(path: &Path) -> Option<String> {
    let title = path.file_stem()?.to_string_lossy().into_owned();
    (!title.trim().is_empty()).then_some(title)
}

fn matches_terms(title: &str, normalized_query: &str) -> bool {
    !normalized_query.is_empty() && {
        let value = normalized(title);
        normalized_query
            .split_whitespace()
            .all(|term| value.contains(term))
    }
}

fn normalized(text: &str) -> String {
    text.chars()
        .take(2048)
        .flat_map(char::to_lowercase)
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_all_terms_case_insensitively() {
        assert!(matches_terms(
            "Björk — All Is Full of Love",
            &normalized("FULL BjÖrk")
        ));
        assert!(matches_terms(
            "Hurry_up—We're Dreaming",
            &normalized("dream hurry")
        ));
        assert!(!matches_terms("Blue Hour", &normalized("blue missing")));
        assert!(!matches_terms("Blue Hour", &normalized("...")));
    }

    #[test]
    fn spotify_results_belong_only_to_the_submitted_query() {
        assert!(current_provider_query(Some("  Björk "), "BJÖRK"));
        assert!(!current_provider_query(Some("A B"), "A-B"));
        assert!(!current_provider_query(Some("previous"), "current"));
        assert!(!current_provider_query(None, "current"));
    }

    #[test]
    fn remembered_paths_only_use_basename_for_search_and_display() {
        let title = local_title(Path::new("/home/Pat/Private/Bright Star.flac")).unwrap();
        assert_eq!(title, "Bright Star");
        assert!(!matches_terms(&title, &normalized("private")));
        assert!(matches_terms(&title, &normalized("star")));
        assert!(local_title(Path::new("/")).is_none());
    }
}

use crate::{
    catalog::{Match, Recording},
    discovery::{CatalogTab as Tab, recording_link_key},
    listening::Candidate,
    state::State,
    view::{
        ACCENT, BG, CARD, HOVER, LINE, MUTED, PRIMARY, SIDE, artwork, badge, button, c, display,
        feedback, ink, kicker, label,
    },
};
use crate::{row_actions as actions, view::local_sleeve};
use rune::{El, TextEdit, TextStyle, col, el, row, text_input};
use std::collections::BTreeMap;

pub fn catalog(s: &State, compact: bool, phone: bool) -> El {
    let d = &s.discovery;
    let name = if d.catalog.name().is_empty() {
        "Untitled catalog"
    } else {
        d.catalog.name()
    };
    let mut content = col()
        .key("catalog-body")
        .w_full()
        .gap(14.)
        .child(if phone {
            col().w_full().gap(5.)
                .child(display("Catalog", 32.))
                .child(label("Artists, albums, and track credits. Audio stays at the source.", 13., 530., MUTED).wrap())
        } else {
            row()
                .w_full()
                .center_y()
                .gap(18.)
                .padding(18.)
                .radius(14.)
                .fill(c(0x302338))
                .linear_gradient(
                    2.2,
                    [(0., c(0x422646)), (0.65, c(0x302338)), (1., c(0x242631))],
                )
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(5.)
                        .child(kicker("THE OPEN INDEX", ACCENT))
                        .child(
                            display("Explore the catalog.", if compact { 30. } else { 43. })
                                .max_lines(2),
                        )
                        .child(
                            label(
                                "Recordings, people, and releases. Audio stays at the source.",
                                13.,
                                510.,
                                0xf0dfec,
                            )
                            .max_lines(2),
                        ),
                )
                .child(artwork(if compact { 65. } else { 93. }, 1))
        });
    let catalog_tabs = [
        ("catalog-recordings", "Recordings", Tab::Recordings),
        ("catalog-albums", "Albums", Tab::Albums),
        ("catalog-artists", "Artists", Tab::Artists),
        ("catalog-listening", "For you", Tab::Listening),
        ("catalog-sharing", "Share list", Tab::Share),
    ];
    let mut tabs = col().w_full().gap(4.);
    for group in catalog_tabs.chunks(if phone { 3 } else { 5 }) {
        let mut line = row().w_full().center_y().gap(5.);
        for &(key, title, tab) in group {
            let item = catalog_tab(key, title, tab, d.tab);
            line = line.child(if phone { item.h(44.) } else { item });
        }
        tabs = tabs.child(line);
    }
    content = content.child(tabs);
    if !d.notice.is_empty() {
        content = content.child(label(&d.notice, 12., 600., ACCENT).wrap());
    }
    if let Some(err) = d.listens.save_error()
        && d.tab == Tab::Listening
    {
        content = content.child(label(err, 12., 580., 0xffc0b8).wrap());
    }
    match d.tab {
        Tab::Listening => content.child(listening(s)),
        Tab::Share => content.child(sharing(s)),
        _ => {
            content = content
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.)
                        .child(
                            field(
                                "catalog-query",
                                if phone { "Search the catalog" } else { "Search recordings, people, albums, or recording IDs" },
                                &d.query,
                                |s| &mut s.discovery.query,
                            )
                            .grow(1.)
                            .min_w(0.),
                        )
                        .child(button("catalog-file-options", "Catalog file", false, |s| {
                            s.discovery.show_catalog_file = !s.discovery.show_catalog_file;
                        })),
                )
                .child(
                    (if phone { col().gap(3.) } else { row().center_y().gap(9.) })
                        .w_full()
                        .child(kicker(
                            if d.catalog.is_illustrative() {
                                "ILLUSTRATIVE SAMPLE"
                            } else {
                                "METADATA ONLY"
                            },
                            ACCENT,
                        ))
                        .child(
                            label(
                                format!("{name}  ·  {} records", d.catalog.entries().len()),
                                12.,
                                560.,
                                MUTED,
                            )
                            .wrap(),
                        ),
                );
            if d.show_catalog_file {
                content = content.child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(7.)
                        .child(
                            field(
                                "catalog-load-path",
                                "Path to a catalog JSON file",
                                &d.import_path,
                                |s| &mut s.discovery.import_path,
                            )
                            .grow(1.)
                            .min_w(0.),
                        )
                        .child(button("catalog-load", "Load JSON", true, |s| {
                            s.discovery.import_catalog()
                        }))
                        .child(button("catalog-restore", "Restore sample", false, |s| {
                            s.discovery.use_bundled()
                        })),
                );
            }
            if d.tab == Tab::Albums || d.tab == Tab::Artists {
                return content.child(groups(s, compact));
            }
            if let Some(id) = &d.selected
                && let Some(rec) = d.catalog.get(id)
            {
                content = content.child(record_detail(s, rec));
            } else {
                let notice = match s.current_catalog_match() {
                    Match::Exact(rec) => {
                        Some((rec.id.clone(), format!("Linked recording: {}", rec.title)))
                    }
                    Match::Suggested(rec) => Some((
                        rec.id.clone(),
                        format!("Possible match: {}. Confirm before linking.", rec.title),
                    )),
                    _ => None,
                };
                if let Some((id, notice)) = notice {
                    content = content.child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(7.)
                            .child(
                                label(notice, 12., 560., MUTED)
                                    .grow(1.)
                                    .min_w(0.)
                                    .truncate_fade(),
                            )
                            .child(button(
                                "catalog-review-match",
                                "Review match",
                                false,
                                move |s| s.choose_catalog(id.clone()),
                            )),
                    );
                }
            }
            if let Some((_, group)) = &d.group {
                content = content.child(group_header(s, group));
                if d.group.as_ref().is_some_and(|(t, _)| *t == Tab::Albums) && d.selected.is_none()
                {
                    return content.child(album_tracklist(s));
                }
                if d.group.as_ref().is_some_and(|(t, _)| *t == Tab::Artists) {
                    content = content
                        .child(discography(s, group))
                        .child(kicker("RECORDINGS", MUTED));
                }
            }
            content.child(recordings(s, compact))
        }
    }
}

fn catalog_tab(key: &'static str, title: &'static str, tab: Tab, active: Tab) -> El {
    button(key, title, tab == active, move |s| s.discovery.tab(tab))
}

fn field(
    key: &'static str,
    hint: &'static str,
    value: &TextEdit,
    write: fn(&mut State) -> &mut TextEdit,
) -> El {
    text_input(value, TextStyle::new(13., 520.))
        .key(key)
        .label(hint)
        .placeholder(hint, c(MUTED))
        .single_line()
        .h(37.)
        .px(10.)
        .py(8.)
        .radius(8.)
        .fill(c(CARD))
        .color(c(PRIMARY))
        .focus_ring(2., 1., c(ACCENT))
        .border(1., c(LINE))
        .on_edit(write)
}

fn sleeve(s: &State, r: &Recording, size: f32) -> El {
    let palette = r
        .cover
        .as_ref()
        .map_or_else(|| ink(&r.album), |cover| cover.palette);
    s.discovery.linked_path(&r.id).map_or_else(
        || artwork(size, palette),
        |path| local_sleeve(s, path, size, palette),
    )
}

fn group_header(s: &State, name: &str) -> El {
    let is_album = s
        .discovery
        .group
        .as_ref()
        .is_some_and(|(tab, _)| *tab == Tab::Albums);
    let entries = s.discovery.entries();
    let Some(first) = entries.first() else {
        return el();
    };
    let subtitle = if is_album {
        let shared_date = first.release_date.as_deref().filter(|d| {
            entries
                .iter()
                .all(|e| e.release_date.as_deref() == Some(*d))
        });
        let artist = if entries.iter().all(|e| e.artist == first.artist) {
            first.artist.as_str()
        } else {
            "Various artists"
        };
        match shared_date {
            Some(date) => format!("{artist}  ·  {date}  ·  {} tracks", entries.len()),
            None => format!("{artist}  ·  {} tracks", entries.len()),
        }
    } else {
        let albums = entries
            .iter()
            .map(|r| r.album.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        format!("{} releases  ·  {} recordings", albums.len(), entries.len())
    };
    let edition = first
        .edition
        .as_deref()
        .filter(|e| is_album && entries.iter().all(|r| r.edition.as_deref() == Some(*e)));
    let subtitle = edition.map_or(subtitle.clone(), |e| format!("{subtitle}  ·  {e}"));
    row()
        .w_full()
        .center_y()
        .gap(12.)
        .padding(11.)
        .radius(12.)
        .fill(c(SIDE))
        .child(sleeve(s, first, 65.))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(3.)
                .child(kicker(if is_album { "ALBUM" } else { "ARTIST" }, ACCENT))
                .child(display(name, 27.).max_lines(2))
                .child(label(subtitle, 12., 560., MUTED).wrap()),
        )
        .child(button("catalog-clear-group", "Back", false, move |s| {
            s.discovery
                .tab(if is_album { Tab::Albums } else { Tab::Artists })
        }))
}

fn discography(s: &State, artist: &str) -> El {
    let mut by_album: BTreeMap<&str, Vec<&Recording>> = BTreeMap::new();
    for r in s.discovery.entries() {
        by_album.entry(&r.album).or_default().push(r);
    }
    let mut panel = col().w_full().gap(6.).child(kicker("DISCOGRAPHY", MUTED));
    for (i, (album, tracks)) in by_album.into_iter().take(48).enumerate() {
        let r = tracks[0];
        let artist = artist.to_owned();
        let album = album.to_owned();
        let date = r
            .release_date
            .as_deref()
            .filter(|d| tracks.iter().all(|e| e.release_date.as_deref() == Some(*d)));
        let detail = match date {
            Some(date) => format!("{date} · {} tracks", tracks.len()),
            None => format!("{} tracks", tracks.len()),
        };
        panel = panel.child(feedback(
            row()
                .w_full()
                .center_y()
                .radius(9.)
                .padding(8.)
                .gap(9.)
                .key(format!("catalog-discography-{i}"))
                .role("button")
                .label(&album)
                .focusable(true)
                .fill(c(SIDE))
                .hover(c(HOVER))
                .child(sleeve(s, r, 38.))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .child(label(&album, 14., 690., PRIMARY).truncate_fade())
                        .child(label(detail, 11., 510., MUTED).truncate_fade()),
                )
                .child(label("Tracklist", 11., 580., ACCENT))
                .on_press(move |s: &mut State| {
                    s.discovery
                        .group_artist_album(artist.clone(), album.clone())
                }),
        ));
    }
    panel
}

fn recording_actions(r: &Recording, linked: bool) -> Vec<El> {
    let id = r.id.clone();
    let share = id.clone();
    let name = r.title.clone();
    let mut items = vec![actions::item(
        "catalog-menu-details",
        "Recording details",
        "details",
        true,
        move |s| s.choose_catalog(id.clone()),
    )];
    if linked {
        let id = r.id.clone();
        items.push(actions::item(
            "catalog-menu-play",
            "Play linked file",
            "play",
            true,
            move |s| s.play_catalog_link(&id),
        ));
    }
    items.push(actions::item(
        "catalog-menu-server",
        "Find on my server",
        "details",
        true,
        move |s| s.find_catalog_on_server(&name),
    ));
    items.push(actions::item(
        "catalog-menu-share",
        "Add to share list",
        "add",
        true,
        move |s| s.discovery.add_share(&share),
    ));
    items
}

fn album_tracklist(s: &State) -> El {
    let mut entries = s.discovery.entries();
    if let Some(first) = entries.first()
        && entries
            .iter()
            .all(|r| r.edition == first.edition && r.release_date == first.release_date)
    {
        entries.sort_by_key(|r| r.track_position.unwrap_or(u16::MAX));
    }
    let mut list = col().w_full().gap(4.).child(kicker("TRACKLIST", MUTED));
    for r in entries.iter().take(48) {
        let id = r.id.clone();
        let details = id.clone();
        let local = id.clone();
        let linked = s.discovery.linked_path(&id).is_some();
        let number = r.track_position.map_or("·".into(), |n| n.to_string());
        let base = row()
            .key(format!("catalog-album-row-{id}"))
            .w_full()
            .center_y()
            .gap(8.)
            .padding(6.)
            .radius(8.)
            .fill(c(SIDE))
            .hover(c(HOVER))
            .child(label(number, 11., 600., MUTED).w(23.))
            .child(
                col()
                    .key(format!("catalog-record-{id}"))
                    .role("button")
                    .label(format!("Details for {} by {}", r.title, r.artist))
                    .focusable(true)
                    .grow(1.)
                    .min_w(0.)
                    .child(label(&r.title, 14., 680., PRIMARY).truncate_fade())
                    .child(label(&r.artist, 11., 520., MUTED).truncate_fade())
                    .on_press(move |s: &mut State| s.choose_catalog(details.clone())),
            )
            .child(if linked {
                actions::icon(
                    format!("catalog-play-{id}"),
                    format!("Play linked file: {}", r.title),
                    "play",
                    true,
                    false,
                    move |s| s.play_catalog_link(&local),
                )
            } else {
                el()
            });
        list = list.child(actions::attach(
            s,
            format!("catalog-{id}"),
            format!("catalog-actions-{id}"),
            &r.title,
            base,
            recording_actions(r, linked),
        ));
    }
    if entries.len() > 48 {
        list = list.child(label(
            "Showing the first 48 tracks. Search to narrow the list.",
            11.,
            500.,
            MUTED,
        ));
    }
    list
}

fn recordings(s: &State, compact: bool) -> El {
    let entries = s.discovery.entries();
    if entries.is_empty() {
        return label(
            "No matching metadata. Try a different name or load another catalog.",
            13.,
            550.,
            MUTED,
        )
        .wrap();
    }
    let columns = if compact { 1 } else { 3 };
    let mut shelf = col().w_full().gap(8.);
    for chunk in entries.iter().take(48).collect::<Vec<_>>().chunks(columns) {
        let mut group = row().w_full().gap(8.);
        for r in chunk {
            let id = r.id.clone();
            let linked = s.discovery.linked_path(&id).is_some();
            let details = id.clone();
            let base = feedback(
                row()
                    .key(format!("catalog-record-{id}"))
                    .role("button")
                    .label(format!("{} by {}", r.title, r.artist))
                    .focusable(true)
                    .grow(1.)
                    .min_w(0.)
                    .center_y()
                    .gap(10.)
                    .padding(9.)
                    .radius(10.)
                    .fill(c(SIDE))
                    .hover(c(HOVER))
                    .child(sleeve(s, r, if compact { 55. } else { 65. }))
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .gap(2.)
                            .child(label(&r.title, 14., 700., PRIMARY).truncate_fade())
                            .child(label(&r.artist, 12., 550., MUTED).truncate_fade())
                            .child(
                                label(
                                    if linked {
                                        "Linked on this device"
                                    } else {
                                        r.kind.label()
                                    },
                                    10.,
                                    600.,
                                    ACCENT,
                                )
                                .truncate_fade(),
                            ),
                    )
                    .on_press(move |s: &mut State| s.choose_catalog(details.clone())),
            );
            group = group.child(col().grow(1.).min_w(0.).child(actions::attach(
                s,
                format!("catalog-{id}"),
                format!("catalog-actions-{id}"),
                &r.title,
                base,
                recording_actions(r, linked),
            )));
        }
        for _ in chunk.len()..columns {
            group = group.child(el().grow(1.).min_w(0.));
        }
        shelf = shelf.child(group);
    }
    if entries.len() > 48 {
        shelf = shelf.child(label(
            "Showing the first 48 matches. Search to narrow the catalog.",
            11.,
            500.,
            MUTED,
        ));
    }
    shelf
}

fn groups(s: &State, compact: bool) -> El {
    let tab = s.discovery.tab;
    let mut groups: BTreeMap<&str, (&Recording, usize)> = BTreeMap::new();
    for r in s.discovery.entries() {
        let name = if tab == Tab::Albums {
            &r.album
        } else {
            &r.artist
        };
        groups
            .entry(name)
            .and_modify(|(_, n)| *n += 1)
            .or_insert((r, 1));
    }
    if groups.is_empty() {
        return label("Nothing matches this search.", 13., 530., MUTED);
    }
    let columns = if compact { 2 } else { 3 };
    let rows = groups.iter().take(48).collect::<Vec<_>>();
    let mut result = col().w_full().gap(10.);
    for (y, chunk) in rows.chunks(columns).enumerate() {
        let mut shelf = row().w_full().gap(9.);
        for (x, (name, (r, count))) in chunk.iter().enumerate() {
            let value = name.to_string();
            shelf = shelf.child(feedback(
                col()
                    .key(format!("catalog-group-{}-{}", y, x))
                    .role("button")
                    .label(value.clone())
                    .focusable(true)
                    .grow(1.)
                    .min_w(0.)
                    .gap(7.)
                    .padding(10.)
                    .radius(10.)
                    .fill(c(SIDE))
                    .hover(c(HOVER))
                    .child(sleeve(s, r, if compact { 108. } else { 126. }))
                    .child(label(value.clone(), 15., 700., PRIMARY).truncate_fade())
                    .child(label(
                        format!("{count} recording{}", if *count == 1 { "" } else { "s" }),
                        11.,
                        550.,
                        MUTED,
                    ))
                    .on_press(move |s: &mut State| s.discovery.group(tab, value.clone())),
            ));
        }
        for _ in chunk.len()..columns {
            shelf = shelf.child(el().grow(1.).min_w(0.));
        }
        result = result.child(shelf);
    }
    result
}

fn record_detail(s: &State, r: &Recording) -> El {
    let id = r.id.clone();
    let linked = s.discovery.linked_path(&id).is_some();
    let candidate = s.local_audio.snapshot().path.is_some() && s.server_track_label.is_none();
    let mut actions = row().gap(7.).center_y();
    if linked {
        let play = id.clone();
        let unlink = id.clone();
        actions = actions
            .child(button(
                "catalog-play-linked",
                "Play local file",
                true,
                move |s| s.play_catalog_link(&play),
            ))
            .child(button("catalog-unlink", "Unlink", false, move |s| {
                s.discovery.notice = match s.discovery.unlink(&unlink) {
                    Ok(_) => "Link removed. The original file is unchanged.".into(),
                    Err(err) => err,
                };
            }));
    } else if candidate {
        let link = id.clone();
        actions = actions.child(button(
            "catalog-link-current",
            "Link current file",
            true,
            move |s| s.link_current_to_catalog(&link),
        ));
    }
    let title = r.title.clone();
    actions = actions.child(button(
        "catalog-find-server",
        "Find on my server",
        false,
        move |s| s.find_catalog_on_server(&title),
    ));
    let add = id.clone();
    actions = actions.child(button(
        "catalog-share-add",
        "Add to share list",
        false,
        move |s| s.discovery.add_share(&add),
    ));
    let mut meta = col()
        .w_full()
        .gap(5.)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.)
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(4.)
                        .child(display(&r.title, 28.).max_lines(2))
                        .child(
                            label(format!("{}  ·  {}", r.artist, r.album), 13., 600., PRIMARY)
                                .max_lines(2),
                        ),
                )
                .child(button("catalog-detail-close", "Close", false, |s| {
                    s.discovery.selected = None
                })),
        )
        .child(
            label(
                format!(
                    "Metadata contributed by {} · {}",
                    r.contributor,
                    r.kind.label()
                ),
                12.,
                550.,
                MUTED,
            )
            .wrap(),
        );
    if let Some(date) = &r.release_date {
        meta = meta.child(label(format!("Released {date}"), 11., 530., MUTED).wrap());
    }
    if let Some(edition) = &r.edition {
        meta = meta.child(label(edition, 11., 530., MUTED).wrap());
    }
    if !r.credits.is_empty() {
        meta = meta.child(
            label(
                r.credits
                    .iter()
                    .map(|credit| format!("{}: {}", credit.role, credit.name))
                    .collect::<Vec<_>>()
                    .join("  ·  "),
                11.,
                540.,
                MUTED,
            )
            .wrap(),
        );
    }
    col().w_full().padding(13.).gap(8.).radius(12.).fill(c(SIDE)).border(1., c(LINE))
        .child(row().w_full().gap(13.).center_y().child(sleeve(s, r, 83.)).child(meta.grow(1.).min_w(0.)))
        .child(actions)
        .child(label(if linked { "The source link is private to this device." } else {
            "This catalog record contains credits and an illustrated sleeve, not playable audio."
        }, 11., 500., MUTED).wrap())
}

fn listening(s: &State) -> El {
    let d = &s.discovery;
    let mut page = col().w_full().gap(12.)
        .child(row().w_full().center_y().gap(8.)
            .child(display("Most played", 27.).grow(1.))
            .child(button("listening-toggle", if d.tracking { "Pause tracking" } else { "Track plays on this device" }, !d.tracking, |s| s.discovery.toggle_tracking())))
        .child(label("Counts qualified listens for your local and self-hosted files. No Spotify history or uploads.", 12., 560., MUTED).wrap());
    if s.demo {
        page = page.child(kicker("SAMPLE LISTENING HISTORY", ACCENT));
    }
    let stats = d.listens.most_played();
    if stats.is_empty() {
        page = page.child(
            label(
                "No plays counted yet. Try listening to one of your files.",
                13.,
                550.,
                MUTED,
            )
            .wrap(),
        );
    }
    for (i, play) in stats.iter().take(10).enumerate() {
        let r = d.recording_for_link_key(&play.key);
        let art = r.map_or_else(|| artwork(38., ink(&play.title)), |r| sleeve(s, r, 38.));
        let mut item = row()
            .key(format!("most-played-{i}"))
            .w_full()
            .padding(8.)
            .gap(9.)
            .center_y()
            .radius(8.)
            .fill(c(SIDE))
            .child(label(format!("{:02}", i + 1), 11., 590., MUTED).w(26.))
            .child(art)
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(2.)
                    .child(label(&play.title, 13., 690., PRIMARY).truncate_fade())
                    .child(label(&play.artist, 11., 540., MUTED).truncate_fade()),
            )
            .child(label(
                format!(
                    "{} play{}",
                    play.plays,
                    if play.plays == 1 { "" } else { "s" }
                ),
                11.,
                610.,
                ACCENT,
            ));
        if let Some(r) = r {
            let id = r.id.clone();
            item = item.child(button(
                format!("insight-view-{i}"),
                "View",
                false,
                move |s| s.choose_catalog(id.clone()),
            ));
        }
        page = page.child(item);
    }
    let candidate_keys = d
        .catalog
        .entries()
        .iter()
        .map(|r| (recording_link_key(r), r))
        .collect::<Vec<_>>();
    let candidates = candidate_keys
        .iter()
        .map(|(key, r)| Candidate {
            key,
            title: &r.title,
            artist: &r.artist,
            album: &r.album,
        })
        .collect::<Vec<_>>();
    page = page.child(display("Try next", 25.));
    for (i, rec) in d.listens.recommend(&candidates, 5).into_iter().enumerate() {
        let Some(recording) = d.recording_for_link_key(&rec.key) else {
            continue;
        };
        let id = recording.id.clone();
        let tile = sleeve(s, recording, 42.);
        page = page.child(
            row()
                .w_full()
                .center_y()
                .gap(9.)
                .padding(8.)
                .radius(8.)
                .fill(c(BG))
                .child(tile)
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(2.)
                        .child(
                            label(
                                format!("{} · {}", rec.title, rec.artist),
                                13.,
                                680.,
                                PRIMARY,
                            )
                            .truncate_fade(),
                        )
                        .child(label(rec.reason, 11., 540., MUTED).wrap()),
                )
                .child(button(
                    format!("recommendation-{i}"),
                    "View",
                    false,
                    move |s| s.choose_catalog(id.clone()),
                )),
        );
    }
    if !stats.is_empty() {
        page = page.child(
            row()
                .gap(7.)
                .child(button(
                    "listening-clear",
                    if d.confirm_clear {
                        "Confirm clear local history"
                    } else {
                        "Clear local history"
                    },
                    false,
                    |s| s.discovery.clear_history(),
                ))
                .child(if d.confirm_clear {
                    button("listening-cancel-clear", "Cancel", false, |s| {
                        s.discovery.confirm_clear = false
                    })
                } else {
                    el()
                }),
        );
    }
    page
}

fn sharing(s: &State) -> El {
    let d = &s.discovery;
    let mut page = col().w_full().gap(12.)
        .child(row().w_full().center_y().gap(9.)
            .child(display("Pass the playlist.", 27.).grow(1.))
            .child(row().child(badge("REFERENCES ONLY", ACCENT))))
        .child(label("Build a share list from catalog entries. Send the JSON to friends or a group you already use. They bring their own playback sources.", 13., 535., MUTED).wrap())
        .child(row().w_full().gap(8.)
            .child(field("share-title", "Playlist title", &d.playlist_title, |s| &mut s.discovery.playlist_title).grow(1.).min_w(0.))
            .child(field("share-group", "Group label (optional)", &d.playlist_group, |s| &mut s.discovery.playlist_group).grow(1.).min_w(0.)))
        .child(row().w_full().center_y().gap(7.)
            .child(field("share-path", "Path to a playlist .json file", &d.playlist_path, |s| &mut s.discovery.playlist_path).grow(1.).min_w(0.))
            .child(button("share-import", "Open JSON", false, |s| s.discovery.import_share()))
            .child(button("share-export", "Save JSON", true, |s| s.discovery.export_share())))
        .child(label("Opening a file replaces the draft, not your files. Saving never overwrites an existing file.", 11., 530., MUTED).wrap());
    if d.playlist.entries().is_empty() {
        page = page.child(
            label(
                "No recordings here yet. Open a catalog record and choose Add to share list.",
                13.,
                550.,
                MUTED,
            )
            .wrap(),
        );
    }
    for (i, item) in d.playlist.entries().iter().enumerate() {
        let match_ = if item.mbid.is_some() || item.isrc.is_some() {
            match d
                .catalog
                .resolve(None, item.mbid.as_deref(), item.isrc.as_deref(), "", "")
            {
                Match::Exact(recording) => Some(recording),
                _ => None,
            }
        } else {
            d.catalog.get(&item.id).filter(|r| {
                item.title
                    .as_ref()
                    .is_none_or(|title| title.eq_ignore_ascii_case(&r.title))
                    && item
                        .artist
                        .as_ref()
                        .is_none_or(|artist| artist.eq_ignore_ascii_case(&r.artist))
            })
        };
        let remove = item.id.clone();
        let title = match_
            .map(|r| r.title.as_str())
            .or(item.title.as_deref())
            .unwrap_or(&item.id);
        let art = match_.map_or_else(|| artwork(40., ink(&item.id)), |r| sleeve(s, r, 40.));
        let mut r = row()
            .w_full()
            .gap(8.)
            .padding(8.)
            .radius(8.)
            .center_y()
            .fill(c(SIDE))
            .child(art)
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(2.)
                    .child(label(title, 13., 680., PRIMARY).truncate_fade())
                    .child(
                        label(
                            match_.map_or("No matching record in this catalog", |r| {
                                r.artist.as_str()
                            }),
                            11.,
                            530.,
                            MUTED,
                        )
                        .truncate_fade(),
                    ),
            );
        if let Some(matched) = match_ {
            let id = matched.id.clone();
            r = r.child(button(
                format!("shared-view-{i}"),
                "View",
                false,
                move |s| s.choose_catalog(id.clone()),
            ));
        }
        r = r.child(button(
            format!("share-remove-{i}"),
            "Remove",
            false,
            move |s| {
                s.discovery.playlist.remove(&remove);
            },
        ));
        page = page.child(r);
    }
    page
}

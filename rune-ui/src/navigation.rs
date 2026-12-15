//! Shared navigation with a docked desktop library and a compact-window drawer.
use crate::motion;
use crate::{
    backend::Cmd,
    state::{Page, State},
    view::{ACCENT, BG, CARD, LINE, MUTED, PRIMARY, artwork, c, feedback, label, reveal},
};
use rune::{
    Anim, Color, El, ScrollSpec, Shape, TextStyle, Transition, col, el, row, text_input,
};

#[derive(Clone, Copy)]
enum Icon {
    Home,
    Library,
    Explore,
    Catalog,
    Search,
    Profile,
    Settings,
    Local,
    Sources,
    Queue,
    Liked,
    Refresh,
    Keys,
    Close,
}

fn icon(icon: Icon, color: u32) -> El {
    let paths: &[&[[f32; 2]]] = match icon {
        Icon::Home => &[
            &[[2., 8.], [9., 2.], [16., 8.]],
            &[[4., 7.], [4., 15.], [14., 15.], [14., 7.]],
            &[[7.5, 15.], [7.5, 11.], [10.5, 11.], [10.5, 15.]],
        ],
        Icon::Library => &[
            &[[2.5, 3.], [2.5, 15.]],
            &[[6., 3.], [6., 15.]],
            &[[9.5, 3.], [9.5, 15.]],
            &[[12., 3.5], [16., 14.5]],
        ],
        Icon::Catalog => &[
            &[[4., 3.], [15., 3.], [15., 15.], [4., 15.], [2.8, 13.8], [2.8, 4.2], [4., 3.]],
            &[[6., 3.], [6., 15.]],
            &[[9., 7.], [12.5, 7.]],
            &[[9., 10.], [12.5, 10.]],
        ],
        Icon::Explore => &[
            &[
                [9., 2.],
                [5.4, 3.],
                [3., 5.4],
                [2., 9.],
                [3., 12.6],
                [5.4, 15.],
                [9., 16.],
                [12.6, 15.],
                [15., 12.6],
                [16., 9.],
                [15., 5.4],
                [12.6, 3.],
                [9., 2.],
            ],
            &[
                [11.9, 6.1],
                [10.6, 10.5],
                [6.1, 11.9],
                [7.5, 7.5],
                [11.9, 6.1],
            ],
        ],
        Icon::Search => &[
            &[
                [7.7, 2.5],
                [4.2, 3.9],
                [2.6, 7.6],
                [4.2, 11.2],
                [7.7, 12.6],
                [11.2, 11.1],
                [12.6, 7.6],
                [11.1, 3.8],
                [7.7, 2.5],
            ],
            &[[11.3, 11.3], [16., 16.]],
        ],
        Icon::Profile => &[
            &[
                [9., 2.4],
                [6.5, 3.5],
                [5.7, 5.8],
                [6.6, 8.],
                [9., 9.],
                [11.4, 8.],
                [12.3, 5.8],
                [11.5, 3.5],
                [9., 2.4],
            ],
            &[
                [3.3, 15.3],
                [4., 13.1],
                [6.2, 11.6],
                [11.8, 11.6],
                [14., 13.1],
                [14.7, 15.3],
            ],
        ],
        Icon::Settings => &[
            &[[3., 4.5], [6., 4.5]],
            &[[9., 4.5], [15., 4.5]],
            &[[3., 9.], [10., 9.]],
            &[[13., 9.], [15., 9.]],
            &[[3., 13.5], [5., 13.5]],
            &[[8., 13.5], [15., 13.5]],
            &[[7.5, 2.8], [7.5, 6.2]],
            &[[11.5, 7.3], [11.5, 10.7]],
            &[[6.5, 11.8], [6.5, 15.2]],
        ],
        Icon::Local => &[&[
            [2.5, 5.5],
            [7., 5.5],
            [9., 7.5],
            [15.5, 7.5],
            [15.5, 14.5],
            [2.5, 14.5],
            [2.5, 5.5],
        ]],
        Icon::Sources => &[
            &[[3., 3.5], [15., 3.5], [15., 7.5], [3., 7.5], [3., 3.5]],
            &[[3., 10.5], [15., 10.5], [15., 14.5], [3., 14.5], [3., 10.5]],
            &[[6., 5.5], [7., 5.5]],
            &[[6., 12.5], [7., 12.5]],
        ],
        Icon::Queue => &[
            &[[3., 4.5], [15., 4.5]],
            &[[3., 9.], [15., 9.]],
            &[[3., 13.5], [11., 13.5]],
        ],
        Icon::Liked => &[&[
            [9., 15.],
            [3., 9.],
            [2.5, 6.],
            [4., 4.],
            [6., 3.8],
            [9., 6.],
            [12., 3.8],
            [14., 4.],
            [15.5, 6.],
            [15., 9.],
            [9., 15.],
        ]],
        Icon::Refresh => &[
            &[
                [14.8, 7.2],
                [13.3, 4.5],
                [9.8, 2.9],
                [6., 3.7],
                [3.4, 6.4],
                [2.9, 9.9],
                [4.5, 13.1],
                [7.7, 15.],
                [11.4, 14.5],
                [14.5, 11.8],
            ],
            &[[15., 3.6], [15., 7.6], [11., 7.6]],
        ],
        Icon::Keys => &[
            &[[2., 5.], [16., 5.], [16., 13.], [2., 13.], [2., 5.]],
            &[[5., 8.], [6., 8.]],
            &[[8.5, 8.], [9.5, 8.]],
            &[[12., 8.], [13., 8.]],
            &[[6., 10.5], [12., 10.5]],
        ],
        Icon::Close => &[&[[4.5, 4.5], [13.5, 13.5]], &[[13.5, 4.5], [4.5, 13.5]]],
    };
    el().size(18., 18.)
        .shape(paths.iter().fold(Shape::new(), |shape, path| {
            shape.stroke(path.to_vec(), 1.55, c(color))
        }))
}

fn destination(
    key: &'static str,
    title: &'static str,
    mark: Icon,
    active: bool,
    show_text: bool,
    handler: impl Fn(&mut State, &mut rune::Tx) + 'static,
) -> El {
    let fg = if active { 0xf6f5f2 } else { 0xcac6c4 };
    let mut btn = row()
        .key(key)
        .role("button")
        .label(title)
        .help(title)
        .focusable(true)
        .h(37.)
        .min_w(36.)
        .px(if show_text { 11. } else { 8. })
        .radius(8.)
        .gap(6.)
        .center_y()
        .center()
        .fill(if active {
            c(0x312e2c)
        } else {
            Color::TRANSPARENT
        })
        .hover(c(0x393533))
        .child(icon(mark, fg));
    if show_text {
        btn = btn.child(label(title, 12., 630., fg));
    }
    feedback(btn.on_press(handler))
}

fn link(
    key: &'static str,
    title: &'static str,
    mark: Icon,
    page: Page,
    s: &State,
    show_text: bool,
) -> El {
    destination(key, title, mark, s.page == page, show_text, move |s, _| {
        s.navigate(page)
    })
}

pub const PHONE_MAX_WIDTH: f32 = 560.;
pub const PHONE_TABS_HEIGHT: f32 = 57.;

pub const LIBRARY_DOCK_MIN_WIDTH: f32 = 1040.;
pub const LIBRARY_DOCK_GAP: f32 = 14.;

pub fn dock_width(s: &State) -> f32 {
    if s.library_rail_expanded { 352. } else { 278. }
}

pub fn toggle_library(s: &mut State, tx: &mut rune::Tx, docked: bool) {
    if docked {
        s.library_drawer_open = false;
        s.preferences.library_sidebar_open = !s.preferences.library_sidebar_open;
        s.save_preferences();
        if !s.preferences.library_sidebar_open {
            tx.focus("top-library", false);
        }
        return;
    }
    s.library_drawer_open = !s.library_drawer_open;
    if s.library_drawer_open {
        s.shortcuts_open = false;
        tx.focus("library-close", false);
    } else {
        tx.focus("top-library", false);
    }
}

pub fn close_library(s: &mut State, tx: &mut rune::Tx, docked: bool) {
    if docked {
        s.preferences.library_sidebar_open = false;
        s.save_preferences();
    } else {
        s.library_drawer_open = false;
    }
    tx.focus("top-library", false);
}

pub fn search_box(s: &State) -> El {
    let l = s.preferences.language;
    row()
        .grow(1.)
        .min_w(86.)
        .h(37.)
        .center_y()
        .gap(3.)
        .px(4.)
        .radius(8.)
        .fill(c(CARD))
        .border(1., c(LINE))
        .child(
            text_input(&s.query, TextStyle::new(13., 520.))
                .key("query")
                .label(l.tr("Search your music", "Buscar música"))
                .placeholder(l.tr("Search music", "Buscar música"), c(MUTED))
                .single_line()
                .h(33.)
                .grow(1.)
                .min_w(36.)
                .px(6.)
                .py(8.)
                .radius(5.)
                .color(c(PRIMARY))
                .focus_ring(1., 0., c(ACCENT))
                .on_focus_change(|s: &mut State, focused, _| {
                    if focused {
                        s.library_drawer_open = false;
                    }
                })
                .on_edit(|s: &mut State| &mut s.query)
                .on_submit(|s: &mut State, _| s.search()),
        )
        .child(
            destination(
                "search-submit",
                l.tr("Search", "Buscar"),
                Icon::Search,
                false,
                false,
                |s, tx| {
                    let empty = s.query.text.trim().is_empty();
                    s.search();
                    if empty {
                        tx.focus("query", true);
                    }
                },
            )
            .h(31.)
            .min_w(32.)
            .help("Ctrl/⌘ + K"),
        )
}

pub fn phone_bar(s: &State) -> El {
    let l = s.preferences.language;
    row().key("top-bar").w_full().h(48.).gap(4.).center_y()
        .child(destination("top-library", l.tr("Library", "Biblioteca"), Icon::Library,
            s.library_drawer_open, false, |s, tx| toggle_library(s, tx, false))
            .size(46., 46.).expanded(s.library_drawer_open))
        .child(label("Sillypee", 19., 740., PRIMARY).grow(1.).min_w(0.).truncate_fade())
        .child(destination("top-search", l.tr("Search", "Buscar"), Icon::Search,
            s.page == Page::Search, false, |s, tx| {
                s.navigate(Page::Search);
                tx.focus("query", true);
            }).size(46., 46.))
        .child(link("top-profile", l.tr("Profile", "Perfil"), Icon::Profile, Page::Profile, s, false)
            .size(46., 46.))
}

pub fn phone_tabs(s: &State) -> El {
    let l = s.preferences.language;
    let here = match s.page {
        Page::Home | Page::Playlist | Page::Liked | Page::Queue => Some(Page::Home),
        Page::Explore | Page::Local | Page::Sources | Page::Search => Some(Page::Explore),
        Page::Catalog => Some(Page::Catalog),
        _ => None,
    };
    let tabs = [
        ("home", l.tr("Home", "Inicio"), Icon::Home, Page::Home),
        ("explore", l.tr("Explore", "Explorar"), Icon::Explore, Page::Explore),
        ("catalog", l.tr("Catalog", "Catálogo"), Icon::Catalog, Page::Catalog),
    ];
    let mut bar = row().key("phone-tabs").w_full().h(PHONE_TABS_HEIGHT).shrink_by(0.)
        .gap(5.).padding(4.).center_y().radius(15.).fill(c(0x141416)).border(1., c(LINE));
    for (key, title, glyph, page) in tabs {
        let active = here == Some(page);
        let fg = if active { ACCENT } else { 0xcac6c4 };
        bar = bar.child(feedback(
            col().key(key).role("button").label(title).focusable(true)
                .grow(1.).min_w(0.).h(47.).gap(3.).center().radius(11.)
                .fill(if active { c(0x30231e) } else { Color::TRANSPARENT })
                .hover(c(0x292526)).child(icon(glyph, fg))
                .child(label(title, 11., if active { 720. } else { 580. }, fg))
                .on_press(move |s: &mut State| s.navigate(page)),
        ));
    }
    bar
}

pub fn bar(s: &State, width: f32, docked: bool) -> El {
    let l = s.preferences.language;
    let library_open = if docked {
        s.preferences.library_sidebar_open
    } else {
        s.library_drawer_open
    };
    let wide = width >= 900.;
    let very_small = width < 630.;
    let brand = row().gap(7.).center_y().child(artwork(28., 1));
    let brand = if wide {
        brand.child(label("Sillypee", 15., 740., PRIMARY))
    } else {
        brand
    };
    row()
        .key("top-bar")
        .w_full()
        .h(46.)
        .gap(if very_small { 3. } else { 8. })
        .center_y()
        .child(feedback(
            brand
                .key("home-brand")
                .role("button")
                .label(l.tr("Sillypee home", "Inicio de Sillypee"))
                .focusable(true)
                .px(2.)
                .h(34.)
                .radius(6.)
                .on_press(|s: &mut State| s.navigate(Page::Home)),
        ))
        .child(link(
            "home",
            l.tr("Home", "Inicio"),
            Icon::Home,
            Page::Home,
            s,
            wide,
        ))
        .child(
            destination(
                "top-library",
                l.tr("Library", "Biblioteca"),
                Icon::Library,
                library_open,
                wide,
                move |s, tx| toggle_library(s, tx, docked),
            )
            .expanded(library_open),
        )
        .child(link("explore", l.tr("Explore", "Explorar"), Icon::Explore, Page::Explore, s, wide))
        .child(link(
            "catalog",
            l.tr("Catalog", "Catálogo"),
            Icon::Catalog,
            Page::Catalog,
            s,
            wide,
        ))
        .child(search_box(s))
        .child(
            link(
                "top-profile",
                l.tr("Profile", "Perfil"),
                Icon::Profile,
                Page::Profile,
                s,
                false,
            )
            .help(format!(
                "{}: {}",
                l.tr("Profile", "Perfil"),
                s.profiles.active().name
            )),
        )
        .child(link(
            "top-settings",
            l.tr("Settings", "Ajustes"),
            Icon::Settings,
            Page::Settings,
            s,
            false,
        ))
}

pub fn dock(s: &State) -> El {
    panel(s, dock_width(s), true).shrink_by(0.).h_full()
}

fn panel(s: &State, pane_width: f32, docked: bool) -> El {
    let l = s.preferences.language;
    // Keep labels on the desktop; the compact rail treatment is for the phone drawer.
    let compact = !docked && pane_width < 280.;
    let mut links = row()
        .w_full()
        .h(38.)
        .gap(3.)
        .center_y()
        .child(link(
            "local",
            l.tr("Local files", "Archivos locales"),
            Icon::Local,
            Page::Local,
            s,
            false,
        ))
        .child(link(
            "sources",
            l.tr("Music sources", "Fuentes de música"),
            Icon::Sources,
            Page::Sources,
            s,
            false,
        ));
    if s.account.is_some() {
        links = links
            .child(link(
                "liked",
                l.tr("Liked songs", "Me gusta"),
                Icon::Liked,
                Page::Liked,
                s,
                false,
            ))
            .child(link(
                "queue",
                l.tr("Queue", "Cola"),
                Icon::Queue,
                Page::Queue,
                s,
                false,
            ))
            .child(destination(
                "reload",
                l.tr("Reload playlists", "Recargar listas"),
                Icon::Refresh,
                false,
                false,
                |s, _| s.send(Cmd::LoadPlaylists),
            ));
    }
    links = links.child(destination(
        "sidebar-keys",
        l.tr("Shortcuts", "Atajos"),
        Icon::Keys,
        false,
        false,
        |s, _| {
            s.library_drawer_open = false;
            s.shortcuts_open = true;
        },
    ));
    links = links.child(el().grow(1.).min_w(0.)).child(destination(
        "library-close",
        l.tr("Close library", "Cerrar biblioteca"),
        Icon::Close,
        false,
        false,
        move |s, tx| close_library(s, tx, docked),
    ));
    col()
        .key(if docked {
            "library-sidebar"
        } else {
            "library-drawer"
        })
        .w(pane_width)
        .radius(12.)
        .padding(8.)
        .gap(5.)
        .fill(c(0x161616))
        .border(1., c(LINE))
        .child(links)
        .child(crate::queue_view::library_shortcuts(s).max_h(120.).scroll(ScrollSpec::default()))
        .child(crate::library_rail::render(s, compact).grow(1.).min_h(0.))
}

pub fn drawer(root: El, s: &State, width: f32, height: f32, inset: f32) -> El {
    if !s.library_drawer_open {
        return root;
    }
    let top = inset + if width < PHONE_MAX_WIDTH { 53. } else { 50. };
    let available = (width - 2. * inset).max(170.);
    let pane_width = (if s.library_rail_expanded {
        420_f32
    } else {
        318.
    })
    .min(available);
    let pane_height = (height - top - inset).max(160.);
    root.child(
        el().key("library-scrim")
            .absolute(0., top)
            .size(width, (height - top).max(1.))
            .fill(c(BG).alpha(0.52))
            .raise()
            .transition(Transition::opacity())
            .transition_motion(motion::fade(0.15), Anim::INSTANT)
            .on_press(|s: &mut State, tx: &mut rune::Tx| close_library(s, tx, false)),
    )
    .child(
        reveal(
            panel(s, pane_width, false)
                .absolute(inset, top)
                .h(pane_height)
                .frame_motion(motion::SOFT)
                .shadow(7., 28., c(0x050505).alpha(0.68))
                .raise(),
            -5.,
            0.19,
        )
        .transition(Transition::offset(-10., 0.).combined(Transition::opacity()))
        .transition_motion(motion::fade(0.22), Anim::INSTANT),
    )
}

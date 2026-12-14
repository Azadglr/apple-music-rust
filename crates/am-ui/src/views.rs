//! View functions.
//!
//! Every function takes `&App` and returns an element; nothing here mutates state.
//! Quality badges read the *measured* path or track quality, never a guess.

use am_audio::Transport;
use am_core::{Album, QualityTier, Track};
use iced::widget::{
    button, column, container, image, row, scrollable, slider, text, text_input, Space,
};
use iced::{Alignment, Element, Length};

use crate::theme;
use crate::{caption, gap, heading, hgap, rule, scroll, App, Message, Repeat, Screen};

const SIDEBAR_WIDTH: f32 = 224.0;

fn sidebar_item(
    label: &str,
    glyph: &str,
    screen: Screen,
    current: &Screen,
) -> Element<'static, Message> {
    let active = current == &screen;
    let content = row![
        text(glyph.to_string()).size(15),
        hgap(10),
        text(label.to_string()).size(14)
    ]
    .align_y(Alignment::Center);
    let mut b = button(content)
        .width(Length::Fill)
        .padding([8, 12])
        .style(theme::flat);
    b = b.on_press(Message::Navigate(screen));
    if active {
        container(b).style(theme::card).padding(1).into()
    } else {
        b.into()
    }
}

pub fn sidebar(app: &App) -> Element<'_, Message> {
    let current = app.screen().clone();
    let nav = column![
        sidebar_item("Home", "⌂", Screen::Home, &current),
        sidebar_item("Ascolta ora", "♫", Screen::Browse, &current),
        sidebar_item("Cerca", "⌕", Screen::Search, &current),
        sidebar_item("Libreria", "▤", Screen::Library, &current),
        sidebar_item("Coda", "≡", Screen::Queue, &current),
        sidebar_item("Testi", "♪", Screen::Lyrics, &current),
        sidebar_item("Account", "-", Screen::Account, &current),
    ]
    .spacing(2);

    let footer = column![
        rule(),
        gap(6),
        sidebar_item("Impostazioni", "⚙", Screen::Settings, &current),
        sidebar_item("Dispositivi", "D", Screen::Devices, &current),
        sidebar_item("Diagnostica", "D", Screen::Diagnostics, &current),
        gap(6),
        button(
            text(if app.dark() {
                "Tema chiaro"
            } else {
                "Tema scuro"
            })
            .size(12)
        )
        .on_press(Message::ToggleTheme)
        .style(theme::flat)
        .width(Length::Fill)
        .padding([6, 12]),
    ]
    .spacing(2);

    container(column![
        row![text("Apple Music").size(17), hgap(6), caption("Rust")].align_y(Alignment::Center),
        gap(16),
        scrollable(nav).height(Length::Fixed(300.0)),
        Space::with_height(Length::Fill),
        footer,
    ])
    .width(Length::Fixed(SIDEBAR_WIDTH))
    .height(Length::Fill)
    .padding(16)
    .style(theme::surface)
    .into()
}

fn badge(tier: QualityTier) -> Element<'static, Message> {
    match tier.badge() {
        None => Space::with_width(Length::Fixed(0.0)).into(),
        Some(label) => container(text(label.to_string()).size(9))
            .padding([2, 5])
            .style(theme::card)
            .into(),
    }
}

fn quality_line(app: &App) -> Element<'static, Message> {
    match app.path().source.as_ref() {
        None => caption("qualità non ancora misurata"),
        Some(source) => {
            let depth = source
                .bit_depth()
                .map(|d| format!("{d}-bit"))
                .unwrap_or_else(|| "float".into());
            text(format!(
                "{} · {} Hz · {depth} · {} ch",
                source.codec.as_str(),
                source.sample_rate,
                source.channels.count()
            ))
            .size(11)
            .style(theme::dim)
            .into()
        }
    }
}

pub fn track_row<'a>(app: &App, track: &'a Track, index: usize) -> Element<'a, Message> {
    let is_now = app.now().map(|t| t.id == track.id).unwrap_or(false);
    let number = if is_now {
        "▶".to_string()
    } else {
        format!("{}", index + 1)
    };
    let title_style = if is_now {
        theme::accent
    } else {
        |_t: &iced::Theme| iced::widget::text::Style::default()
    };

    let play = button(
        row![
            text(number)
                .size(12)
                .style(theme::dim)
                .width(Length::Fixed(26.0)),
            column![
                text(track.title.clone()).size(14).style(title_style),
                text(format!("{} — {}", track.artist, track.album))
                    .size(11)
                    .style(theme::dim),
            ]
            .width(Length::Fill),
            badge(app.tier_of(track)),
            hgap(12),
            text(am_platform::format_duration(track.duration_ms))
                .size(11)
                .style(theme::dim),
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .on_press(Message::PlayTrack(Box::new(track.clone())))
    .style(theme::flat)
    .padding([7, 8])
    .width(Length::Fill);

    container(play).width(Length::Fill).into()
}

fn album_card<'a>(album: &'a Album) -> Element<'a, Message> {
    let art: Element<'a, Message> = match &album.artwork {
        Some(_) => container(text("♪").size(28).style(theme::dim))
            .width(Length::Fixed(148.0))
            .height(Length::Fixed(148.0))
            .center_x(Length::Fixed(148.0))
            .center_y(Length::Fixed(148.0))
            .style(theme::card)
            .into(),
        None => container(text("♪").size(28).style(theme::dim))
            .width(Length::Fixed(148.0))
            .height(Length::Fixed(148.0))
            .center_x(Length::Fixed(148.0))
            .center_y(Length::Fixed(148.0))
            .style(theme::card)
            .into(),
    };
    button(
        column![
            art,
            gap(6),
            text(album.title.clone()).size(13),
            caption(album.artist.clone())
        ]
        .width(Length::Fixed(148.0)),
    )
    .on_press(Message::OpenAlbum(album.id.0.clone()))
    .style(theme::flat)
    .padding(4)
    .into()
}

fn album_grid<'a>(albums: &'a [Album]) -> Element<'a, Message> {
    if albums.is_empty() {
        return caption("Nessun album nella libreria locale.");
    }
    let mut grid = column![].spacing(12);
    for chunk in albums.chunks(4) {
        let mut line = row![].spacing(8);
        for album in chunk {
            line = line.push(album_card(album));
        }
        grid = grid.push(line);
    }
    grid.into()
}

pub fn home(app: &App) -> Element<'_, Message> {
    let library = app.library();
    let stats = row![
        container(column![
            text(library.tracks.len().to_string()).size(24),
            caption("brani locali")
        ])
        .padding(14)
        .style(theme::card),
        container(column![
            text(library.albums.len().to_string()).size(24),
            caption("album")
        ])
        .padding(14)
        .style(theme::card),
        container(column![
            text(library.artists.len().to_string()).size(24),
            caption("artisti")
        ])
        .padding(14)
        .style(theme::card),
    ]
    .spacing(10);

    let playlists: Element<'_, Message> = column![
        text("Le tue playlist").size(16),
        gap(6),
        playlist_rows(app.playlists(), 8),
    ]
    .into();

    let automix_state = if app.automix() {
        "Automix attivo"
    } else {
        "Automix disattivato"
    };
    scroll(
        column![
            heading("Buon ascolto"),
            caption(format!(
                "Modalità: {} · {}",
                if app.exclusive() {
                    "esclusiva"
                } else {
                    "condivisa"
                },
                automix_state
            )),
            gap(16),
            stats,
            gap(20),
            playlists,
            gap(20),
            text("In evidenza").size(18),
            gap(8),
            album_grid(&library.albums),
            gap(20),
            rule(),
            gap(10),
            row![
                button(text("Importa una cartella"))
                    .on_press(Message::ImportFolder)
                    .style(theme::primary)
                    .padding([8, 14]),
                hgap(8),
                button(text("Sfoglia Apple Music"))
                    .on_press(Message::Navigate(Screen::Browse))
                    .style(theme::flat)
                    .padding([8, 14]),
                hgap(8),
                button(text("Diagnostica audio"))
                    .on_press(Message::ToggleDiagnostics)
                    .style(theme::flat)
                    .padding([8, 14]),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(4),
    )
}

pub fn browse(_app: &App) -> Element<'_, Message> {
    scroll(column![
        heading("Esplora"),
        caption("Catalogo Apple Music: usa la ricerca. Le classifiche richiedono un account connesso."),
        gap(14),
        row![
            button(text("Apri la ricerca")).on_press(Message::Navigate(Screen::Search)).style(theme::primary).padding([8, 14]),
            hgap(8),
            button(text("Connetti account")).on_press(Message::OpenAccount).style(theme::flat).padding([8, 14]),
        ],
        gap(18),
        text("Qualità disponibile").size(18),
        gap(6),
        caption("Lossless fino a 24-bit/48 kHz e Hi-Res fino a 24-bit/192 kHz vengono letti dal manifest di ogni brano."),
    ])
}

pub fn search(app: &App) -> Element<'_, Message> {
    let input = text_input("Cerca brani, album, artisti…", app.search_term())
        .on_input(Message::SearchChanged)
        .on_submit(Message::SearchSubmitted)
        .padding(10);

    let body: Element<'_, Message> = match app.results() {
        None => caption("Premi Invio per cercare."),
        Some(results) if results.tracks.is_empty() && results.albums.is_empty() => {
            caption("Nessun risultato.")
        }
        Some(results) => {
            let tracks_header: Element<'_, Message> = if results.tracks.is_empty() {
                Space::with_height(Length::Fixed(0.0)).into()
            } else {
                text("Brani").size(16).into()
            };
            let albums_header: Element<'_, Message> = if results.albums.is_empty() {
                Space::with_height(Length::Fixed(0.0)).into()
            } else {
                text("Album").size(16).into()
            };
            column![
                tracks_header,
                column(
                    results
                        .tracks
                        .iter()
                        .take(30)
                        .enumerate()
                        .map(|(i, t)| track_row(app, t, i))
                )
                .spacing(2),
                gap(14),
                albums_header,
                album_grid(&results.albums),
                gap(14),
                text("Playlist").size(16),
                gap(6),
                playlist_rows(&results.playlists, 10),
            ]
            .into()
        }
    };

    scroll(column![heading("Cerca"), gap(10), input, gap(14), body].spacing(2))
}

pub fn library(app: &App) -> Element<'_, Message> {
    let library = app.library();
    scroll(column![
        row![
            heading("Libreria"),
            Space::with_width(Length::Fill),
            button(text("Importa cartella"))
                .on_press(Message::ImportFolder)
                .style(theme::primary)
                .padding([7, 12]),
            hgap(6),
            button(text("Aggiorna"))
                .on_press(Message::RefreshLibrary)
                .style(theme::flat)
                .padding([7, 12]),
        ]
        .align_y(Alignment::Center),
        gap(4),
        caption(format!(
            "{} brani · {} album · {} artisti",
            library.tracks.len(),
            library.albums.len(),
            library.artists.len()
        )),
        gap(14),
        text("Album").size(16),
        gap(6),
        album_grid(&library.albums),
        gap(18),
        rule(),
        text("Brani").size(16),
        gap(4),
        column(
            library
                .tracks
                .iter()
                .enumerate()
                .map(|(i, t)| track_row(app, t, i))
        )
        .spacing(1),
    ])
}

pub fn detail(app: &App, album: bool) -> Element<'_, Message> {
    let (title, tracks) = app.detail();
    let header = row![
        container(text("♪").size(34).style(theme::dim))
            .width(Length::Fixed(150.0))
            .height(Length::Fixed(150.0))
            .center_x(Length::Fixed(150.0))
            .center_y(Length::Fixed(150.0))
            .style(theme::card),
        hgap(18),
        column![
            caption(if album { "ALBUM" } else { "PLAYLIST" }),
            heading(title.to_string()),
            caption(if tracks.is_empty() {
                "nessun brano".to_string()
            } else {
                format!("{} brani", tracks.len())
            }),
            gap(10),
            button(text("Riproduci tutto"))
                .on_press_maybe(
                    tracks
                        .first()
                        .cloned()
                        .map(|t| Message::PlayTrack(Box::new(t)))
                )
                .style(theme::primary)
                .padding([8, 16]),
        ]
        .align_x(Alignment::Center),
    ]
    .align_y(Alignment::Center);

    scroll(column![
        row![back_button(app)],
        header,
        gap(16),
        rule(),
        column(tracks.iter().enumerate().map(|(i, t)| track_row(app, t, i))).spacing(1),
    ])
}

pub fn artist(app: &App) -> Element<'_, Message> {
    let (title, tracks) = app.detail();
    scroll(column![
        row![back_button(app)],
        heading(title.to_string()),
        gap(10),
        column(tracks.iter().enumerate().map(|(i, t)| track_row(app, t, i))).spacing(1),
    ])
}

pub fn queue(app: &App) -> Element<'_, Message> {
    let items = app.queue();
    scroll(column![
        heading("Coda"),
        caption(if items.is_empty() {
            "La coda è vuota.".to_string()
        } else {
            format!("{} brani in coda", items.len())
        }),
        gap(10),
        column(items.iter().enumerate().map(|(i, t)| track_row(app, t, i))).spacing(1),
    ])
}

pub fn lyrics(app: &App) -> Element<'_, Message> {
    let lines = app.lyrics();
    if lines.is_empty() {
        return scroll(column![
            heading("Testi"),
            caption("Nessun testo caricato per questo brano.")
        ]);
    }
    let position = app.position_ms() as f64 / 1000.0;
    let mut body = column![].spacing(8);
    for line in lines {
        let begin = line
            .trim_start_matches('[')
            .split(']')
            .next()
            .and_then(am_applemusic::lyrics::parse_lrc_time)
            .unwrap_or(0.0);
        let active = begin <= position + 0.05;
        let style = if active { theme::accent } else { theme::dim };
        body = body.push(
            text(line.clone())
                .size(if active { 18 } else { 15 })
                .style(style),
        );
    }
    scroll(column![heading("Testi"), gap(12), body])
}

pub fn settings(app: &App) -> Element<'_, Message> {
    let config = app.config();
    let devices = app.devices();

    let volume_hint = if app.exclusive() && app.volume() < 1.0 {
        format!(
            "Il volume è al {:.0}%: finché resta sotto il 100% il percorso non è bit-perfect.",
            app.volume() * 100.0
        )
    } else {
        "Con l'esclusiva attiva, porta il volume al 100% per la resa bit-perfect.".to_string()
    };
    let audio = container(
        column![
            text("Audio").size(16),
            gap(8),
            row![
                text("Accesso esclusivo").size(13),
                Space::with_width(Length::Fill),
                button(text(if app.exclusive() {
                    "attivo"
                } else {
                    "disattivo"
                }))
                .on_press(Message::ToggleExclusive)
                .style(theme::flat)
                .padding([5, 10]),
            ]
            .align_y(Alignment::Center),
            caption("L'accesso esclusivo è l'unico percorso che può essere bit-perfect."),
            caption(volume_hint),
            gap(8),
            row![
                text("Modalità debug").size(13),
                Space::with_width(Length::Fill),
                button(text(if app.debug() { "attiva" } else { "disattiva" }))
                    .on_press(Message::ToggleDebug)
                    .style(theme::flat)
                    .padding([5, 10]),
            ]
            .align_y(Alignment::Center),
            caption("Mostra formato reale, frequenza, profondità e underrun mentre ascolti."),
            gap(8),
            row![
                text("Buffer").size(13),
                Space::with_width(Length::Fill),
                text(format!("{} frames", config.audio.buffer_frames))
                    .size(12)
                    .style(theme::dim),
            ],
            caption(format!("{} dispositivi disponibili", devices.len())),
        ]
        .spacing(2),
    )
    .padding(14)
    .style(theme::card);

    let automix = container(
        column![
            row![
                text("Automix").size(16),
                Space::with_width(Length::Fill),
                button(text(if app.automix() { "attivo" } else { "disattivo" }))
                    .on_press(Message::ToggleAutomix)
                    .style(theme::flat)
                    .padding([5, 10]),
            ]
            .align_y(Alignment::Center),
            gap(8),
            caption("Profilo"),
            row(am_automix::all_profiles().into_iter().map(|profile| {
                let selected = app.profile() == profile;
                button(text(format!("{profile:?}")))
                    .on_press(Message::SetProfile(profile))
                    .style(if selected {
                        theme::primary
                    } else {
                        theme::flat
                    })
                    .padding([5, 10])
                    .into()
            }))
            .spacing(6),
            gap(8),
            caption(am_automix::profile_label(app.profile())),
        ]
        .spacing(2),
    )
    .padding(14)
    .style(theme::card);

    let library = container(
        column![
            text("Libreria locale").size(16),
            gap(6),
            caption(format!(
                "Estensioni: {}",
                config.library.extensions.join(", ")
            )),
            gap(8),
            text_input("/music/cartella", app.folder_input())
                .on_input(Message::FolderChanged)
                .on_submit(Message::ImportFolder)
                .padding(8),
            gap(8),
            row![
                button(text("Importa cartella"))
                    .on_press(Message::ImportFolder)
                    .style(theme::flat)
                    .padding([6, 12]),
                hgap(8),
                button(text("Aggiorna libreria"))
                    .on_press(Message::RefreshLibrary)
                    .style(theme::flat)
                    .padding([6, 12]),
            ],
        ]
        .spacing(2),
    )
    .padding(14)
    .style(theme::card);

    scroll(column![
        heading("Impostazioni"),
        gap(12),
        audio,
        automix,
        library,
        gap(12),
        button(text("Salva impostazioni"))
            .on_press(Message::SaveConfig)
            .style(theme::primary)
            .padding([8, 14]),
        button(text("Account Apple Music"))
            .on_press(Message::Navigate(Screen::Account))
            .style(theme::flat)
            .padding([8, 14]),
    ])
}

pub fn account(app: &App) -> Element<'_, Message> {
    let status: Element<'_, Message> = if app.connected() {
        row![
            text("Connesso").size(14).style(theme::accent),
            hgap(10),
            button(text("Disconnetti"))
                .on_press(Message::DisconnectAccount)
                .style(theme::flat)
                .padding([6, 12]),
        ]
        .align_y(Alignment::Center)
        .into()
    } else {
        caption("Non connesso")
    };

    let note: Element<'_, Message> = match app.account_note() {
        Some(text_value) => caption(text_value.to_string()),
        None => Space::with_height(Length::Fixed(0.0)).into(),
    };

    let form = column![
        text("Motore di riproduzione").size(13),
        gap(4),
        row![
            button(text("nativo"))
                .on_press(Message::SetEngine("native".into()))
                .style(if app.engine_name() == "native" { theme::primary } else { theme::flat })
                .padding([6, 12]),
            hgap(8),
            button(text("Hiro (Python)"))
                .on_press(Message::SetEngine("hiro".into()))
                .style(if app.engine_name() == "hiro" { theme::primary } else { theme::flat })
                .padding([6, 12]),
        ],
        gap(4),
        caption("Il motore nativo copre solo il primo frammento senza un servizio di chiavi; Hiro richiede Python e un login una volta sola."),
        gap(12),
        text("Email Apple ID").size(13),
        gap(4),
        text_input("nome@esempio.com", app.login_email())
            .on_input(Message::LoginEmailChanged)
            .padding(10),
        gap(8),
        text("Password").size(13),
        gap(4),
        text_input("password", app.login_password())
            .on_input(Message::LoginPasswordChanged)
            .secure(true)
            .on_submit(Message::LoginSubmit)
            .padding(10),
        gap(8),
        if app.awaiting_code() {
            column![
                text("Codice a due fattori").size(13),
                gap(4),
                text_input("123456", app.login_code())
                    .on_input(Message::LoginCodeChanged)
                    .on_submit(Message::LoginCodeSubmit)
                    .padding(10),
                gap(8),
                button(text("Conferma codice"))
                    .on_press(Message::LoginCodeSubmit)
                    .style(theme::primary)
                    .padding([9, 18]),
            ]
            .spacing(2)
        } else {
            column![
                button(text(if app.account_busy() {
                    "Accesso in corso..."
                } else {
                    "Accedi con email e password"
                }))
                .on_press(Message::LoginSubmit)
                .style(theme::primary)
                .padding([9, 18]),
            ]
        },
        gap(14),
        caption("La password non lascia il computer: l'accesso usa SRP, come il sito Apple."),
        gap(16),
        text("Cookie media-user-token").size(13),
        gap(4),
        text_input("incolla qui il valore del cookie", app.cookie_input())
            .on_input(Message::CookieChanged)
            .on_submit(Message::ConnectAccount)
            .padding(9),
        gap(10),
        text("Servizio di chiavi (wrapper)").size(13),
        gap(4),
        text_input("http://127.0.0.1:12340", app.wrapper_input())
            .on_input(Message::WrapperChanged)
            .padding(9),
        gap(12),
        button(text(if app.account_busy() {
            "Accesso in corso…"
        } else {
            "Connetti"
        }))
        .on_press(Message::ConnectAccount)
        .style(theme::primary)
        .padding([9, 18]),
    ]
    .spacing(2);

    let help = column![
        text("Come ottenere il cookie").size(14),
        gap(6),
        caption("1. Accedi a music.apple.com nel browser, con lo stesso account dell'abbonamento."),
        caption("2. Esporta i cookie del dominio .music.apple.com in formato Netscape (cookies.txt)."),
        caption("3. Da terminale: apple-music-rust --login --cookie-file cookies.txt"),
        caption("   oppure incolla qui il solo valore di media-user-token."),
        gap(10),
        caption("Il token di sviluppo viene ricavato dal bundle web e rinnovato automaticamente."),
        caption("Il cookie serve per libreria, preferiti e per la riproduzione legata all'account."),
        gap(10),
        caption("Il wrapper è il servizio che esegue l'handshake FairPlay per ogni brano."),
        caption("Senza wrapper l'app usa il contesto preshare incorporato: può bastare, ma non è garantito."),
    ]
    .spacing(2);

    scroll(column![
        heading("Account Apple Music"),
        gap(8),
        status,
        note,
        gap(16),
        form,
        gap(20),
        rule(),
        gap(12),
        help
    ])
}

pub fn devices(app: &App) -> Element<'_, Message> {
    let mut list = column![].spacing(6);
    if app.devices().is_empty() {
        list = list.push(caption("Nessun dispositivo rilevato."));
    }
    for device in app.devices() {
        let selected = app.config().audio.device.as_deref() == Some(device.key.as_str());
        let state: Element<'static, Message> = if selected {
            text("in uso").size(11).style(theme::accent).into()
        } else {
            Space::with_width(Length::Fixed(0.0)).into()
        };
        list = list.push(
            button(
                row![
                    column![
                        text(device.name.clone()).size(13),
                        caption(format!(
                            "{} canali · {} formati{}",
                            device.max_channels,
                            device.formats.len(),
                            if device.exclusive_capable {
                                " · esclusiva"
                            } else {
                                ""
                            }
                        )),
                    ]
                    .width(Length::Fill),
                    state,
                ]
                .align_y(Alignment::Center),
            )
            .on_press(Message::SelectDevice(device.key.clone()))
            .style(theme::flat)
            .padding(10)
            .width(Length::Fill),
        );
    }
    scroll(column![
        row![
            heading("Dispositivi"),
            Space::with_width(Length::Fill),
            button(text("Aggiorna"))
                .on_press(Message::LoadDevices)
                .style(theme::flat)
                .padding([6, 12]),
        ]
        .align_y(Alignment::Center),
        gap(10),
        list,
    ])
}

pub fn diagnostics(app: &App) -> Element<'_, Message> {
    let path = app.path();
    let source = path.source.as_ref();

    let row_of = |label: &str, value: String| -> Element<'static, Message> {
        row![
            text(label.to_string())
                .size(12)
                .style(theme::dim)
                .width(Length::Fixed(190.0)),
            text(value).size(12)
        ]
        .align_y(Alignment::Center)
        .into()
    };

    let verdict = if path.is_bit_perfect() {
        text("bit-perfect").size(18).style(theme::accent)
    } else {
        text("percorso elaborato").size(18)
    };

    let mut limitations = column![].spacing(3);
    if path.limitations.is_empty() {
        limitations = limitations.push(caption("nessuna limitazione rilevata"));
    }
    for limitation in &path.limitations {
        limitations = limitations.push(caption(format!("• {}", limitation.label())));
    }

    scroll(column![
        heading("Diagnostica audio"),
        gap(6),
        verdict,
        gap(12),
        row_of(
            "Codec",
            source
                .map(|s| s.codec.as_str().to_string())
                .unwrap_or_else(|| "—".into())
        ),
        row_of(
            "Bit depth",
            source
                .and_then(|s| s.bit_depth())
                .map(|d| format!("{d} bit"))
                .unwrap_or_else(|| "—".into())
        ),
        row_of(
            "Sample rate",
            source
                .map(|s| format!("{} Hz", s.sample_rate))
                .unwrap_or_else(|| "—".into())
        ),
        row_of(
            "Canali",
            source
                .map(|s| s.channels.count().to_string())
                .unwrap_or_else(|| "—".into())
        ),
        row_of(
            "Bitrate",
            source
                .map(|s| format!("{:.0} kbps", s.estimated_bitrate() as f64 / 1000.0))
                .unwrap_or_else(|| "—".into())
        ),
        row_of(
            "Dispositivo",
            path.sink.clone().unwrap_or_else(|| "—".into())
        ),
        row_of(
            "Uscita",
            path.sink_format
                .map(|f| format!("{} Hz/{} ch/{:?}", f.sample_rate, f.channels, f.sample_kind))
                .unwrap_or_else(|| "—".into())
        ),
        row_of(
            "Modalità",
            if app.exclusive() {
                "esclusiva".into()
            } else {
                "condivisa".into()
            }
        ),
        row_of(
            "Automix",
            if app.automix() {
                "attivo".into()
            } else {
                "disattivato".into()
            }
        ),
        row_of("Piattaforma", app.platform().label()),
        row_of(
            "Avanzamento",
            app.progress()
                .map(|(done, total)| match total {
                    Some(total) if total > 0 => format!("{done} / {total} byte"),
                    _ => format!("{done} byte"),
                })
                .unwrap_or_else(|| "—".into()),
        ),
        gap(14),
        text("Limitazioni").size(14),
        gap(6),
        limitations,
        gap(14),
        quality_line(app),
    ])
}

pub fn full_player(app: &App) -> Element<'_, Message> {
    let track = app.now();
    let title = track
        .map(|t| t.title.clone())
        .unwrap_or_else(|| "Nessun brano".into());
    let artist = track.map(|t| t.artist.clone()).unwrap_or_default();
    let lyrics: Element<'_, Message> = if app.lyrics().is_empty() {
        caption("Testo non disponibile")
    } else {
        column(
            app.lyrics()
                .iter()
                .take(40)
                .map(|l| text(l.clone()).size(13).into()),
        )
        .spacing(6)
        .into()
    };

    let body = row![
        column![
            artwork_or_placeholder(app, track.and_then(|t| t.artwork.as_ref()), 340.0),
            gap(16),
            text(title).size(28),
            text(artist).size(16).style(theme::dim),
            gap(10),
            row![badge(app.tier()), hgap(8), quality_line(app)].align_y(Alignment::Center),
            gap(8),
            debug_panel(app),
            gap(14),
            controls(app),
        ]
        .width(Length::FillPortion(3)),
        hgap(24),
        container(scroll(column![text("Testi").size(16), gap(10), lyrics]))
            .width(Length::FillPortion(2))
            .style(theme::card)
            .padding(16),
    ]
    .height(Length::Fill)
    .padding(28);

    container(body)
        .style(theme::page)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn controls(app: &App) -> Element<'_, Message> {
    let playing = app.transport() == Transport::Playing;
    row![
        button(text(if app.shuffle() { "on" } else { "off" }))
            .on_press(Message::ToggleShuffle)
            .style(theme::flat)
            .padding(8),
        button(text("|<<"))
            .on_press(Message::Previous)
            .style(theme::flat)
            .padding(8),
        button(text(if playing { "||" } else { ">" }))
            .on_press(Message::TogglePlay)
            .style(theme::primary)
            .padding([10, 22]),
        button(text(">>"))
            .on_press(Message::Next)
            .style(theme::flat)
            .padding(8),
        button(text(match app.repeat() {
            Repeat::Off => "off",
            Repeat::All => "all",
            Repeat::One => "one",
        }))
        .on_press(Message::CycleRepeat)
        .style(theme::flat)
        .padding(8),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .into()
}

pub fn player_bar(app: &App) -> Element<'_, Message> {
    let track = app.now();
    let duration = app.duration_ms().unwrap_or(0).max(1) as f32;
    let position = app.position_ms().min(duration as u64) as f32;

    let left: Element<'_, Message> = match track {
        None => caption("Nessun brano in riproduzione"),
        Some(track) => row![
            artwork_or_placeholder(app, track.artwork.as_ref(), 44.0),
            hgap(10),
            column![
                row![
                    text(track.title.clone()).size(13),
                    hgap(6),
                    badge(app.tier()),
                ]
                .align_y(Alignment::Center),
                text(track.artist.clone()).size(11).style(theme::dim),
            ],
        ]
        .align_y(Alignment::Center)
        .width(Length::FillPortion(3))
        .into(),
    };

    let center = column![
        controls(app),
        row![
            text(am_platform::format_duration(Some(app.position_ms())))
                .size(10)
                .style(theme::dim),
            hgap(6),
            // Dragging only moves a local cursor; the engine seek happens on release, so
            // the thumb does not fight the position events while the drag is in progress.
            slider(0.0..=duration, position, Message::ScrubberMoved)
                .on_release(Message::SeekReleased)
                .step(0.5)
                .width(Length::Fill),
            hgap(6),
            text(am_platform::format_duration(app.duration_ms()))
                .size(10)
                .style(theme::dim),
        ]
        .align_y(Alignment::Center),
        stats_line(app),
    ]
    .align_x(Alignment::Center)
    .width(Length::FillPortion(4));

    let right = row![
        button(text("≡"))
            .on_press(Message::Navigate(Screen::Queue))
            .style(theme::flat)
            .padding(6),
        button(text("♪"))
            .on_press(Message::Navigate(Screen::Lyrics))
            .style(theme::flat)
            .padding(6),
        button(text(if app.automix() { "≋" } else { "—" }))
            .on_press(Message::ToggleAutomix)
            .style(theme::flat)
            .padding(6),
        slider(0.0..=1.0, app.volume(), Message::SetVolume)
            .step(0.01)
            .width(Length::Fixed(140.0)),
        button(text("|>"))
            .on_press(Message::Navigate(Screen::FullPlayer))
            .style(theme::flat)
            .padding(6),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .width(Length::FillPortion(3));

    container(
        row![left, center, right]
            .align_y(Alignment::Center)
            .spacing(12)
            .padding([10, 16]),
    )
    .style(theme::surface)
    .width(Length::Fill)
    .into()
}

pub fn status_bar(message: &str, error: bool) -> Element<'_, Message> {
    let content = row![
        text(if error { "!" } else { "i" }).size(12),
        hgap(8),
        text(message.to_string()).size(12),
        Space::with_width(Length::Fill),
        button(text("x"))
            .on_press(Message::DismissStatus)
            .style(theme::flat)
            .padding([0, 6]),
    ]
    .align_y(Alignment::Center);

    container(content)
        .padding([6, 14])
        .width(Length::Fill)
        .style(if error { theme::card } else { theme::surface })
        .into()
}

/// Artwork when cached, otherwise a glyph placeholder of the same size.
fn artwork_or_placeholder(
    app: &App,
    artwork: Option<&am_core::Artwork>,
    size: f32,
) -> Element<'static, Message> {
    match app.artwork_for(artwork) {
        Some(handle) => image(handle)
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .into(),
        None => placeholder_art(size),
    }
}

fn back_button(app: &App) -> Element<'static, Message> {
    if app.history_len() == 0 {
        return Space::with_width(Length::Fixed(0.0)).into();
    }
    button(text("‹ Indietro"))
        .on_press(Message::Back)
        .style(theme::flat)
        .padding([4, 8])
        .into()
}

/// Glyph stand-in used before artwork is cached.
pub fn placeholder_art(size: f32) -> Element<'static, Message> {
    container(text("♪").size(16).style(theme::dim))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .center_x(Length::Fixed(size))
        .center_y(Length::Fixed(size))
        .style(theme::card)
        .into()
}

/// Live diagnostics shown when the debug switch is on.
fn debug_panel(app: &App) -> Element<'_, Message> {
    if !app.debug() {
        return Space::with_height(Length::Fixed(0.0)).into();
    }
    let Some(stats) = app.stats() else {
        return container(caption("debug attivo: in attesa di dati di riproduzione"))
            .style(theme::card)
            .padding(10)
            .into();
    };
    let source = &stats.source;
    let sink = stats
        .sink
        .map(|s| {
            format!(
                "{:?} {} Hz / {} ch",
                s.sample_kind, s.sample_rate, s.channels
            )
        })
        .unwrap_or_else(|| "nessuna uscita".into());
    let bit = if stats.bit_perfect {
        "bit-perfect"
    } else {
        "non bit-perfect"
    };
    container(
        column![
            text("Debug riproduzione").size(12).style(theme::accent),
            caption(format!(
                "sorgente: {} {} Hz / {} bit / {} ch",
                source.codec.as_str(),
                source.sample_rate,
                source.bit_depth().unwrap_or(0),
                source.channels.count()
            )),
            caption(format!("uscita: {sink} — {bit}")),
            caption(format!(
                "campioni inviati: {} | buffer: {} byte | underrun: {}",
                stats.frames_written, stats.ring_bytes, stats.underruns
            )),
            caption(format!(
                "posizione: {:.2} s | letti: {} frame",
                stats.consumed_frames as f64 / f64::from(source.sample_rate.max(1)),
                stats.consumed_frames
            )),
        ]
        .spacing(2),
    )
    .style(theme::card)
    .padding(10)
    .into()
}

/// One compact line of live numbers under the transport, when debug is on.
fn stats_line(app: &App) -> Element<'_, Message> {
    if !app.debug() {
        return Space::with_height(Length::Fixed(0.0)).into();
    }
    let Some(stats) = app.stats() else {
        return caption("debug: in attesa");
    };
    let sink = stats
        .sink
        .map(|s| format!("{:?} {} Hz/{} ch", s.sample_kind, s.sample_rate, s.channels))
        .unwrap_or_else(|| "-".into());
    caption(format!(
        "{} {} Hz/{} bit -> {sink} | bit-perfect={} | underrun={} | buffer={} B | vol {:.2}",
        stats.source.codec.as_str(),
        stats.source.sample_rate,
        stats.source.bit_depth().unwrap_or(0),
        stats.bit_perfect,
        stats.underruns,
        stats.ring_bytes,
        stats.volume
    ))
}

/// Playlist rows; shared by the home screen and search.
fn playlist_rows(playlists: &[am_core::Playlist], limit: usize) -> Element<'_, Message> {
    if playlists.is_empty() {
        return caption("Nessuna playlist.");
    }
    column(
        playlists
            .iter()
            .take(limit)
            .map(|playlist| -> Element<'_, Message> {
                let id = playlist.id.to_string();
                let count = playlist
                    .track_count
                    .map(|n| format!("{n} brani"))
                    .unwrap_or_default();
                button(
                    row![
                        column![
                            text(playlist.name.clone()).size(13),
                            caption(playlist.description.clone().unwrap_or_default()),
                        ]
                        .spacing(2),
                        Space::with_width(Length::Fill),
                        caption(count),
                    ]
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .on_press(Message::Navigate(Screen::Playlist(id)))
                .style(theme::flat)
                .width(Length::Fill)
                .padding([6, 8])
                .into()
            })
            .collect::<Vec<_>>(),
    )
    .spacing(2)
    .into()
}

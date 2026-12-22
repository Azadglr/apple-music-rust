use am_db::DownloadStatus;
use rust_glass::prelude::*;

use super::GlassApp;
use crate::downloads::{format_bytes, playlist_progress_value};
use crate::theme::spacing;
use crate::widgets;
use crate::{App, Message, Screen};

impl GlassApp {
    /// The persistent registry page. Every row is shown, including failures
    /// and rows left by an interrupted process.
    pub(super) fn draw_downloaded(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(
            ui,
            "Canzoni scaricate",
            Some("Download Apple Music salvati su questo computer."),
            app.dark,
        );
        draw_playlist_progress(ui, app);

        let records = app.download_records();
        let active = app.active_single_downloads();
        if records.is_empty() && active.is_empty() {
            widgets::empty_state(
                ui,
                "Nessun download",
                "Usa “Scarica” sul menu di un brano o nell’intestazione di una playlist.",
                app.dark,
            );
            return;
        }

        for record in records {
            let id = record.apple_id.clone();
            let metadata = app.download_metadata(&id);
            let title = metadata
                .map(|track| track.title.as_str())
                .unwrap_or(id.as_str());
            let artist = metadata.map(|track| track.artist.as_str()).unwrap_or("");
            ui.card(|ui| {
                ui.strong(&widgets::fitted(title, ui.available_width(), 17.0));
                if !artist.is_empty() {
                    ui.secondary(artist);
                } else if metadata.is_none() {
                    ui.secondary("Titolo e autore non disponibili nella cache locale.");
                }
                ui.secondary(&format!(
                    "Dimensione: {} byte ({})",
                    record.size_bytes,
                    format_bytes(record.size_bytes)
                ));
                if record.status == DownloadStatus::Completed
                    && !std::path::Path::new(&record.path).is_file()
                {
                    ui.secondary("Attenzione: il file locale non è più presente.");
                }
                ui.secondary(&format!("Stato: {}", status_label(record.status)));
                if let Some(error) = record.error.as_deref() {
                    ui.secondary(&format!("Errore: {error}"));
                }

                ui.horizontal(|ui| {
                    if app.download_pending(&id) {
                        ui.spinner();
                        ui.secondary("Download in corso…");
                    } else if app.download_removing(&id) {
                        ui.spinner();
                        ui.secondary("Eliminazione…");
                    } else if ui
                        .add(Button::new("Elimina").icon(Icon::Trash))
                        .clicked()
                    {
                        self.send(Message::RemoveDownload(id.clone()));
                    }
                });
                if let Some((bytes, total)) = app.track_download_progress(&id) {
                    draw_single_track_progress(ui, bytes, total);
                }
            });
            ui.space(spacing::SM);
        }

        // A single download can be visible before its first persistent row is
        // written. Show an ephemeral row rather than inventing a DB record.
        for id in active {
            if records.iter().any(|record| record.apple_id == id) {
                continue;
            }
            let metadata = app.download_metadata(&id);
            let title = metadata
                .map(|track| track.title.as_str())
                .unwrap_or(id.as_str());
            ui.card(|ui| {
                ui.strong(&widgets::fitted(title, ui.available_width(), 17.0));
                ui.secondary("In attesa del registro persistente…");
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.secondary("Download in corso…");
                });
                if let Some((bytes, total)) = app.track_download_progress(&id) {
                    draw_single_track_progress(ui, bytes, total);
                }
            });
            ui.space(spacing::SM);
        }
    }
}

/// Shared by the downloaded page and the playlist header. The bar is based on
/// completed/total tracks, never on the unreliable byte total supplied by the
/// network layer.
pub(crate) fn draw_playlist_progress(ui: &mut Ui, app: &App) {
    draw_playlist_progress_inner(ui, app, false);
}

/// The same card outside the downloaded/playlist pages, so navigation cannot
/// hide an active download. Local callers keep the playlist-id check above.
pub(crate) fn draw_playlist_progress_global(ui: &mut Ui, app: &App) {
    draw_playlist_progress_inner(ui, app, true);
}

fn draw_playlist_progress_inner(ui: &mut Ui, app: &App, global: bool) {
    let Some(state) = app.playlist_download() else {
        return;
    };
    if !global {
        let visible = matches!(&app.screen, Screen::Downloaded)
            || matches!(&app.screen, Screen::Playlist(id) if id == &state.playlist);
        if !visible {
            return;
        }
    }
    ui.card(|ui| {
        ui.strong(&format!("Download playlist: {}", state.title));
        if state.loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.secondary("Caricamento di tutte le pagine…");
            });
        } else {
            let _ = ui.progress(playlist_progress_value(state.completed, state.total));
            ui.secondary(&format!(
                "{}/{} brani completati",
                state.completed, state.total
            ));
            if let Some(current) = state.current.as_deref() {
                let title = app
                    .download_metadata(current)
                    .map(|track| track.title.as_str())
                    .unwrap_or(current);
                ui.secondary(&format!("Brano corrente: {title}"));
                // The byte total is often unavailable for HLS downloads. Keep
                // an animation and the downloaded byte count visible instead
                // of freezing a track-count bar while this track is running.
                draw_single_track_progress(ui, state.bytes, state.total_bytes);
            }
        }
    });
    ui.space(spacing::SM);
}

/// Single-track downloads are also visible outside the registry page. The
/// downloaded page already renders these rows inline, so it skips this global
/// card to avoid drawing the same operation twice.
pub(crate) fn draw_single_downloads_global(ui: &mut Ui, app: &App) {
    if matches!(&app.screen, Screen::Downloaded) {
        return;
    }
    let active = app.active_single_downloads();
    if active.is_empty() {
        return;
    }
    for id in active {
        let metadata = app.download_metadata(&id);
        let title = metadata
            .map(|track| track.title.as_str())
            .unwrap_or(id.as_str());
        ui.card(|ui| {
            ui.strong(&widgets::fitted(title, ui.available_width(), 17.0));
            ui.horizontal(|ui| {
                ui.spinner();
                ui.secondary("Download in corso…");
            });
            if let Some((bytes, total)) = app.track_download_progress(&id) {
                draw_single_track_progress(ui, bytes, total);
            }
        });
        ui.space(spacing::SM);
    }
}

fn draw_single_track_progress(ui: &mut Ui, bytes: u64, total: Option<u64>) {
    match total {
        Some(total) if total > 0 => {
            let _ = ui.progress((bytes as f32 / total as f32).clamp(0.0, 1.0));
            ui.secondary(&format!("{bytes} / {total} byte"));
        }
        _ => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.secondary(&format!("{bytes} byte scaricati…"));
            });
        }
    }
}

fn status_label(status: DownloadStatus) -> &'static str {
    match status {
        DownloadStatus::Pending => "In attesa",
        DownloadStatus::Downloading => "Download in corso",
        DownloadStatus::Completed => "Completato",
        DownloadStatus::Failed => "Non riuscito",
    }
}

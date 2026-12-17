//! The page of the local track form.

use rust_glass::prelude::*;

use super::GlassApp;
use crate::local_editor::{EditorMessage, Field, FIELDS};
use crate::theme::spacing;
use crate::widgets;
use crate::{App, Message};

impl GlassApp {
    pub(super) fn draw_local_editor(&mut self, ui: &mut Ui, app: &App) {
        let editor = &app.local_editor;
        let title = if editor.editing {
            "Modifica informazioni"
        } else {
            "Aggiungi brano"
        };
        widgets::page_title(
            ui,
            title,
            Some("Scegli un file (o trascinalo nella finestra) e scrivi le informazioni che vuoi."),
            app.dark,
        );
        let width = ui.available_width().min(520.0);

        self.editor_field(ui, app, Field::Audio, "Percorso del file audio", width);
        ui.horizontal(|ui| {
            if ui
                .add(Button::new("Sfoglia file audio").icon(Icon::Folder))
                .clicked()
            {
                self.send(Message::Editor(EditorMessage::BrowseAudio));
            }
            if !editor.audio.trim().is_empty() && ui.button("Leggi dal file").clicked() {
                self.send(Message::Editor(EditorMessage::ReadFile));
            }
        });
        ui.space(spacing::LG);

        self.editor_field(
            ui,
            app,
            Field::Cover,
            "Percorso della copertina (vuoto: quella attuale o del file)",
            width,
        );
        if ui
            .add(Button::new("Sfoglia copertina").icon(Icon::Folder))
            .clicked()
        {
            self.send(Message::Editor(EditorMessage::BrowseCover));
        }
        ui.space(spacing::LG);

        for (field, label) in FIELDS {
            ui.secondary(label);
            self.editor_field(ui, app, field, label, width);
            ui.space(spacing::SM);
        }

        ui.space(spacing::LG);
        ui.add_enabled(!editor.audio.trim().is_empty(), |ui| {
            if ui.add(Button::new("Salva").icon(Icon::Plus)).clicked() {
                self.send(Message::Editor(EditorMessage::Save));
            }
        });
    }

    fn editor_field(&mut self, ui: &mut Ui, app: &App, field: Field, hint: &str, width: f32) {
        let mut value = app.local_editor.get(field).to_string();
        let response = ui.add(TextEdit::new(&mut value).hint(hint).width(width));
        self.text_editing |= response.focused;
        if response.changed() {
            self.send(Message::Editor(EditorMessage::Changed(field, value)));
        }
    }
}

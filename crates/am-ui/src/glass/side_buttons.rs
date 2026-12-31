//! What the back and forward buttons on the side of the mouse do.

use am_config::MouseButtons;
use rust_glass::input::SideButton;
use rust_glass::prelude::*;

use super::settings::{choice, group};
use super::GlassApp;
use crate::lang::tr;
use crate::video::VideoMsg;
use crate::Message;

/// What is on screen when a button is pressed.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Scene {
    Page,
    /// The immersive player hides the page.
    Player,
    Video,
    /// A question, a menu or something being dragged comes first.
    Busy,
}

#[derive(Debug, PartialEq)]
enum Act {
    Back,
    Forward,
    ClosePlayer,
    CloseVideo,
    Previous,
    Next,
}

fn act(button: SideButton, setting: MouseButtons, scene: Scene) -> Option<Act> {
    use SideButton::{Back, Forward};
    match (setting, scene, button) {
        (MouseButtons::Off, ..) | (_, Scene::Busy, _) => None,
        (MouseButtons::Page, Scene::Page, Back) => Some(Act::Back),
        (MouseButtons::Page, Scene::Page, Forward) => Some(Act::Forward),
        (MouseButtons::Page, Scene::Player, Back) => Some(Act::ClosePlayer),
        (MouseButtons::Page, Scene::Video, Back) => Some(Act::CloseVideo),
        // The page behind them stays as it is.
        (MouseButtons::Page, Scene::Player | Scene::Video, Forward) => None,
        // A song would play over the video.
        (MouseButtons::Song, Scene::Video, _) => None,
        (MouseButtons::Song, _, Back) => Some(Act::Previous),
        (MouseButtons::Song, _, Forward) => Some(Act::Next),
    }
}

impl GlassApp {
    pub(super) fn follow_side_buttons(&mut self, ctx: &mut Context, scene: Scene) {
        let Some(button) = ctx.input.side else {
            return;
        };
        let busy = self.track_drag.is_some() || ctx.input.down || ctx.popup_shown();
        let scene = if busy { Scene::Busy } else { scene };
        let setting = self.app.lock().config().ui.mouse_buttons;
        match act(button, setting, scene) {
            Some(Act::Back) => self.send(Message::Back),
            Some(Act::Forward) => self.send(Message::Forward),
            Some(Act::ClosePlayer) => {
                self.big_player.open = false;
                ctx.request_repaint();
            }
            Some(Act::CloseVideo) => self.send(Message::Video(VideoMsg::Close)),
            Some(Act::Previous) => self.send(Message::Previous),
            Some(Act::Next) => self.send(Message::Next),
            None => {}
        }
    }

    pub(super) fn mouse_settings(&mut self, ui: &mut Ui, chosen: MouseButtons) {
        const CHOICES: [MouseButtons; 3] =
            [MouseButtons::Page, MouseButtons::Song, MouseButtons::Off];
        group(ui, "", |ui| {
            let labels = [tr("Change Page"), tr("Change Song"), tr("Off")];
            let on = CHOICES.iter().position(|choice| *choice == chosen);
            let text = tr("The buttons on the side of the mouse, for back and forward.");
            let on = on.unwrap_or(0);
            if let Some(index) = choice(ui, tr("Mouse Side Buttons"), text, on, &labels) {
                self.send(Message::SetMouseButtons(CHOICES[index]));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SideButton::{Back, Forward};

    #[test]
    fn the_buttons_turn_pages_or_songs() {
        let page = |button, scene| act(button, MouseButtons::Page, scene);
        assert_eq!(page(Back, Scene::Page), Some(Act::Back));
        assert_eq!(page(Forward, Scene::Page), Some(Act::Forward));
        assert_eq!(page(Back, Scene::Player), Some(Act::ClosePlayer));
        assert_eq!(page(Forward, Scene::Player), None);
        assert_eq!(page(Back, Scene::Video), Some(Act::CloseVideo));
        assert_eq!(page(Forward, Scene::Video), None);
        for scene in [Scene::Page, Scene::Player] {
            let song = |button| act(button, MouseButtons::Song, scene);
            assert_eq!(song(Back), Some(Act::Previous));
            assert_eq!(song(Forward), Some(Act::Next));
        }
    }

    #[test]
    fn nothing_happens_when_off_or_behind_a_question() {
        for button in [Back, Forward] {
            for scene in [Scene::Page, Scene::Player, Scene::Video, Scene::Busy] {
                assert_eq!(act(button, MouseButtons::Off, scene), None);
            }
            for setting in [MouseButtons::Page, MouseButtons::Song] {
                assert_eq!(act(button, setting, Scene::Busy), None);
            }
            assert_eq!(act(button, MouseButtons::Song, Scene::Video), None);
        }
    }
}

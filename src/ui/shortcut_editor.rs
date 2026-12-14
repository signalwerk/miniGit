//! Shortcut recorder for Preferences. Capture happens before the rest of the
//! viewport sees input, including the keys used to submit and dismiss dialogs.
use egui::{Event, Key, RichText, Ui, vec2};

use crate::shortcuts::{self, Bindings, Command, definitions, label};

#[derive(Default)]
pub struct Editor {
    recording: Option<Command>,
    search: String,
    error: Option<String>,
    confirm_reset: bool,
}

impl Editor {
    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn cancel(&mut self) {
        self.recording = None;
        self.confirm_reset = false;
        self.error = None;
    }

    pub fn capture(&mut self, ctx: &egui::Context, bindings: &mut Bindings) {
        let Some(command) = self.recording else { return };
        let mut pressed = None;
        ctx.input_mut(|input| {
            input.events.retain(|event| match event {
                Event::Key { key, pressed: true, repeat: false, modifiers, .. } => {
                    if !matches!(
                        key,
                        Key::ShiftLeft
                            | Key::ShiftRight
                            | Key::ControlLeft
                            | Key::ControlRight
                            | Key::AltLeft
                            | Key::AltRight
                            | Key::SuperLeft
                            | Key::SuperRight
                    ) {
                        pressed.get_or_insert(shortcuts::chord(*key, *modifiers));
                    }
                    false
                }
                Event::Key { .. } | Event::Text(_) => false,
                Event::Cut | Event::Copy | Event::Paste(_) => {
                    self.error = Some("Choose another shortcut. Cut, copy and paste belong to text editing.".into());
                    false
                }
                _ => true,
            })
        });
        if let Some(key) = pressed {
            if key.logical_key == Key::Escape && key.modifiers.is_none() {
                self.cancel();
            } else {
                match bindings.assign(command, Some(key)) {
                    Ok(()) => self.cancel(),
                    Err(message) => self.error = Some(message),
                }
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, bindings: &mut Bindings, height: f32) {
        let pal = crate::theme::palette(ui.ctx());
        let top = ui.cursor().top();
        ui.horizontal(|ui| {
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.search).hint_text("Search shortcuts").desired_width(ui.available_width() - 94.0),
            );
            if search.has_focus() {
                self.cancel();
            }
            if ui.add_enabled(*bindings != Bindings::default(), egui::Button::new("Reset All…")).clicked() {
                self.cancel();
                self.confirm_reset = true;
            }
        });
        ui.add_space(4.0);
        if self.confirm_reset {
            ui.horizontal(|ui| {
                ui.label("Restore every default shortcut?");
                if ui.button("Reset All").clicked() {
                    *bindings = Bindings::default();
                    self.cancel();
                }
                if ui.button("Cancel").clicked() {
                    self.cancel();
                }
            });
        } else if let Some(message) = &self.error {
            ui.label(RichText::new(message).size(12.5).color(pal.del_fg));
        } else if self.recording() {
            super::hint(ui, "Press a key combination. Esc cancels recording.");
        } else {
            super::hint(ui, "Click a shortcut to change it. Click × to remove it.");
        }
        ui.add_space(6.0);
        let query = self.search.trim().to_lowercase();
        let available = (height - (ui.cursor().top() - top)).max(70.0);
        egui::ScrollArea::vertical().id_salt("shortcut-list").max_height(available).auto_shrink([false, false]).show(ui, |ui| {
            let mut group = "";
            for def in definitions() {
                let cmd = def.command;
                let binding = bindings.get(cmd);
                let text = binding.map(label).unwrap_or_else(|| "Unassigned".into());
                if !query.is_empty() && !format!("{} {} {}", def.group, def.label, text).to_lowercase().contains(&query) {
                    continue;
                }
                if group != def.group {
                    if !group.is_empty() {
                        ui.add_space(12.0);
                    }
                    group = def.group;
                    ui.label(RichText::new(group).strong().color(pal.accent));
                    ui.separator();
                }
                ui.push_id(cmd, |ui| {
                    ui.horizontal(|ui| {
                        let width = (ui.available_width() - 240.0).max(90.0);
                        let (rect, _) = ui.allocate_exact_size(vec2(width, 26.0), egui::Sense::hover());
                        ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)))
                            .add(egui::Label::new(&def.label).truncate());
                        let recording = self.recording == Some(cmd);
                        let button = egui::Button::new(if recording { "Press keys…" } else { &text }).selected(recording);
                        if ui.add_sized([132.0, 25.0], button).clicked() {
                            self.cancel();
                            if !recording {
                                ui.memory_mut(|m| m.stop_text_input());
                                self.recording = Some(cmd);
                            }
                        }
                        if ui
                            .add_enabled(binding.is_some(), egui::Button::new("×").frame_when_inactive(false))
                            .on_hover_text("Remove shortcut")
                            .clicked()
                        {
                            self.cancel();
                            self.error = bindings.assign(cmd, None).err();
                        }
                        let reset_tip = def.default.map_or_else(|| "Remove shortcut".into(), |key| format!("Restore {}", label(key)));
                        if ui
                            .add_enabled(bindings.changed(cmd), egui::Button::new("Reset").frame_when_inactive(false))
                            .on_hover_text(reset_tip)
                            .clicked()
                        {
                            self.cancel();
                            self.error = bindings.assign(cmd, def.default).err();
                        }
                    });
                });
            }
            if group.is_empty() {
                ui.add_space(16.0);
                ui.vertical_centered(|ui| super::hint(ui, "No matching shortcuts"));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Action;
    use egui::{Modifiers, PointerButton, Pos2, RawInput, Rect};

    #[test]
    fn recording_consumes_keys_reports_conflicts_and_supports_cancel_and_reset() {
        let ctx = egui::Context::default();
        let mut editor = Editor::default();
        let mut bindings = Bindings::default();
        let command = Command::Menu(Action::NewWindow);
        let mut frame = |events: Vec<Event>| {
            let mut output = ctx.run_ui(
                RawInput { events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(566.0, 400.0))), ..Default::default() },
                |ui| {
                    editor.capture(ui.ctx(), &mut bindings);
                    assert!(!ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. }))));
                    editor.ui(ui, &mut bindings, 352.0);
                },
            );
            output.textures_delta.clear();
            let mut buttons = std::collections::HashMap::new();
            for shape in output.shapes {
                if let egui::Shape::Text(t) = shape.shape {
                    buttons.entry(t.galley.text().to_owned()).or_insert(t.pos + t.galley.size() * 0.5);
                }
            }
            (buttons, editor.recording(), editor.error.clone(), bindings.get(command))
        };
        let click = |pos| {
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, pressed: true, button: PointerButton::Primary, modifiers: Modifiers::NONE },
                Event::PointerButton { pos, pressed: false, button: PointerButton::Primary, modifiers: Modifiers::NONE },
            ]
        };
        let key = |key, modifiers| {
            vec![true, false]
                .into_iter()
                .map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers })
                .collect()
        };
        let (buttons, _, _, default) = frame(vec![]);
        let position = buttons[&label(default.unwrap())];
        assert!(frame(click(position)).1);
        let (_, recording, error, current) = frame(key(Key::Q, Modifiers::COMMAND));
        assert!(recording && error.unwrap().contains("Quit MiniGit"));
        assert_eq!(current, default);
        assert!(!frame(key(Key::Escape, Modifiers::NONE)).1);
        assert!(frame(click(position)).1);
        let (buttons, recording, error, current) = frame(key(Key::D, Modifiers::COMMAND));
        assert!(!recording && error.is_none());
        assert_eq!(current, Some(shortcuts::chord(Key::D, Modifiers::COMMAND)));
        assert_eq!(frame(click(buttons["Reset"])).3, default);
        assert_eq!(frame(click(buttons["×"])).3, None);
    }
}

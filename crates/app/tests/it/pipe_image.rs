use super::own_editor::{own_opts, st};
use crate::common::*;
use egui::Event;
use iron_sheets::command::Command;
use iron_sheets_core::config::ViewMode;
use std::time::Duration;

type H = egui_kittest::Harness<'static, Slot>;

fn open(fx: &Fx, name: &str, text: &str) -> H {
    let p = fx.notes().join(name);
    std::fs::write(&p, text).expect("write note");
    let mut o = own_opts(fx);
    o.config.editor_font = "lilex".into();
    o.config.preview_font = "lilex".into();
    o.config.preview_same_font = true;
    o.config.module_ligatures = true;
    o.config.ligatures_in_preview = true;
    o.config.pro_fonts = true;
    o.config.preview_show_caret = true;
    let mut h = harness_dt(o, 0.25);
    st(&mut h).indexer.wait_idle(Duration::from_secs(10));
    st(&mut h).commands.push(Command::OpenPath {
        path: p,
        new_tab: true,
        line: None,
    });
    settle(&mut h);
    h
}

const URL: &str = "https://wikimedia.org/api/rest_v1/media/math/render/svg/47136aad860d145f75f3eed3022df827cee94d7a";

fn cases() -> Vec<String> {
    vec![
        format!("| ![]({URL}) |"),
        format!("|![]({URL})|"),
        format!("| a | b |\n|---|---|\n| ![]({URL}) | x |\n"),
        format!("| h |\n|---|\n| ![]({URL}) |\n"),
    ]
}

#[test]
fn pipe_wrapped_remote_image_renders_in_every_mode() {
    let fx = Fx::new();
    for (i, text) in cases().into_iter().enumerate() {
        let text = format!("{text}\n\nend\n");
        let mut h = open(&fx, &format!("Pipe{i}.md"), &text);
        for mode in [
            ViewMode::Source,
            ViewMode::Live,
            ViewMode::Preview,
            ViewMode::Split,
        ] {
            st(&mut h).commands.push(Command::SetViewMode(mode));
            settle(&mut h);
            for at in (0..=text.len()).filter(|i| text.is_char_boundary(*i)) {
                if let Some(t) = st(&mut h).tabs.active_tab_mut() {
                    t.pending_cursor = Some(at..at);
                }
                h.step();
                h.step();
            }
            for _ in 0..10 {
                h.step();
            }
        }
        shot(&mut h, &format!("pipe_image_{i}"));
    }
}

#[test]
fn typing_a_pipe_wrapped_remote_image_does_not_crash() {
    let fx = Fx::new();
    for mode in [ViewMode::Source, ViewMode::Live, ViewMode::Split] {
        for text in cases() {
            let mut h = open(&fx, "Typed.md", "");
            st(&mut h).commands.push(Command::SetViewMode(mode));
            settle(&mut h);
            for c in text.chars() {
                h.event(Event::Text(c.to_string()));
                h.step();
            }
            settle(&mut h);
        }
    }
}

#[test]
fn typing_and_pasting_an_image_into_a_live_table_cell_does_not_crash() {
    let fx = Fx::new();
    let base = "| a | b |\n|---|---|\n| x | y |\n\nend\n";
    let img = format!("![]({URL})");
    for paste in [false, true] {
        for typed in [img.clone(), format!("| {img} |"), format!("|{img}|")] {
            for mode in [ViewMode::Live, ViewMode::Source] {
                let mut h = open(&fx, "Cell.md", base);
                st(&mut h).commands.push(Command::SetViewMode(mode));
                settle(&mut h);
                let at = base.find('x').unwrap_or(0) + 1;
                if let Some(t) = st(&mut h).tabs.active_tab_mut() {
                    t.pending_cursor = Some(at..at);
                }
                settle(&mut h);
                if paste {
                    h.event(Event::Paste(typed.clone()));
                    h.step();
                } else {
                    for c in typed.chars() {
                        h.event(Event::Text(c.to_string()));
                        h.step();
                    }
                }
                let end = base.len();
                if let Some(t) = st(&mut h).tabs.active_tab_mut() {
                    t.pending_cursor = Some(end..end);
                }
                settle(&mut h);
                shot(&mut h, "pipe_image_cell");
            }
        }
    }
}

#[test]
fn narrow_panes_wrap_the_image_cell_without_crashing() {
    let fx = Fx::new();
    for (i, text) in cases().into_iter().enumerate() {
        let text = format!("{text}\n\nend\n");
        let mut h = open(&fx, &format!("Narrow{i}.md"), &text);
        for w in [900.0, 600.0, 420.0, 330.0] {
            h.set_size(egui::vec2(w, 500.0));
            for mode in [
                ViewMode::Live,
                ViewMode::Preview,
                ViewMode::Split,
                ViewMode::Source,
            ] {
                st(&mut h).commands.push(Command::SetViewMode(mode));
                let end = text.len();
                if let Some(t) = st(&mut h).tabs.active_tab_mut() {
                    t.pending_cursor = Some(end..end);
                }
                settle(&mut h);
                for y in (60..300).step_by(40) {
                    for x in (0..w as i32).step_by(60) {
                        let p = egui::pos2(x as f32, y as f32);
                        h.event(Event::PointerMoved(p));
                        h.step();
                    }
                }
                let p = egui::pos2(w * 0.6, 90.0);
                for pressed in [true, false] {
                    h.event(Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                    h.step();
                }
                for c in "x|".chars() {
                    h.event(Event::Text(c.to_string()));
                    h.step();
                }
                settle(&mut h);
            }
        }
        shot(&mut h, &format!("pipe_image_narrow_{i}"));
    }
}

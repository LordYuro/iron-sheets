use crate::common::*;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;
use iron_sheets::state::AppState;
use std::path::Path;

type H = Harness<'static, Slot>;

fn st(h: &mut H) -> &mut AppState {
    &mut h.state_mut().app().state
}

fn ready(fx: &Fx) -> H {
    let mut h = harness(fx.opts(vec![fx.notes()]));
    settle(&mut h);
    h
}

fn type_text(h: &mut H, text: &str) {
    h.event(Event::Text(text.into()));
    settle(h);
}

fn enter(h: &mut H) {
    h.key_press(Key::Enter);
    settle(h);
}

fn wait_open(h: &mut H, p: &Path) {
    let t0 = std::time::Instant::now();
    while st(h).active_path().as_deref() != Some(p) && t0.elapsed().as_secs() < 10 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    settle(h);
}

fn typing_goes_into(h: &mut H, p: &Path, name: &str) {
    wait_open(h, p);
    type_text(h, "zq");
    let s = st(h);
    let text = s.docs.get(p).map(|d| d.text.clone()).unwrap_or_default();
    assert!(
        text.contains("zq"),
        "{name}: typing right after creating the note reaches the editor, got {text:?}"
    );
}

fn name_and_type(h: &mut H, dir: &Path, name: &str) {
    type_text(h, name);
    enter(h);
    typing_goes_into(h, &dir.join(format!("{name}.md")), name);
}

#[test]
fn ctrl_n_then_the_name_popup_leaves_the_caret_in_the_new_note() {
    let fx = Fx::new();
    let mut h = ready(&fx);
    h.key_press_modifiers(Modifiers::COMMAND, Key::N);
    settle(&mut h);
    name_and_type(&mut h, &fx.notes(), "ByKey");
    let _ = shot(&mut h, "new_note_focus_key");
}

#[test]
fn the_palette_new_note_leaves_the_caret_in_the_new_note() {
    let fx = Fx::new();
    let mut h = ready(&fx);
    st(&mut h).commands.push(Command::CommandPalette);
    settle(&mut h);
    type_text(&mut h, "New note");
    enter(&mut h);
    name_and_type(&mut h, &fx.notes(), "ByPalette");
}

#[test]
fn the_tree_menu_new_note_leaves_the_caret_in_the_new_note() {
    let fx = Fx::new();
    let mut h = ready(&fx);
    let pos = h.get_by_label("Welcome.md").rect().center();
    h.event(Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    settle(&mut h);
    h.get_by_label("New note").click();
    settle(&mut h);
    name_and_type(&mut h, &fx.notes(), "ByTree");
}

#[test]
fn the_new_tab_page_buttons_leave_the_caret_in_the_new_note() {
    let fx = Fx::new();
    let mut h = ready(&fx);
    st(&mut h).commands.push(Command::NewTab);
    settle(&mut h);
    enter(&mut h);
    name_and_type(&mut h, &fx.notes(), "ByNewTab");

    st(&mut h).commands.push(Command::NewTab);
    settle(&mut h);
    h.get_by_label("Empty note (start typing)").click();
    settle(&mut h);
    let p = st(&mut h).active_path().expect("untitled note");
    typing_goes_into(&mut h, &p, "untitled");
}

#[cfg(feature = "calendar")]
#[test]
fn the_daily_note_leaves_the_caret_in_the_note() {
    let fx = Fx::new();
    let mut h = ready(&fx);
    st(&mut h).commands.push(Command::OpenDaily(None));
    let t = iron_sheets_app_core::calendar::Ymd::today();
    let p = fx
        .notes()
        .join("Daily")
        .join(format!("{:04}-{:02}-{:02}.md", t.y, t.m, t.d));
    let t0 = std::time::Instant::now();
    while !p.is_file() && t0.elapsed().as_secs() < 10 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    typing_goes_into(&mut h, &p, "daily");
}

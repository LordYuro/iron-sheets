use crate::common::*;
use egui::{Event, Key, Modifiers, PointerButton, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;
use iron_sheets::state::AppState;
use iron_sheets_app_core::palette_model::RowKind;

type H = Harness<'static, Slot>;

fn st(h: &mut H) -> &mut AppState {
    &mut h.state_mut().app().state
}

fn palette(h: &mut H, text: &str) -> (String, String) {
    st(h).commands.push(Command::CommandPalette);
    settle(h);
    h.event(Event::Text(text.into()));
    settle(h);
    let row = &st(h).palette.rows()[0];
    assert!(matches!(row.kind, RowKind::Setting(_)), "{:?}", row.kind);
    (row.name.clone(), row.hint.clone())
}

#[test]
fn typing_a_setting_in_the_palette_shows_its_state_and_enter_toggles_it() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    settle(&mut h);
    let was = st(&mut h).config.show_line_numbers;
    let state = |on: bool| if on { "On" } else { "Off" };
    let (name, hint) = palette(&mut h, "show line numbers");
    assert_eq!(
        (name.as_str(), hint.as_str()),
        ("Show line numbers", state(was))
    );
    let _ = shot(&mut h, "palette_setting_toggle");
    h.key_press(Key::Enter);
    settle(&mut h);
    let s = st(&mut h);
    assert!(!s.palette.open);
    assert_eq!(s.config.show_line_numbers, !was);
    assert_eq!(
        s.config_global.show_line_numbers, !was,
        "global, like Settings"
    );
    assert!(s.workspace.settings.is_empty());
    let (_, hint) = palette(&mut h, "show line numbers");
    assert_eq!(hint, state(!was));
    h.key_press(Key::Escape);
    settle(&mut h);

    let (name, _) = palette(&mut h, "open settings editor");
    assert_eq!(name, "Open settings: Editor");
    h.key_press(Key::Enter);
    settle(&mut h);
    let s = st(&mut h);
    assert!(s.settings.open);
    assert_eq!(
        s.settings.section,
        iron_sheets_app_core::settings_model::Section::Editor
    );
}

fn drag(h: &mut H, from: egui::Pos2, to: egui::Pos2) {
    h.event(Event::PointerMoved(from));
    h.step();
    h.event(Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for k in 1..=6 {
        h.event(Event::PointerMoved(from + (to - from) * (k as f32 / 6.0)));
        h.step();
    }
    h.event(Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    settle(h);
}

#[test]
fn new_tab_buttons_come_from_the_config_and_are_edited_in_settings() {
    let fx = Fx::new();
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.newtab_buttons = vec!["edit.palette".into(), "setting:Show line numbers".into()];
    let mut h = harness(o);
    settle(&mut h);
    h.get_by_label_contains("Command palette... Ctrl");
    assert!(
        h.query_by_role_and_label(Role::Button, "New note... Ctrl+N")
            .is_none()
    );
    let _ = shot(&mut h, "newtab_buttons_page");
    let was = st(&mut h).config.show_line_numbers;
    h.get_by_role_and_label(Role::Button, "Show line numbers")
        .click();
    settle(&mut h);
    assert_eq!(st(&mut h).config.show_line_numbers, !was);

    {
        let s = st(&mut h);
        s.settings.open = true;
        s.settings.search = "New-tab buttons".into();
    }
    settle(&mut h);
    let list = |h: &mut H| st(h).config.newtab_buttons.clone();
    h.get_by_label("Move Show line numbers up").click();
    settle(&mut h);
    assert_eq!(
        list(&mut h),
        ["setting:Show line numbers", "edit.palette"],
        "the arrow moves it"
    );
    h.get_by_role_and_label(Role::TextInput, "New-tab buttons")
        .focus();
    h.get_by_role_and_label(Role::TextInput, "New-tab buttons")
        .type_text("new untitled");
    settle(&mut h);
    let _ = shot(&mut h, "newtab_buttons_settings_pick");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(
        list(&mut h),
        [
            "setting:Show line numbers",
            "edit.palette",
            "file.new_untitled"
        ],
        "Enter adds the first match"
    );
    let from = h
        .get_by_role_and_label(Role::Label, "Empty note (start typing)")
        .rect()
        .center();
    let to = h
        .get_by_role_and_label(Role::Label, "Show line numbers")
        .rect()
        .center();
    drag(&mut h, from, to);
    assert_eq!(
        list(&mut h),
        [
            "file.new_untitled",
            "setting:Show line numbers",
            "edit.palette"
        ],
        "dragging a name moves it"
    );
    h.get_by_label("Remove Command palette...").click();
    settle(&mut h);
    assert_eq!(
        list(&mut h),
        ["file.new_untitled", "setting:Show line numbers"]
    );
    let _ = shot(&mut h, "newtab_buttons_settings");
    let s = st(&mut h);
    s.settings.open = false;
    assert_eq!(
        s.workspace.settings.get("newtab_buttons"),
        None,
        "global unless the workspace overrides it"
    );
}

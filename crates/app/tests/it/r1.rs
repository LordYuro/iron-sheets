use crate::common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use iron_sheets::state::AppState;

type H = Harness<'static, Slot>;

fn st(h: &mut H) -> &mut AppState {
    &mut h.state_mut().app().state
}

#[test]
fn reset_all_asks_first() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    st(&mut h).config.autosave = !st(&mut h).config.autosave;
    let changed = st(&mut h).config.autosave;
    st(&mut h).settings.open = true;
    settle(&mut h);
    h.get_by_label("Reset all").click();
    settle(&mut h);
    assert_eq!(st(&mut h).config.autosave, changed);
    shot(&mut h, "r1_reset_all_confirm");
    assert!(
        h.get_by_label("Cancel").rect().left() < h.get_by_label("Reset").rect().left(),
        "Cancel comes first"
    );
    h.get_by_label("Cancel").click();
    settle(&mut h);
    assert_eq!(st(&mut h).config.autosave, changed);
    st(&mut h).settings.search = "auto".into();
    settle(&mut h);
    h.get_by_label("Reset all").click();
    settle(&mut h);
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(st(&mut h).settings.open, "Esc closes only the question");
    assert_eq!(st(&mut h).settings.search, "auto", "and keeps the search");
    assert!(!st(&mut h).settings.confirm_reset);
    assert_eq!(st(&mut h).config.autosave, changed);
    h.get_by_label("Reset all").click();
    settle(&mut h);
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(
        st(&mut h).config.autosave,
        changed,
        "Cancel is focused, so Enter keeps the settings"
    );
    assert!(!st(&mut h).settings.confirm_reset);
    h.get_by_label("Reset all").click();
    settle(&mut h);
    h.get_by_label("Reset").click();
    settle(&mut h);
    assert_ne!(st(&mut h).config.autosave, changed, "Reset resets");
}

fn recent_links(h: &mut H, n: u32) -> usize {
    st(h).config.newtab_recent = n;
    for name in ["Welcome.md", "Reading.md"] {
        let path = st(h).workspace.roots[0].join(name);
        st(h)
            .commands
            .push(iron_sheets::command::Command::OpenPath {
                path,
                new_tab: true,
                line: None,
            });
        settle(h);
    }
    st(h)
        .commands
        .push(iron_sheets::command::Command::CloseAllTabs);
    settle(h);
    if h.query_by_label("Recent notes").is_none() {
        return 0;
    }
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Link
            && n.label()
                .is_some_and(|l| l.starts_with("Welcome") || l.starts_with("Reading"))
    })
    .count()
}

#[test]
fn recent_notes_count_is_a_setting_and_zero_hides_them() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    assert_eq!(recent_links(&mut h, 0), 0);
    assert_eq!(recent_links(&mut h, 1), 1);
    assert_eq!(recent_links(&mut h, 5), 2);
}

fn has_preview_caret(h: &mut H) -> bool {
    st(h)
        .ui
        .md_preview
        .hits
        .iter()
        .any(|(_, l)| l == "preview-caret")
}

#[test]
fn preview_mode_never_shows_the_source_caret() {
    use iron_sheets::command::Command;
    use iron_sheets_core::config::ViewMode;
    let fx = Fx::new();
    let p = fx.notes().join("A.md");
    std::fs::write(&p, "foo\nbar baz\n").expect("write");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.preview_show_caret = true;
    let mut h = harness(o);
    st(&mut h).commands.push(Command::OpenPath {
        path: p,
        new_tab: true,
        line: None,
    });
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Split));
    settle(&mut h);
    if let Some(t) = st(&mut h).tabs.active_tab_mut() {
        t.pending_cursor = Some(3..3);
    }
    settle(&mut h);
    assert!(has_preview_caret(&mut h), "split shows the caret");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::E);
    settle(&mut h);
    let view = st(&mut h).tabs.active_tab_mut().map(|t| t.view);
    assert_eq!(view, Some(ViewMode::Preview), "Ctrl+E from Split");
    assert!(!has_preview_caret(&mut h), "no source caret in Preview");
    shot(&mut h, "r1_preview_no_caret");
}

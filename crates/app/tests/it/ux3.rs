use crate::common::*;
use egui::accesskit::Role;
use egui::{Event, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;
use iron_sheets::state::AppState;
use iron_sheets_app_core::editor::selection::Selections;
use iron_sheets_core::config::{AppConfig, ViewMode};
use std::path::PathBuf;
use std::time::{Duration, Instant};

type H = Harness<'static, Slot>;

fn st(h: &mut H) -> &mut AppState {
    &mut h.state_mut().app().state
}

fn open_with(text: &str, view: ViewMode, config: impl FnOnce(&mut AppConfig)) -> (Fx, H, PathBuf) {
    let fx = Fx::new();
    let path = fx.notes().join("N.md");
    std::fs::write(&path, text).expect("write note");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.restore_session = false;
    config(&mut o.config);
    let mut h = harness(o);
    st(&mut h).indexer.wait_idle(Duration::from_secs(10));
    st(&mut h).commands.push(Command::OpenPath {
        path: path.clone(),
        new_tab: false,
        line: None,
    });
    st(&mut h).commands.push(Command::SetViewMode(view));
    settle(&mut h);
    (fx, h, path)
}

fn select(h: &mut H, r: std::ops::Range<usize>) {
    st(h)
        .tabs
        .active_tab_mut()
        .expect("tab")
        .set_sel(Selections::single(r));
    for _ in 0..3 {
        h.step();
    }
}

fn find_with_selection(h: &mut H) {
    st(h).commands.push(Command::FindInNote);
    settle(h);
    for _ in 0..10 {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    settle(h);
}

fn label(h: &H, l: &str) -> bool {
    h.query_by_label(l).is_some()
}

#[test]
fn find_takes_the_selection_and_escapes_it_for_regex() {
    let text = "a.b axb a.b (x)\n";
    let (_fx, mut h, _) = open_with(text, ViewMode::Source, |c| c.find_regex = true);
    select(&mut h, 0..3);
    find_with_selection(&mut h);
    assert!(label(&h, "1/2"), "a.b matches literally, not axb");
    h.key_press(Key::Escape);
    settle(&mut h);
    select(&mut h, 12..15);
    find_with_selection(&mut h);
    assert!(label(&h, "1/1"), "(x) is no group");
    shot(&mut h, "ux3_find_escaped");
}

#[test]
fn find_in_a_multi_line_selection_counts_only_inside() {
    let text = "x one\nx two\nx three\nx four\n";
    let (_fx, mut h, path) = open_with(text, ViewMode::Source, |_| {});
    select(&mut h, 6..19);
    find_with_selection(&mut h);
    assert!(label(&h, "Find in selection"));
    h.get_by_label("Find in note").type_text("x");
    for _ in 0..10 {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    settle(&mut h);
    assert!(label(&h, "1/2"), "two of the four x are in the selection");
    shot(&mut h, "ux3_find_in_selection");
    h.get_by_label("Show/hide replace").click();
    settle(&mut h);
    h.get_by_label("Replace with").type_text("y");
    settle(&mut h);
    h.get_by_label("Replace all").click();
    settle(&mut h);
    let now = st(&mut h).docs.get(&path).expect("doc").text.clone();
    assert_eq!(now, "x one\ny two\ny three\nx four\n");
}

fn editor_pixels(h: &mut H) -> Vec<[u8; 4]> {
    let r = h.get_by_role(Role::MultilineTextInput).rect();
    let ppp = h.ctx.pixels_per_point();
    let img = h.render().expect("render");
    let mut out = Vec::new();
    for y in (r.top() * ppp) as u32..(r.bottom() * ppp) as u32 {
        for x in (r.left() * ppp) as u32..(r.right() * ppp) as u32 {
            if x < img.width() && y < img.height() {
                out.push(img.get_pixel(x, y).0);
            }
        }
    }
    out
}

#[test]
fn the_find_scope_is_tinted_in_the_editor() {
    let text = "x one\nx two\nx three\nx four\n";
    let (_fx, mut h, _) = open_with(text, ViewMode::Source, |_| {});
    select(&mut h, 6..19);
    find_with_selection(&mut h);
    let on = editor_pixels(&mut h);
    shot(&mut h, "ux3_find_scope_tint");
    h.get_by_label("Find in selection").click();
    settle(&mut h);
    let off = editor_pixels(&mut h);
    let changed = on.iter().zip(&off).filter(|(a, b)| a != b).count();
    assert!(changed > 2000, "{changed}");
}

fn content_h(h: &mut H, preview: bool) -> f32 {
    let t = st(h).tabs.active_tab().expect("tab");
    if preview {
        t.preview_scroll.content_h
    } else {
        t.editor_scroll.content_h
    }
}

fn spaced_note() -> String {
    let mut t = String::new();
    for i in 0..60 {
        t.push_str(&format!("Line {i} of plain text.\n"));
    }
    t
}

#[test]
fn line_spacing_stretches_editor_and_preview() {
    for (view, preview) in [
        (ViewMode::Source, false),
        (ViewMode::Live, false),
        (ViewMode::Preview, true),
    ] {
        let (_fx, mut h, _) = open_with(&spaced_note(), view, |_| {});
        let before = content_h(&mut h, preview);
        st(&mut h).config.line_spacing = 1.5;
        iron_sheets_app_core::settings_model::apply(st(&mut h), false);
        settle(&mut h);
        settle(&mut h);
        let after = content_h(&mut h, preview);
        shot(&mut h, &format!("ux3_spacing_{view:?}"));
        assert!(
            after > before * 1.25,
            "{view:?}: content grows with the spacing, {before} -> {after}"
        );
    }
}

#[test]
fn heading_and_list_spacing_only_touch_their_lines() {
    let text = "# Head\n\n- a\n- b\n\nplain\n";
    let (_fx, mut h, _) = open_with(text, ViewMode::Source, |_| {});
    let base = content_h(&mut h, false);
    st(&mut h).config.list_spacing = 2.0;
    iron_sheets_app_core::settings_model::apply(st(&mut h), false);
    settle(&mut h);
    let list = content_h(&mut h, false);
    st(&mut h).config.heading_spacing = 2.0;
    iron_sheets_app_core::settings_model::apply(st(&mut h), false);
    settle(&mut h);
    let both = content_h(&mut h, false);
    shot(&mut h, "ux3_spacing_kinds");
    let row = (list - base) / 2.0;
    assert!(row > 10.0, "two list rows grew: {base} -> {list}");
    assert!(
        ((both - list) - row).abs() < 3.0,
        "one heading row grew by one row: {list} -> {both}"
    );
}

#[test]
fn switching_to_preview_and_back_keeps_the_top_line() {
    let mut text = String::new();
    for i in 0..200 {
        text.push_str(&format!("Paragraph {i}.\n\n"));
    }
    let (_fx, mut h, _) = open_with(&text, ViewMode::Source, |_| {});
    st(&mut h)
        .tabs
        .active_tab_mut()
        .expect("tab")
        .editor_scroll
        .force = Some(2000.0);
    settle(&mut h);
    let top = |h: &mut H, preview: bool| {
        let t = st(h).tabs.active_tab().expect("tab");
        let p = if preview {
            &t.preview_scroll
        } else {
            &t.editor_scroll
        };
        p.map.line_for_y(p.offset)
    };
    let src = top(&mut h, false);
    assert!(src > 50.0, "scrolled down: line {src}");
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Preview));
    settle(&mut h);
    settle(&mut h);
    let pv = top(&mut h, true);
    shot(&mut h, "ux3_mode_switch_preview");
    assert!(
        (pv - src).abs() <= 3.0,
        "preview starts at line {src}: {pv}"
    );
    st(&mut h)
        .tabs
        .active_tab_mut()
        .expect("tab")
        .preview_scroll
        .force = Some(4000.0);
    settle(&mut h);
    let pv = top(&mut h, true);
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Source));
    settle(&mut h);
    settle(&mut h);
    let back = top(&mut h, false);
    shot(&mut h, "ux3_mode_switch_source");
    assert!(
        (back - pv).abs() <= 3.0,
        "source starts at line {pv}: {back}"
    );
}

#[test]
fn pasting_a_url_over_a_selection_makes_a_link_in_one_undo_step() {
    let (_fx, mut h, path) = open_with("see the docs here\n", ViewMode::Source, |_| {});
    select(&mut h, 8..12);
    h.event(Event::Paste("https://example.org/a".into()));
    settle(&mut h);
    let text = |h: &mut H| st(h).docs.get(&path).expect("doc").text.clone();
    assert_eq!(text(&mut h), "see the [docs](https://example.org/a) here\n");
    assert!(
        st(&mut h)
            .docs
            .get_mut(&path)
            .and_then(iron_sheets::docs::Doc::undo)
            .is_some()
    );
    assert_eq!(text(&mut h), "see the docs here\n", "one undo step");
    select(&mut h, 8..12);
    h.event(Event::Paste("not a url".into()));
    settle(&mut h);
    assert_eq!(text(&mut h), "see the not a url here\n");
}

fn red(h: &mut H, name: &str) -> usize {
    let p = shot(h, name);
    let img = image::open(p).expect("png").to_rgba8();
    img.enumerate_pixels()
        .filter(|(_, _, p)| p.0[0] > 200 && p.0[1] < 60 && p.0[2] < 60)
        .count()
}

#[test]
fn virtual_links_take_their_own_colour() {
    let fx = Fx::new();
    std::fs::write(fx.notes().join("Rust.md"), "# Rust\n").expect("write");
    let host = fx.notes().join("Host.md");
    std::fs::write(&host, "# Host\n\nI write rust every day.\n").expect("write");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.module_vlinks = true;
    o.config.theme = iron_sheets_core::config::ThemePref::Light;
    let mut h = harness(o);
    st(&mut h).indexer.wait_idle(Duration::from_secs(10));
    st(&mut h).commands.push(Command::OpenPath {
        path: host,
        new_tab: false,
        line: None,
    });
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Preview));
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(3) {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    settle(&mut h);
    let off = red(&mut h, "ux3_vlink_default");
    let c = &mut st(&mut h).config;
    for m in [&mut c.colors_light, &mut c.colors_dark] {
        m.insert("vlink".into(), "#ff0000".into());
    }
    iron_sheets_app_core::settings_model::apply(st(&mut h), false);
    settle(&mut h);
    let pv = red(&mut h, "ux3_vlink_preview");
    assert!(
        pv > off + 20,
        "red virtual link in the preview: {off} -> {pv}"
    );
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Source));
    settle(&mut h);
    let ed = red(&mut h, "ux3_vlink_editor");
    assert!(ed > off + 10, "red underline in the editor: {off} -> {ed}");
}

#[test]
fn a_changed_setting_has_a_reset_button() {
    let (_fx, mut h, _) = open_with("x\n", ViewMode::Source, |c| c.tab_width = 7);
    st(&mut h).settings.open = true;
    st(&mut h).settings.search = "Tab width".into();
    settle(&mut h);
    let buttons = h
        .query_all_by(|n| {
            n.role() == Role::Button && n.label().as_deref() == Some("Reset to default")
        })
        .count();
    assert_eq!(buttons, 1, "only the changed row has one");
    shot(&mut h, "ux3_reset_button");
    h.get_by_label("Reset to default").click();
    settle(&mut h);
    assert_eq!(st(&mut h).config.tab_width, AppConfig::default().tab_width);
    assert!(h.query_by_label("Reset to default").is_none());
}

#[test]
fn folder_tooltips_list_their_notes_when_turned_on() {
    let fx = Fx::new();
    let dir = fx.notes().join("Box");
    std::fs::create_dir_all(&dir).expect("dir");
    for i in 0..25 {
        std::fs::write(dir.join(format!("n{i:02}.md")), "x").expect("write");
    }
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.tree_folder_tips = true;
    let mut h = harness(o);
    st(&mut h).indexer.wait_idle(Duration::from_secs(10));
    settle(&mut h);
    let row = h.get_by_label("Box").rect().center();
    h.hover_at(row);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(30) && h.query_by_label("n00.md").is_none() {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    shot(&mut h, "ux3_folder_tip");
    assert!(label(&h, "n00.md") && label(&h, "n19.md"));
    assert!(!label(&h, "n20.md"), "capped at 20");
    assert!(label(&h, "and 5 more"));
}

#[cfg(feature = "calendar")]
#[test]
fn the_calendar_week_can_start_on_sunday() {
    use iron_sheets::state::SidebarView;
    for (start, sunday_left) in [
        (iron_sheets_core::config::WeekStart::Sunday, true),
        (iron_sheets_core::config::WeekStart::Monday, false),
    ] {
        let fx = Fx::new();
        let mut o = fx.opts(vec![fx.notes()]);
        o.config.calendar_week_start = start;
        let mut h = harness(o);
        st(&mut h)
            .commands
            .push(Command::SetSidebarView(SidebarView::Calendar));
        st(&mut h)
            .ui
            .calendar
            .select(iron_sheets_app_core::calendar::Ymd {
                y: 2026,
                m: 11,
                d: 18,
            });
        settle(&mut h);
        let x = |h: &H, d: u32| h.get_by_label(&format!("{d} November 2026")).rect().left();
        assert_eq!(
            x(&h, 1) < x(&h, 2),
            sunday_left,
            "{start:?}: 1 Nov 2026 is a Sunday"
        );
        shot(&mut h, &format!("ux3_calendar_{start:?}"));
    }
}

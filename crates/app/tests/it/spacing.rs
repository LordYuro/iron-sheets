use crate::common::*;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;
use iron_sheets::state::AppState;
use iron_sheets_core::config::{AppConfig, ViewMode};
use std::path::PathBuf;
use std::time::Duration;

type H = Harness<'static, Slot>;

fn st(h: &mut H) -> &mut AppState {
    &mut h.state_mut().app().state
}

fn open(text: &str, view: ViewMode) -> (Fx, H, PathBuf) {
    let fx = Fx::new();
    let path = fx.notes().join("N.md");
    std::fs::write(&path, text).expect("write note");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.restore_session = false;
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

fn set(h: &mut H, f: impl FnOnce(&mut AppConfig)) {
    f(&mut st(h).config);
    iron_sheets_app_core::settings_model::apply(st(h), false);
    settle(h);
    settle(h);
}

fn pane(h: &mut H, preview: bool) -> iron_sheets_app_core::scrollsync::PaneScroll {
    let t = st(h).tabs.active_tab().expect("tab");
    if preview {
        t.preview_scroll.clone()
    } else {
        t.editor_scroll.clone()
    }
}

fn y_of(h: &mut H, preview: bool, line: usize) -> f32 {
    pane(h, preview).map.y_for_line(line as f32)
}

fn mixed_note() -> String {
    let mut t = String::new();
    for i in 0..40 {
        t.push_str(&format!(
            "# Heading {i}\n\nParagraph {i} of plain text.\n\n- item {i} a\n- item {i} b\n\n"
        ));
    }
    t
}

#[test]
fn each_spacing_moves_the_rows_after_its_lines() {
    let text = "# Head\n\nplain\n\n- a\n- b\n\nend\n";
    for (view, preview) in [
        (ViewMode::Source, false),
        (ViewMode::Live, false),
        (ViewMode::Preview, true),
    ] {
        let (_fx, mut h, _) = open(text, view);
        let ys = |h: &mut H| [2, 4, 7].map(|l| y_of(h, preview, l));
        let base = ys(&mut h);
        set(&mut h, |c| c.heading_spacing = 2.0);
        let head = ys(&mut h);
        assert!(
            head[0] > base[0] + 5.0,
            "{view:?}: heading spacing pushes the paragraph down: {base:?} -> {head:?}"
        );
        assert!(
            ((head[2] - head[1]) - (base[2] - base[1])).abs() < 2.0,
            "{view:?}: heading spacing leaves the list alone: {base:?} -> {head:?}"
        );
        set(&mut h, |c| c.list_spacing = 2.0);
        let list = ys(&mut h);
        assert!(
            (list[1] - list[0] - (head[1] - head[0])).abs() < 2.0,
            "{view:?}: list spacing leaves the paragraph alone: {head:?} -> {list:?}"
        );
        assert!(
            list[2] - list[1] > head[2] - head[1] + 5.0,
            "{view:?}: list spacing spreads the list: {head:?} -> {list:?}"
        );
        set(&mut h, |c| c.line_spacing = 1.5);
        let all = ys(&mut h);
        assert!(
            all[0] > list[0] + 3.0 && all[2] - all[1] > list[2] - list[1] + 3.0,
            "{view:?}: line spacing scales everything: {list:?} -> {all:?}"
        );
        shot(&mut h, &format!("spacing_kinds_{view:?}"));
    }
}

#[test]
fn a_spacing_change_keeps_the_top_line() {
    for (view, preview) in [
        (ViewMode::Source, false),
        (ViewMode::Live, false),
        (ViewMode::Preview, true),
    ] {
        let (_fx, mut h, _) = open(&mixed_note(), view);
        let y = y_of(&mut h, preview, 120);
        {
            let t = st(&mut h).tabs.active_tab_mut().expect("tab");
            let p = if preview {
                &mut t.preview_scroll
            } else {
                &mut t.editor_scroll
            };
            p.force = Some(y);
        }
        settle(&mut h);
        let top = |h: &mut H| {
            let p = pane(h, preview);
            p.map.line_for_y(p.offset)
        };
        let before = top(&mut h);
        assert!(before > 100.0, "{view:?}: scrolled down: {before}");
        set(&mut h, |c| {
            c.line_spacing = 1.6;
            c.heading_spacing = 1.5;
            c.list_spacing = 1.4;
        });
        let after = top(&mut h);
        shot(&mut h, &format!("spacing_top_line_{view:?}"));
        assert!(
            (after - before).abs() <= 2.0,
            "{view:?}: top line {before} -> {after}"
        );
    }
}

fn click(h: &mut H, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    settle(h);
}

fn caret(h: &mut H, p: &std::path::Path) -> (usize, usize) {
    let text = st(h).docs.get(p).expect("doc").text.clone();
    let c = st(h)
        .tabs
        .active_tab()
        .and_then(|t| t.cursor.clone())
        .expect("caret");
    let at = c.start.min(text.len());
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    (text[..at].matches('\n').count(), at - line_start)
}

#[test]
fn clicks_land_on_the_clicked_line_with_wide_spacing() {
    for view in [ViewMode::Source, ViewMode::Live] {
        let (_fx, mut h, path) = open(&mixed_note(), view);
        set(&mut h, |c| {
            c.line_spacing = 2.0;
            c.heading_spacing = 1.5;
            c.list_spacing = 2.5;
        });
        let editor = h.get_by_label("Note editor").rect();
        let base = {
            click(&mut h, editor.left_top() + egui::vec2(200.0, 1.0));
            caret(&mut h, &path)
        };
        assert_eq!(base.0, 0, "{view:?}: a click at the top is on line 0");
        for line in [2usize, 4, 5, 7, 9] {
            let p = pane(&mut h, false);
            let mid = (p.map.y_for_line(line as f32) + p.map.y_for_line(line as f32 + 1.0)) / 2.0;
            let y0 = p.map.y_for_line(0.0);
            click(
                &mut h,
                egui::pos2(
                    editor.left() + 200.0,
                    editor.top() + 1.0 + mid - y0 - p.offset,
                ),
            );
            let (l, col) = caret(&mut h, &path);
            assert_eq!(l, line, "{view:?}: the click lands on line {line}");
            assert!(
                col > 2,
                "{view:?}: inside the line, not at its start: {col}"
            );
        }
        shot(&mut h, &format!("spacing_click_{view:?}"));
    }
}

#[test]
fn code_lines_keep_the_body_spacing_in_the_editor() {
    let text = "```\n# not a heading\n- not a list\n```\n\n# Real\n\n- real\n- list\n";
    let (_fx, mut h, _) = open(text, ViewMode::Source);
    let ys = |h: &mut H| [1, 2, 3, 5, 6, 7, 8].map(|l| y_of(h, false, l));
    let base = ys(&mut h);
    set(&mut h, |c| {
        c.heading_spacing = 2.0;
        c.list_spacing = 2.0;
    });
    let now = ys(&mut h);
    shot(&mut h, "spacing_code_lines");
    let gap = |y: [f32; 7], a: usize| y[a + 1] - y[a];
    for (a, grows) in [(0, false), (1, false), (3, true), (5, true)] {
        assert_eq!(
            gap(now, a) > gap(base, a) + 5.0,
            grows,
            "row {a}: {base:?} -> {now:?}"
        );
    }
}

#[test]
fn a_setext_title_gets_heading_spacing_in_the_editor() {
    let text = "Title\n=====\n\nplain\n\nnext\n";
    let (_fx, mut h, _) = open(text, ViewMode::Source);
    let base = [1, 3, 5].map(|l| y_of(&mut h, false, l));
    set(&mut h, |c| c.heading_spacing = 2.0);
    let now = [1, 3, 5].map(|l| y_of(&mut h, false, l));
    assert!(now[0] > base[0] + 5.0, "{base:?} -> {now:?}");
    assert!(
        ((now[2] - now[1]) - (base[2] - base[1])).abs() < 1.0,
        "{base:?} -> {now:?}"
    );
}

#[test]
fn spacing_is_a_gap_above_a_wrapped_item_not_a_taller_row() {
    let long = "word ".repeat(120);
    let text = format!("# Head {long}\n\n- {long}\n- b\n\nend\n");
    for (view, preview) in [(ViewMode::Source, false), (ViewMode::Preview, true)] {
        let (_fx, mut h, _) = open(&text, view);
        h.set_size(egui::vec2(700.0, 900.0));
        settle(&mut h);
        let d = |h: &mut H| {
            let y = [0, 2, 3, 4].map(|l| y_of(h, preview, l));
            (y[1] - y[0], y[3] - y[2], y[2] - y[1])
        };
        let (h1, l1, item1) = d(&mut h);
        set(&mut h, |c| {
            c.heading_spacing = 2.0;
            c.list_spacing = 2.0;
        });
        let (h2, l2, item2) = d(&mut h);
        shot(&mut h, &format!("spacing_wrapped_{view:?}"));
        eprintln!(
            "{view:?}: heading {h1} -> {h2}, item {item1} -> {item2}, one-row item {l1} -> {l2}"
        );
        let row = l1;
        assert!(
            item2 - item1 < 1.5 * row,
            "{view:?}: item {item1} -> {item2}, row {row}"
        );
        assert!(
            item2 - item1 > 0.5 * row,
            "{view:?}: item {item1} -> {item2}, row {row}"
        );
        assert!(h2 - h1 < 0.6 * h1, "{view:?}: heading {h1} -> {h2}");
    }
}

#[test]
fn big_notes_get_heading_and_list_spacing() {
    let mut text = String::new();
    while text.len() < 400 * 1024 {
        text.push_str("# Heading\n\nplain line of text\n\n- item\n- item\n\n");
    }
    let (_fx, mut h, _) = open(&text, ViewMode::Source);
    let ys = |h: &mut H| [1, 3, 5].map(|l| y_of(h, false, l));
    let base = ys(&mut h);
    set(&mut h, |c| {
        c.heading_spacing = 2.0;
        c.list_spacing = 2.0;
    });
    let now = ys(&mut h);
    assert!(now[0] > base[0] + 5.0, "heading: {base:?} -> {now:?}");
    assert!(
        now[2] - now[1] > base[2] - base[1] + 5.0,
        "list: {base:?} -> {now:?}"
    );
}

#[test]
fn wrapped_rows_can_use_their_own_spacing() {
    let long = "word ".repeat(120);
    let text = format!("{long}\n\nshort\n\nend\n");
    let (_fx, mut h, path) = open(&text, ViewMode::Source);
    h.set_size(egui::vec2(700.0, 900.0));
    settle(&mut h);
    set(&mut h, |c| c.line_spacing = 2.0);
    let d = |h: &mut H| {
        let y = [0, 2, 4].map(|l| y_of(h, false, l));
        (y[1] - y[0], y[2] - y[1])
    };
    let (wrapped_same, single_same) = d(&mut h);
    set(&mut h, |c| {
        c.wrap_same_spacing = false;
        c.wrap_line_spacing = 1.0;
    });
    let (wrapped, single) = d(&mut h);
    shot(&mut h, "spacing_wrapped_rows_own");
    let row = single_same / 4.0;
    let rows = ((wrapped_same - 2.0 * row) / (2.0 * row)).round();
    assert!(rows >= 3.0, "the long line wraps: {rows} rows");
    assert!(
        (single - single_same).abs() < 1.0,
        "separate lines keep their spacing: {single_same} -> {single}"
    );
    let want = (rows - 1.0) * row + 4.0 * row;
    assert!(
        (wrapped - want).abs() < 0.05 * want,
        "wrapped rows use the wrapped spacing: {wrapped_same} -> {wrapped}, want {want} (row {row})"
    );

    let id = st(&mut h).tabs.active_tab().expect("tab").id;
    let rect = |h: &mut H, b: usize| st(h).ui.editor.caret_rect(id, b).expect("caret rect");
    let first = rect(&mut h, 10);
    let second = (0..long.len())
        .map(|b| rect(&mut h, b))
        .find(|r| r.center().y > first.center().y + 4.0)
        .expect("a second row");
    assert!(
        (second.center().y - first.center().y - row).abs() < 2.0,
        "rows of the wrapped line are one font row apart: {first:?} {second:?}"
    );
    click(&mut h, egui::pos2(first.left() + 2.0, second.center().y));
    let (l, col) = caret(&mut h, &path);
    let at = rect(&mut h, col);
    assert!(
        l == 0 && (at.center().y - second.center().y).abs() < 2.0,
        "a click on the second row lands there: line {l}, col {col}, {at:?}"
    );
    h.key_press(egui::Key::ArrowUp);
    settle(&mut h);
    let (l, up) = caret(&mut h, &path);
    assert!(
        l == 0 && (rect(&mut h, up).center().y - first.center().y).abs() < 2.0,
        "Up goes to the first row: line {l}, col {up}"
    );
    h.key_press(egui::Key::ArrowDown);
    settle(&mut h);
    let (l, down) = caret(&mut h, &path);
    assert!(
        l == 0 && (rect(&mut h, down).center().y - second.center().y).abs() < 2.0,
        "Down goes back to the second row: line {l}, col {down}"
    );
}

#[test]
fn a_wider_wrapped_spacing_never_spreads_separate_lines() {
    let text = "one\n\ntwo\n\nthree\n";
    let (_fx, mut h, _) = open(text, ViewMode::Source);
    let ys = |h: &mut H| [0, 2, 4].map(|l| y_of(h, false, l));
    let base = ys(&mut h);
    set(&mut h, |c| {
        c.wrap_same_spacing = false;
        c.wrap_line_spacing = 2.0;
    });
    let now = ys(&mut h);
    assert!(
        (now[2] - now[0] - (base[2] - base[0])).abs() < 1.0,
        "wrapped spacing 2 over line spacing 1 keeps the lines: {base:?} -> {now:?}"
    );
}

#[test]
fn the_caret_on_an_empty_line_sits_where_typed_text_will_be() {
    let text = "one\n\nx\n\nend\n";
    let (_fx, mut h, _) = open(text, ViewMode::Source);
    set(&mut h, |c| {
        c.line_spacing = 2.0;
        c.wrap_same_spacing = false;
        c.wrap_line_spacing = 1.0;
    });
    let id = st(&mut h).tabs.active_tab().expect("tab").id;
    let rect = |h: &mut H, b: usize| st(h).ui.editor.caret_rect(id, b).expect("caret rect");
    let (empty, typed) = (rect(&mut h, 4), rect(&mut h, 5));
    let rows = y_of(&mut h, false, 2) - y_of(&mut h, false, 1);
    assert!(
        (typed.center().y - empty.center().y - rows).abs() < 1.0,
        "empty line caret {empty:?}, text caret {typed:?}, rows {rows} apart"
    );
    assert!((empty.height() - typed.height()).abs() < 1.0);
}

use crate::common::*;
use iron_sheets::command::Command;
use iron_sheets_app_core::scrollsync::PaneScroll;
use iron_sheets_core::config::ViewMode;
use std::time::{Duration, Instant};

type H = egui_kittest::Harness<'static, Slot>;

fn st(h: &mut H) -> &mut iron_sheets::state::AppState {
    &mut h.state_mut().app().state
}

fn note(typ: bool) -> String {
    (0..200)
        .map(|i| {
            if typ {
                format!("= Heading {i}\n\nParagraph {i} with some words to fill the line.\n\n")
            } else {
                format!("## Heading {i}\n\nParagraph {i} with some words to fill the line.\n\n")
            }
        })
        .collect()
}

fn open(typ: bool, view: ViewMode) -> (Fx, H) {
    let fx = Fx::new();
    let path = fx.notes().join(if typ { "Long.typ" } else { "Long.md" });
    std::fs::write(&path, note(typ)).expect("write");
    let mut h = harness_dt(fx.opts(vec![fx.notes()]), 1.0 / 60.0);
    h.set_size(egui::vec2(1100.0, 720.0));
    st(&mut h).commands.push(Command::OpenPath {
        path,
        new_tab: true,
        line: None,
    });
    st(&mut h).commands.push(Command::SetViewMode(view));
    settle(&mut h);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(60) && !maps_ready(&mut h, view) {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        maps_ready(&mut h, view),
        "{view:?} typ={typ}: panes laid out"
    );
    (fx, h)
}

fn panes(view: ViewMode) -> &'static [bool] {
    match view {
        ViewMode::Split => &[false, true],
        ViewMode::Preview => &[true],
        _ => &[false],
    }
}

fn pane(h: &mut H, preview: bool) -> PaneScroll {
    let t = st(h).tabs.active_tab().expect("tab");
    if preview {
        t.preview_scroll.clone()
    } else {
        t.editor_scroll.clone()
    }
}

fn maps_ready(h: &mut H, view: ViewMode) -> bool {
    panes(view).iter().all(|&p| !pane(h, p).map.is_empty())
}

fn top(h: &mut H, preview: bool) -> f32 {
    let p = pane(h, preview);
    p.map.line_for_y(p.offset)
}

fn scroll_to_line(h: &mut H, view: ViewMode, line: f32) {
    for &p in panes(view) {
        let y = pane(h, p).map.y_for_line(line);
        let t = st(h).tabs.active_tab_mut().expect("tab");
        if p {
            t.preview_scroll.force = Some(y);
        } else {
            t.editor_scroll.force = Some(y);
        }
    }
    settle(h);
    for _ in 0..30 {
        h.step();
    }
}

fn run(h: &mut H, how: &str) {
    match how {
        "ctrl+=" => h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Equals),
        "ctrl+-" => h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Minus),
        _ => {
            h.event(egui::Event::PointerMoved(egui::pos2(300.0, 300.0)));
            h.event(egui::Event::Zoom(1.5));
        }
    }
    for _ in 0..60 {
        h.step();
    }
    settle(h);
}

fn check(typ: bool, view: ViewMode, bad: &mut Vec<String>) {
    let (_fx, mut h) = open(typ, view);
    scroll_to_line(&mut h, view, 120.0);
    for how in ["ctrl+=", "ctrl+-", "ctrl+wheel"] {
        let before: Vec<f32> = panes(view).iter().map(|&p| top(&mut h, p)).collect();
        assert!(
            before.iter().all(|l| *l > 60.0),
            "{view:?} typ={typ}: scrolled down first: {before:?}"
        );
        run(&mut h, how);
        let after: Vec<f32> = panes(view).iter().map(|&p| top(&mut h, p)).collect();
        if before.iter().zip(&after).any(|(b, a)| (a - b).abs() > 3.0) {
            bad.push(format!(
                "{view:?} typ={typ} {how}: top line {before:?} -> {after:?}"
            ));
            scroll_to_line(&mut h, view, 120.0);
        }
    }
    shot(
        &mut h,
        &format!("zoom_anchor_{}_{view:?}", if typ { "typ" } else { "md" }),
    );
}

#[test]
fn zoom_keeps_the_top_line_in_markdown_views() {
    let mut bad = Vec::new();
    for view in [ViewMode::Source, ViewMode::Split, ViewMode::Preview] {
        check(false, view, &mut bad);
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[cfg(feature = "typst")]
#[test]
fn zoom_keeps_the_top_line_in_typst_views() {
    let mut bad = Vec::new();
    for view in [ViewMode::Source, ViewMode::Split, ViewMode::Preview] {
        check(true, view, &mut bad);
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

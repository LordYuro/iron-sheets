use crate::common::*;
use egui::Event;
use egui_kittest::Harness;
use iron_sheets::command::Command;
use iron_sheets::state::AppState;
use iron_sheets_core::config::ViewMode;

type H = Harness<'static, Slot>;

const EDITOR_X: f32 = 300.0;
const PREVIEW_X: f32 = 850.0;

fn st(h: &mut H) -> &mut AppState {
    &mut h.state_mut().app().state
}

fn quiet(h: &mut H) {
    settle(h);
    wait_quiet_frames(h, 3);
}

fn wait_map(h: &mut H, preview: bool) {
    let t0 = std::time::Instant::now();
    while t0.elapsed() < std::time::Duration::from_secs(20) {
        let t = st(h).tabs.active_tab().expect("tab");
        let p = if preview {
            &t.preview_scroll
        } else {
            &t.editor_scroll
        };
        if !p.map.is_empty() && p.restore_line.is_none_or(|_| !p.restore_y.is_nan()) {
            break;
        }
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    quiet(h);
}

fn top_line(h: &mut H, preview: bool) -> f32 {
    let t = st(h).tabs.active_tab().expect("tab");
    let p = if preview {
        &t.preview_scroll
    } else {
        &t.editor_scroll
    };
    assert!(!p.map.is_empty(), "pane has a line map");
    p.map.line_for_y(p.offset)
}

fn wheel(h: &mut H, x: f32, ticks: i32) {
    h.event(Event::PointerMoved(egui::pos2(x, 400.0)));
    h.step();
    for _ in 0..ticks.abs() {
        h.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -300.0 * ticks.signum() as f32),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        h.step();
    }
    h.event(Event::PointerMoved(egui::pos2(x, 690.0)));
    quiet(h);
}

fn long_note() -> String {
    let mut text = String::new();
    for i in 0..150 {
        text.push_str(&format!("## Part {i}\n\nSome words for part {i}.\n\n"));
        if i % 7 == 0 {
            text.push_str("![[pic.png]]\n\n");
        }
    }
    text
}

fn name(m: ViewMode) -> &'static str {
    match m {
        ViewMode::Source => "source",
        ViewMode::Live => "live",
        ViewMode::Preview => "preview",
        ViewMode::Split => "split",
    }
}

fn walk_every_switch(sync: bool) {
    use ViewMode::*;
    let fx = Fx::new();
    std::fs::copy(fx.journal().join("picture.png"), fx.notes().join("pic.png")).expect("copy");
    let a = fx.notes().join("Long.md");
    std::fs::write(&a, long_note()).expect("write");
    let mut opts = fx.opts(vec![fx.notes()]);
    opts.config.default_view = Source;
    opts.config.sync_scroll = sync;
    let mut h = harness(opts);
    h.set_size(egui::vec2(1100.0, 700.0));
    st(&mut h).commands.push(Command::OpenPath {
        path: a,
        new_tab: false,
        line: None,
    });
    quiet(&mut h);
    let order = [
        Source, Live, Preview, Split, Source, Preview, Live, Split, Live, Source, Split, Preview,
        Source,
    ];
    let mut ticks = -1;
    let mut left_split: Option<(f32, f32)> = None;
    for (k, pair) in order.windows(2).enumerate() {
        let (from, to) = (pair[0], pair[1]);
        let tag = format!("sync={sync} {}->{}", name(from), name(to));
        ticks = if ticks > 0 { -3 } else { 7 };
        if from == Split {
            wheel(&mut h, EDITOR_X, ticks);
            if !sync {
                wheel(&mut h, PREVIEW_X, if ticks > 0 { 4 } else { -1 });
            }
        } else {
            wheel(&mut h, 500.0, ticks);
        }
        let (e0, p0) = match from {
            Split => (top_line(&mut h, false), top_line(&mut h, true)),
            Preview => (f32::NAN, top_line(&mut h, true)),
            _ => (top_line(&mut h, false), f32::NAN),
        };
        assert!(
            e0.max(p0) > 20.0,
            "{tag}: scrolled into the middle ({e0}, {p0})"
        );
        let kept = match (from, to) {
            (Split, Source) => e0,
            (Split, _) => p0,
            (Preview, _) => p0,
            _ => e0,
        };
        let mem = left_split.filter(|_| !sync && to == Split);
        let own = |preview: bool| match mem {
            Some((e, _)) if !preview && from == Preview => e,
            Some((_, p)) if preview && from != Preview => p,
            _ => kept,
        };
        if from == Split {
            left_split = Some((e0, p0));
        }
        st(&mut h).commands.push(Command::SetViewMode(to));
        quiet(&mut h);
        shot(
            &mut h,
            &format!("view-switch-{sync}-{k:02}-{}-{}", name(from), name(to)),
        );
        let panes: &[bool] = match to {
            Split => &[false, true],
            Preview => &[true],
            _ => &[false],
        };
        for &preview in panes {
            let now = top_line(&mut h, preview);
            let want = own(preview);
            assert!(
                (now - want).abs() <= 1.0,
                "{tag}: {} pane at line {now}, want {want} (editor {e0}, preview {p0})",
                if preview { "preview" } else { "editor" }
            );
        }
    }
}

#[test]
fn every_view_switch_keeps_the_top_line_with_sync_scroll() {
    walk_every_switch(true);
}

#[test]
fn every_view_switch_keeps_the_top_line_without_sync_scroll() {
    walk_every_switch(false);
}

#[test]
fn back_after_creating_a_note_restores_both_split_panes() {
    let fx = Fx::new();
    std::fs::copy(fx.journal().join("picture.png"), fx.notes().join("pic.png")).expect("copy");
    let a = fx.notes().join("Long.md");
    std::fs::write(&a, long_note()).expect("write");
    let mut opts = fx.opts(vec![fx.notes()]);
    opts.config.default_view = ViewMode::Split;
    let mut h = harness(opts);
    h.set_size(egui::vec2(1100.0, 700.0));
    st(&mut h).commands.push(Command::OpenPath {
        path: a.clone(),
        new_tab: false,
        line: None,
    });
    quiet(&mut h);
    wheel(&mut h, EDITOR_X, 8);
    let (e0, p0) = (top_line(&mut h, false), top_line(&mut h, true));
    assert!(e0 > 20.0 && p0 > 20.0, "scrolled ({e0}, {p0})");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
    settle(&mut h);
    h.event(Event::Text("Fresh".into()));
    settle(&mut h);
    h.key_press(egui::Key::Enter);
    quiet(&mut h);
    let fresh = fx.notes().join("Fresh.md");
    assert_eq!(st(&mut h).tabs.active_path(), Some(fresh.as_path()));
    st(&mut h).commands.push(Command::HistoryBack);
    quiet(&mut h);
    shot(&mut h, "view-switch-back-after-new-note");
    assert_eq!(st(&mut h).tabs.active_path(), Some(a.as_path()));
    let (e1, p1) = (top_line(&mut h, false), top_line(&mut h, true));
    assert!(
        (e1 - e0).abs() <= 1.0 && (p1 - p0).abs() <= 1.0,
        "Back shows editor {e1} / preview {p1}, left at {e0} / {p0}"
    );
}

#[cfg(feature = "typst")]
fn typst_note(h_fx: &Fx) -> std::path::PathBuf {
    let a = h_fx.notes().join("Long.typ");
    let text: String = (0..120)
        .map(|i| format!("= Part {i}\n\nSome words for part {i}.\n\n"))
        .collect();
    std::fs::write(&a, text).expect("write");
    a
}

#[cfg(all(feature = "pdf", feature = "pdf-view"))]
#[test]
fn a_page_key_in_the_typst_preview_ends_the_held_line() {
    let fx = Fx::new();
    let a = typst_note(&fx);
    let mut opts = fx.opts(vec![fx.notes()]);
    opts.config.default_view = ViewMode::Source;
    let mut h = harness(opts);
    h.set_size(egui::vec2(1100.0, 700.0));
    st(&mut h).commands.push(Command::OpenPath {
        path: a,
        new_tab: false,
        line: None,
    });
    quiet(&mut h);
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Source));
    wait_map(&mut h, false);
    wheel(&mut h, 500.0, 8);
    let src = top_line(&mut h, false);
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Preview));
    wait_map(&mut h, true);
    h.event(Event::PointerMoved(egui::pos2(600.0, 400.0)));
    h.key_press(egui::Key::PageDown);
    quiet(&mut h);
    let paged = top_line(&mut h, true);
    assert!(
        paged > src + 3.0,
        "PageDown turned the page: {src} -> {paged}"
    );
    h.set_size(egui::vec2(900.0, 700.0));
    quiet(&mut h);
    let after = top_line(&mut h, true);
    assert!(
        (after - src).abs() > 3.0,
        "the preview stays past the restored line {src} after a resize: {paged} -> {after}"
    );
}

#[cfg(feature = "typst")]
#[test]
fn a_typst_note_keeps_the_top_line_between_source_and_preview() {
    let fx = Fx::new();
    let a = typst_note(&fx);
    let mut opts = fx.opts(vec![fx.notes()]);
    opts.config.default_view = ViewMode::Source;
    let mut h = harness(opts);
    h.set_size(egui::vec2(1100.0, 700.0));
    st(&mut h).commands.push(Command::OpenPath {
        path: a,
        new_tab: false,
        line: None,
    });
    quiet(&mut h);
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Source));
    wait_map(&mut h, false);
    wheel(&mut h, 500.0, 8);
    let src = top_line(&mut h, false);
    assert!(src > 20.0, "scrolled into the note: {src}");
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Preview));
    wait_map(&mut h, true);
    let pv = top_line(&mut h, true);
    shot(&mut h, "view-switch-typ-preview");
    assert!(
        (pv - src).abs() <= 1.5,
        "preview at {pv}, source was at {src}"
    );
    wheel(&mut h, 600.0, 5);
    let pv = top_line(&mut h, true);
    assert!(
        (pv - src).abs() > 5.0,
        "the preview scrolled on: {src} -> {pv}"
    );
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Source));
    wait_map(&mut h, false);
    shot(&mut h, "view-switch-typ-source");
    let back = top_line(&mut h, false);
    assert!(
        (back - pv).abs() <= 1.5,
        "source at {back}, preview was at {pv}"
    );
}

#[test]
fn leaving_a_narrow_split_keeps_the_editor_line() {
    let fx = Fx::new();
    std::fs::copy(fx.journal().join("picture.png"), fx.notes().join("pic.png")).expect("copy");
    let a = fx.notes().join("Long.md");
    std::fs::write(&a, long_note()).expect("write");
    let mut opts = fx.opts(vec![fx.notes()]);
    opts.config.default_view = ViewMode::Preview;
    let mut h = harness(opts);
    h.set_size(egui::vec2(1100.0, 700.0));
    st(&mut h).commands.push(Command::OpenPath {
        path: a,
        new_tab: false,
        line: None,
    });
    quiet(&mut h);
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Preview));
    wait_map(&mut h, true);
    wheel(&mut h, 500.0, 10);
    let p0 = top_line(&mut h, true);
    h.set_size(egui::vec2(420.0, 700.0));
    quiet(&mut h);
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Split));
    wait_map(&mut h, false);
    wheel(&mut h, 300.0, -4);
    let e0 = top_line(&mut h, false);
    assert!(
        (e0 - p0).abs() > 10.0 && e0 > 5.0,
        "the editor moved away from the preview line ({p0} -> {e0})"
    );
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Preview));
    wait_map(&mut h, true);
    shot(&mut h, "view-switch-narrow-split-to-preview");
    let now = top_line(&mut h, true);
    assert!(
        (now - e0).abs() <= 1.0,
        "preview at {now}, want the editor line {e0} (stale preview {p0})"
    );
}

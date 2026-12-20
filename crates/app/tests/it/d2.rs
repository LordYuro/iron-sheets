use crate::common::*;
use egui_kittest::{Harness, kittest::Queryable};
use iron_sheets::command::Command;
use iron_sheets_core::config::{ThemePref, ViewMode};
use std::time::Duration;

type H = Harness<'static, Slot>;

const NOTE: &str = "# D2\n\n```d2\ndirection: right\nserver: Web Server\ndb: Database {shape: cylinder}\nserver -> db: queries\n```\n\n```mermaid\nflowchart LR\n  A[Mermaid] --> B[Next]\n```\n\n```diagram\ndirection: right\nclient -> server: stays code\n```\n\n```d2\nx: {\n```\n";

fn open(theme: ThemePref, d2: bool) -> (Fx, H) {
    open_note(NOTE, theme, d2, |h| heights(h).len() == 5)
}

fn open_note(note: &str, theme: ThemePref, d2: bool, ready: fn(&mut H) -> bool) -> (Fx, H) {
    open_with(note, theme, d2, true, ready)
}

fn open_with(
    note: &str,
    theme: ThemePref,
    d2: bool,
    animations: bool,
    ready: fn(&mut H) -> bool,
) -> (Fx, H) {
    let fx = Fx::new();
    let p = fx.notes().join("D.md");
    std::fs::write(&p, note).expect("write");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.animations = animations;
    o.config.theme = theme;
    o.config.render_d2 = d2;
    let mut h = harness_dt(o, 0.05);
    let st = &mut h.state_mut().app().state;
    st.commands.push(Command::OpenPath {
        path: p,
        new_tab: true,
        line: None,
    });
    st.commands.push(Command::SetViewMode(ViewMode::Preview));
    for _ in 0..300 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
        if ready(&mut h) && background_work(&mut h).is_empty() {
            break;
        }
    }
    for _ in 0..5 {
        h.step();
    }
    (fx, h)
}

fn heights(h: &mut H) -> Vec<f32> {
    let mut v: Vec<_> = h
        .state_mut()
        .app()
        .state
        .ui
        .md_preview
        .block_rects
        .iter()
        .map(|(i, r)| (*i, r.height()))
        .collect();
    v.sort_by_key(|(i, _)| *i);
    v.into_iter().map(|(_, h)| h).collect()
}

fn count(h: &mut H, label: &str) -> usize {
    let st = &mut h.state_mut().app().state;
    st.ui
        .md_preview
        .hits
        .iter()
        .filter(|(_, l)| l == label)
        .count()
}

#[test]
fn d2_fences_render_a_diagram_fence_stays_code_and_a_broken_one_shows_its_error() {
    let (_fx, mut h) = open(ThemePref::Dark, true);
    let hs = heights(&mut h);
    shot(&mut h, "d2-dark");
    assert_eq!(hs.len(), 5, "{hs:?}");
    assert!(hs[1] > 100.0 && hs[2] > 40.0, "two diagrams: {hs:?}");
    let (_fx2, mut off) = open(ThemePref::Dark, false);
    let hs_off = heights(&mut off);
    shot(&mut off, "d2-off");
    assert!(
        (hs[3] - hs_off[3]).abs() < 1.0,
        "```diagram is a code block either way: {hs:?} vs {hs_off:?}"
    );
    assert!(
        hs[4] > hs_off[4] + 8.0,
        "the broken block carries its error: {hs:?} vs {hs_off:?}"
    );
    assert_eq!(count(&mut h, "diagram"), 2);
    assert!(
        count(&mut h, "diagram-text") >= 5,
        "labels are text: {}",
        count(&mut h, "diagram-text")
    );
}

#[test]
fn without_the_setting_d2_fences_are_code_and_mermaid_still_renders() {
    let (_fx, mut off) = open(ThemePref::Light, false);
    let hs = heights(&mut off);
    assert_eq!(hs.len(), 5, "{hs:?}");
    assert_eq!(count(&mut off, "diagram"), 1);
    let (_fx2, mut on) = open(ThemePref::Light, true);
    shot(&mut on, "d2-light");
    let on_hs = heights(&mut on);
    assert_eq!(count(&mut on, "diagram"), 2);
    assert!(
        hs[1] < on_hs[1] && (hs[2] - on_hs[2]).abs() < 1.0,
        "the d2 block is code, the Mermaid block the same picture: {hs:?} vs {on_hs:?}"
    );
}

const BOARDS: &str = "# Boards\n\n```d2\na -> b: {style.animated: true}\nlayers: {\n  detail: {\n    x -> y -> z\n  }\n}\nsteps: {\n  one: { s1; s2 }\n}\n```\n\n";

fn repaint_delay(h: &H) -> Duration {
    h.output()
        .viewport_output
        .values()
        .map(|v| v.repaint_delay)
        .min()
        .unwrap_or(Duration::MAX)
}

fn until(h: &mut H, what: &str, cond: impl Fn(&mut H) -> bool) {
    for _ in 0..300 {
        h.step();
        if cond(h) && background_work(h).is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out: {what}");
}

#[test]
fn animated_edges_move_only_while_shown_and_the_bar_switches_boards() {
    let filler: String = (0..120).map(|i| format!("line {i}\n\n")).collect();
    let note = format!("{BOARDS}{filler}");
    let (_fx, mut h) = open_note(&note, ThemePref::Light, true, |h| {
        count(h, "diagram-text") == 2
    });
    assert_eq!(count(&mut h, "diagram"), 1);
    assert_eq!(
        count(&mut h, "diagram-board-1"),
        1,
        "the board bar is shown"
    );
    h.step();
    assert!(
        repaint_delay(&h) <= Duration::from_millis(40),
        "the animated edge moves: {:?}",
        repaint_delay(&h)
    );
    shot(&mut h, "d2-animated-root");
    for _ in 0..3 {
        h.step();
    }
    shot(&mut h, "d2-animated-later");
    h.get_by_label("Next board").click();
    until(&mut h, "the detail layer", |h| {
        count(h, "diagram-text") == 3
    });
    shot(&mut h, "d2-board-detail");
    h.get_by_label("Next board").click();
    until(&mut h, "the first step", |h| count(h, "diagram-text") == 4);
    shot(&mut h, "d2-board-step");
    h.get_by_label("Previous board").click();
    until(&mut h, "the detail layer again", |h| {
        count(h, "diagram-text") == 3
    });
    h.get_by_label("Previous board").click();
    until(&mut h, "back to the main board", |h| {
        count(h, "diagram-text") == 2
    });
    h.state_mut()
        .app()
        .state
        .tabs
        .active_tab_mut()
        .expect("tab")
        .preview_scroll
        .force = Some(1.0e6);
    until(&mut h, "scrolled away", |h| count(h, "diagram") == 0);
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(50));
        h.step();
    }
    assert!(
        repaint_delay(&h) > Duration::from_millis(40),
        "no animation repaints off screen: {:?}",
        repaint_delay(&h)
    );
}

#[test]
fn with_animations_off_the_dashes_stand_still() {
    let (_fx, mut h) = open_with(BOARDS, ThemePref::Light, true, false, |h| {
        count(h, "diagram-text") == 2
    });
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(50));
        h.step();
    }
    assert!(
        repaint_delay(&h) > Duration::from_millis(40),
        "no animation repaints: {:?}",
        repaint_delay(&h)
    );
    shot(&mut h, "d2-animated-off");
}

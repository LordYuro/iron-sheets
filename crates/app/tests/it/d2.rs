use crate::common::*;
use egui_kittest::Harness;
use iron_sheets::command::Command;
use iron_sheets_core::config::{ThemePref, ViewMode};
use std::time::Duration;

type H = Harness<'static, Slot>;

const NOTE: &str = "# D2\n\n```d2\ndirection: right\nserver: Web Server\ndb: Database {shape: cylinder}\nserver -> db: queries\n```\n\n```mermaid\nflowchart LR\n  A[Mermaid] --> B[Next]\n```\n\n```diagram\ndirection: right\nclient -> server: stays code\n```\n\n```d2\nx: {\n```\n";

fn open(theme: ThemePref, d2: bool) -> (Fx, H) {
    let fx = Fx::new();
    let p = fx.notes().join("D.md");
    std::fs::write(&p, NOTE).expect("write");
    let mut o = fx.opts(vec![fx.notes()]);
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
        if heights(&mut h).len() == 5 && background_work(&mut h).is_empty() {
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

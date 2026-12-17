use super::own_editor::{H, own_opts, st};
use crate::common::*;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2};
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;
use iron_sheets_core::config::{ThemePref, ViewMode};
use std::time::Duration;

const LINES: usize = 600;

fn open(fx: &Fx, on: bool, mode: ViewMode) -> H {
    open_dt(fx, on, mode, 0.25)
}

fn open_dt(fx: &Fx, on: bool, mode: ViewMode, dt: f32) -> H {
    let text: String = (0..LINES)
        .map(|i| match i % 7 {
            0 => format!("## Section {i}\n"),
            3 => format!("    indented `code` {i} and **bold**\n"),
            _ => format!("Line {i} with a few words and a [[Link]]\n"),
        })
        .collect();
    open_text(fx, &text, on, mode, dt)
}

fn open_text(fx: &Fx, text: &str, on: bool, mode: ViewMode, dt: f32) -> H {
    let p = fx.notes().join("Mini.md");
    std::fs::write(&p, text).expect("write note");
    let mut o = own_opts(fx);
    o.config.sidebar_visible = false;
    o.config.theme = ThemePref::Light;
    o.config.minimap = on;
    let mut h = harness_dt(o, dt);
    h.set_size(egui::vec2(900.0, 520.0));
    st(&mut h).indexer.wait_idle(Duration::from_secs(10));
    st(&mut h).commands.push(Command::OpenPath {
        path: p,
        new_tab: true,
        line: None,
    });
    st(&mut h).commands.push(Command::SetViewMode(mode));
    settle(&mut h);
    h
}

fn strip(h: &H) -> Rect {
    h.get_by_label("Minimap").rect()
}

fn scroll(h: &mut H) -> (f32, f32, f32) {
    let s = &st(h).tabs.active_tab().expect("tab").editor_scroll;
    (s.offset, s.viewport_h, s.content_h)
}

fn centre_line(h: &mut H) -> f32 {
    let (off, vh, ch) = scroll(h);
    (off + vh / 2.0) / (ch / LINES as f32)
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    h.step();
}

#[test]
fn minimap_strip_shows_only_when_on() {
    let fx = Fx::new();
    let h = open(&fx, false, ViewMode::Source);
    assert!(h.query_by_label("Minimap").is_none());
    for (mode, name) in [(ViewMode::Source, "source"), (ViewMode::Live, "live")] {
        let mut h = open(&fx, true, mode);
        let r = strip(&h);
        eprintln!("{name}: strip {r:?}");
        assert!((r.width() - 80.0).abs() < 1.0, "{r:?}");
        assert!(r.right() > 850.0 && r.height() > 300.0, "{r:?}");
        let _ = shot(&mut h, &format!("minimap_{name}"));
    }
}

#[test]
fn clicking_the_minimap_jumps_to_that_line() {
    let fx = Fx::new();
    let mut h = open(&fx, true, ViewMode::Source);
    assert_eq!(scroll(&mut h).0, 0.0);
    let r = strip(&h);
    let at = pos2(r.center().x, r.top() + 300.0);
    h.event(Event::PointerMoved(at));
    h.step();
    button(&mut h, at, true);
    button(&mut h, at, false);
    settle(&mut h);
    let line = centre_line(&mut h);
    eprintln!("clicked row 150, editor centre line {line:.1}");
    assert!((line - 150.0).abs() < 3.0, "centre line {line}");
    let _ = shot(&mut h, "minimap_clicked");
}

#[test]
fn dragging_the_slider_and_the_wheel_scroll_the_editor() {
    let fx = Fx::new();
    let mut h = open(&fx, true, ViewMode::Source);
    let r = strip(&h);
    let (from, to) = (
        pos2(r.center().x, r.top() + 4.0),
        pos2(r.center().x, r.top() + 104.0),
    );
    h.event(Event::PointerMoved(from));
    h.step();
    button(&mut h, from, true);
    for k in 1..=6 {
        h.event(Event::PointerMoved(from + (to - from) * (k as f32 / 6.0)));
        h.step();
    }
    button(&mut h, to, false);
    settle(&mut h);
    let (off, vh, ch) = scroll(&mut h);
    let slider = vh / (ch / LINES as f32) * 2.0;
    let track = (LINES as f32 * 2.0).min(r.height()) - slider;
    let want = 100.0 * (ch - vh) / track;
    eprintln!("dragged 100 px: offset {off:.0}, expected {want:.0}");
    assert!(
        (off - want).abs() < want * 0.05,
        "offset {off}, want {want}"
    );
    let _ = shot(&mut h, "minimap_dragged");
    h.event(Event::PointerMoved(r.center()));
    h.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -200.0),
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    settle(&mut h);
    let after = scroll(&mut h).0;
    eprintln!("wheel over the minimap: {off:.0} -> {after:.0}");
    assert!(after > off + 50.0, "{off} -> {after}");
}

#[test]
fn clicking_the_minimap_in_split_moves_the_preview_too() {
    let fx = Fx::new();
    let mut h = open(&fx, true, ViewMode::Split);
    h.set_size(egui::vec2(1500.0, 520.0));
    wait_background_idle(&mut h);
    let before = st(&mut h)
        .tabs
        .active_tab()
        .expect("tab")
        .preview_scroll
        .offset;
    let r = strip(&h);
    let at = pos2(r.center().x, r.top() + 300.0);
    h.event(Event::PointerMoved(at));
    h.step();
    button(&mut h, at, true);
    button(&mut h, at, false);
    settle(&mut h);
    let line = centre_line(&mut h);
    let t = st(&mut h).tabs.active_tab().expect("tab");
    let (p, ph) = (t.preview_scroll.offset, t.preview_scroll.content_h);
    eprintln!("split: editor centre line {line:.1}, preview {before:.0} -> {p:.0} of {ph:.0}");
    assert!((line - 150.0).abs() < 3.0, "centre line {line}");
    let frac = p / ph;
    assert!(
        frac > 0.15 && frac < 0.35,
        "preview at {frac:.2} of its height"
    );
    let _ = shot(&mut h, "minimap_split");
}

fn strip_pixels(h: &mut H) -> Vec<[u8; 4]> {
    let r = strip(h);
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
fn rows_recolour_at_once_when_an_edit_changes_later_lines() {
    use iron_sheets_app_core::editor::transaction::{Edit, Origin, Transaction};
    let fx = Fx::new();
    let mut h = open_dt(&fx, true, ViewMode::Source, 0.02);
    let path = st(&mut h).tabs.active_tab().expect("tab").path.clone();
    st(&mut h).commands.push(Command::Apply(
        path.clone(),
        Transaction {
            edits: vec![Edit {
                range: 0..0,
                insert: "```\n".to_string(),
            }],
            select: None,
            origin: Origin::Command,
        },
    ));
    for _ in 0..3 {
        h.step();
    }
    let first = strip_pixels(&mut h);
    for _ in 0..40 {
        h.step();
    }
    let settled = strip_pixels(&mut h);
    let changed = first.iter().zip(&settled).filter(|(a, b)| a != b).count();
    eprintln!("{changed} minimap pixels recoloured after the pause");
    let _ = shot(&mut h, "minimap_recoloured");
    assert!(changed < 20, "{changed}");
    let text = st(&mut h).docs.get(&path).expect("doc").text.clone();
    let fx2 = Fx::new();
    let mut fresh = open_text(&fx2, &text, true, ViewMode::Source, 0.02);
    let want = strip_pixels(&mut fresh);
    let off = first.iter().zip(&want).filter(|(a, b)| a != b).count();
    assert!(
        off < 20,
        "the first frame after the edit already looks like a fresh render: {off}"
    );
}

fn click_row(h: &mut H, y: f32) {
    let r = strip(h);
    let at = pos2(r.center().x, r.top() + y);
    h.event(Event::PointerMoved(at));
    h.step();
    button(h, at, true);
    button(h, at, false);
    settle(h);
}

#[test]
fn zoom_sets_the_row_height() {
    let fx = Fx::new();
    let mut h = open(&fx, true, ViewMode::Source);
    st(&mut h).config.minimap_zoom = 0.5;
    st(&mut h).touch_config();
    settle(&mut h);
    click_row(&mut h, 150.5);
    let line = centre_line(&mut h);
    let _ = shot(&mut h, "minimap_zoom");
    assert!((line - 150.0).abs() < 3.0, "centre line {line}");
}

#[test]
fn folded_sections_take_no_rows() {
    use iron_sheets_app_core::fold::FoldOp;
    let fx = Fx::new();
    let mut h = open(&fx, true, ViewMode::Source);
    st(&mut h).commands.push(Command::Fold(FoldOp::All));
    settle(&mut h);
    click_row(&mut h, 50.0 * 2.0 + 1.0);
    let _ = shot(&mut h, "minimap_folded");
    let s = &st(&mut h).tabs.active_tab().expect("tab").editor_scroll;
    let line = s.map.line_for_y(s.offset + s.viewport_h / 2.0);
    assert!((line - 350.0).abs() < 8.0, "centre line {line}");
}

#[test]
fn a_ruler_marks_matches_outside_the_visible_rows() {
    let fx = Fx::new();
    let mut h = open(&fx, true, ViewMode::Source);
    st(&mut h).config.minimap_zoom = 2.0;
    st(&mut h).touch_config();
    settle(&mut h);
    let r = strip(&h);
    let edge = |h: &mut H| {
        let ppp = h.ctx.pixels_per_point();
        let img = h.render().expect("render");
        let x = ((r.right() - 1.5) * ppp) as u32;
        let y0 = ((r.top() + r.height() * 0.9) * ppp) as u32;
        (y0..(r.bottom() * ppp) as u32)
            .map(|y| img.get_pixel(x, y).0)
            .collect::<Vec<_>>()
    };
    let before = edge(&mut h);
    st(&mut h).commands.push(Command::FindInNote);
    settle(&mut h);
    h.get_by_label("Find in note").type_text("Line 590 ");
    for _ in 0..10 {
        h.step();
    }
    settle(&mut h);
    st(&mut h)
        .tabs
        .active_tab_mut()
        .expect("tab")
        .editor_scroll
        .force = Some(0.0);
    settle(&mut h);
    assert_eq!(scroll(&mut h).0, 0.0);
    let after = edge(&mut h);
    let _ = shot(&mut h, "minimap_ruler");
    let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    assert!(
        changed > 0,
        "the match at line 590 shows at the bottom of the ruler"
    );
}

#[test]
fn ruler_marks_skip_folded_lines_like_the_rows() {
    use iron_sheets_app_core::fold::FoldOp;
    let fx = Fx::new();
    let mut text = String::from("# Top\n");
    for i in 0..400 {
        text.push_str(&format!("line {i}\n"));
    }
    text.push_str("# Tail\n");
    for i in 0..300 {
        text.push_str(&format!("tail {}\n", if i == 200 { "needle" } else { "x" }));
    }
    let p = fx.notes().join("Fold.md");
    std::fs::write(&p, &text).expect("write note");
    let mut o = own_opts(&fx);
    o.config.sidebar_visible = false;
    o.config.theme = ThemePref::Light;
    o.config.minimap = true;
    o.config.minimap_zoom = 2.0;
    let mut h = harness(o);
    h.set_size(egui::vec2(900.0, 520.0));
    st(&mut h).commands.push(Command::OpenPath {
        path: p.clone(),
        new_tab: true,
        line: None,
    });
    st(&mut h)
        .commands
        .push(Command::SetViewMode(ViewMode::Source));
    settle(&mut h);
    st(&mut h).commands.push(Command::Fold(FoldOp::At(p, 0)));
    settle(&mut h);
    let r = strip(&h);
    let pixels = |h: &mut H, from: f32, to: f32| {
        let ppp = h.ctx.pixels_per_point();
        let img = h.render().expect("render");
        let x = ((r.right() - 1.5) * ppp) as u32;
        let (a, b) = (
            ((r.top() + r.height() * from) * ppp) as u32,
            ((r.top() + r.height() * to) * ppp) as u32,
        );
        (a..b).map(|y| img.get_pixel(x, y).0).collect::<Vec<_>>()
    };
    let before = pixels(&mut h, 0.6, 0.74);
    st(&mut h).commands.push(Command::FindInNote);
    settle(&mut h);
    h.get_by_label("Find in note").type_text("needle");
    for _ in 0..10 {
        h.step();
    }
    settle(&mut h);
    st(&mut h)
        .tabs
        .active_tab_mut()
        .expect("tab")
        .editor_scroll
        .force = Some(0.0);
    settle(&mut h);
    let after = pixels(&mut h, 0.6, 0.74);
    let _ = shot(&mut h, "minimap_ruler_folded");
    let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    assert!(
        changed > 0,
        "the match on row 202 of 302 shows at two thirds of the ruler, not at its unit 602 of 702"
    );
}

#[test]
fn live_rows_follow_the_rendered_look() {
    let fx = Fx::new();
    let text: String = (0..80)
        .map(|i| format!("**bold {i}** and [[Link {i}]] then ~~gone~~ `code`\n\n"))
        .collect();
    let mut px = Vec::new();
    for mode in [ViewMode::Source, ViewMode::Live] {
        let p = fx.notes().join("Look.md");
        std::fs::write(&p, &text).expect("write note");
        let mut o = own_opts(&fx);
        o.config.sidebar_visible = false;
        o.config.theme = ThemePref::Light;
        o.config.minimap = true;
        let mut h = harness(o);
        h.set_size(egui::vec2(900.0, 520.0));
        st(&mut h).commands.push(Command::OpenPath {
            path: p,
            new_tab: true,
            line: None,
        });
        st(&mut h).commands.push(Command::SetViewMode(mode));
        settle(&mut h);
        px.push(strip_pixels(&mut h));
        let _ = shot(&mut h, &format!("minimap_look_{mode:?}"));
    }
    let changed = px[0].iter().zip(&px[1]).filter(|(a, b)| a != b).count();
    eprintln!("{changed} pixels differ between Source and Live");
    assert!(changed > 500, "{changed}");
}

use super::own_editor::{H, own_opts, st};
use crate::common::*;
use egui::Role;
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;
use iron_sheets_core::config::{ThemePref, ViewMode};
use std::time::Duration;

const NOTE: &str = "# Guides\n\n- one\n  - two\n    - three\n      more of three\n\t- tab child\n\n```rust\nfn f() {\n    if x {\n        y();\n    }\n}\n```\n\nplain\n";

fn open(fx: &Fx, mode: ViewMode, guides: bool) -> H {
    open_text(fx, NOTE, mode, guides)
}

fn open_text(fx: &Fx, text: &str, mode: ViewMode, guides: bool) -> H {
    let p = fx.notes().join("Guides.md");
    std::fs::write(&p, text).expect("write note");
    let mut o = own_opts(fx);
    o.config.sidebar_visible = false;
    o.config.theme = ThemePref::Light;
    o.config.indent_guides = guides;
    let mut h = harness(o);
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

fn editor_pixels(h: &mut H) -> Vec<[u8; 4]> {
    let r = h.get_by_role(Role::MultilineTextInput).rect();
    let ppp = h.ctx.pixels_per_point();
    let img = h.render().expect("render");
    let mut out = Vec::new();
    for y in ((r.top() + 24.0) * ppp) as u32..(r.bottom() * ppp) as u32 {
        for x in (r.left() * ppp) as u32..(r.right() * ppp) as u32 {
            if x < img.width() && y < img.height() {
                out.push(img.get_pixel(x, y).0);
            }
        }
    }
    out
}

fn toggle(h: &mut H, on: bool) -> Vec<[u8; 4]> {
    st(h).config.indent_guides = on;
    st(h).touch_config();
    settle(h);
    editor_pixels(h)
}

fn diff(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

#[test]
fn indent_guides_paint_in_source_and_live_only_when_on() {
    for (mode, name) in [(ViewMode::Source, "source"), (ViewMode::Live, "live")] {
        let fx = Fx::new();
        let mut h = open(&fx, mode, true);
        let _ = editor_pixels(&mut h);
        let on = toggle(&mut h, true);
        let _ = shot(&mut h, &format!("indent_guides_{name}"));
        let off = toggle(&mut h, false);
        let _ = shot(&mut h, &format!("indent_guides_{name}_off"));
        let again = toggle(&mut h, true);
        let (changed, left) = (diff(&on, &off), diff(&on, &again));
        eprintln!(
            "{name}: guides change {changed} pixels, {left} differ after turning them on again"
        );
        assert!(
            changed > 100 && left * 4 < changed,
            "{name}: {changed} / {left}"
        );
    }
}

#[test]
fn no_guides_over_rendered_blocks_in_a_nested_list() {
    for (name, text) in [
        (
            "table",
            "Intro\n\n- a\n\n    | x | y |\n    |---|---|\n    | 1 | 2 |\n\nend\n",
        ),
        ("math", "Intro\n\n- a\n\n    $$\n    x + y\n    $$\n\nend\n"),
    ] {
        let fx = Fx::new();
        let mut h = open_text(&fx, text, ViewMode::Live, true);
        let _ = editor_pixels(&mut h);
        let on = toggle(&mut h, true);
        let _ = shot(&mut h, &format!("indent_guides_live_{name}"));
        let off = toggle(&mut h, false);
        assert_eq!(diff(&on, &off), 0, "the rendered {name} gets no guides");
    }
}

fn guide_runs(h: &mut H) -> Vec<usize> {
    let w = {
        let r = h.get_by_role(Role::MultilineTextInput).rect();
        let ppp = h.ctx.pixels_per_point();
        let img = h.render().expect("render");
        ((r.right() * ppp) as u32).min(img.width()) as usize - (r.left() * ppp) as usize
    };
    let on = toggle(h, true);
    let off = toggle(h, false);
    on.chunks(w)
        .zip(off.chunks(w))
        .map(|(a, b)| {
            let d: Vec<bool> = a.iter().zip(b).map(|(x, y)| x != y).collect();
            d.windows(2).filter(|p| p[1] && !p[0]).count() + usize::from(d.first() == Some(&true))
        })
        .collect()
}

#[test]
fn guides_carry_across_blank_lines() {
    let blank = "```\nfn f() {\n        a();\n\n\n\n\n\n        b();\n}\n```\n";
    let filled = "```\nfn f() {\n        a();\n        a();\n        a();\n        a();\n        a();\n        a();\n        b();\n}\n```\n";
    let mut rows = Vec::new();
    for text in [blank, filled] {
        let fx = Fx::new();
        let mut h = open_text(&fx, text, ViewMode::Source, true);
        let runs = guide_runs(&mut h);
        let _ = shot(&mut h, "indent_guides_blank");
        rows.push(runs.iter().filter(|&&n| n == 4).count());
    }
    eprintln!(
        "rows with four guides: blank {} filled {}",
        rows[0], rows[1]
    );
    assert!(rows[1] > 50, "{rows:?}");
    assert!(rows[0] * 10 >= rows[1] * 9, "{rows:?}");
}

#[test]
fn guides_for_deep_indentation() {
    let text = format!("```\n{}x\n```\n", "  ".repeat(24));
    let fx = Fx::new();
    let mut h = open_text(&fx, &text, ViewMode::Source, true);
    let most = guide_runs(&mut h).into_iter().max().unwrap_or(0);
    assert_eq!(most, 24);
}

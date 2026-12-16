use crate::common::*;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use iron_sheets_core::config::ViewMode;
use std::time::Duration;

type H = Harness<'static, Slot>;

const NOTE: &str = "ab      cd\n\nab      cd\n\nend\n";

fn setup(ppp: f32, numbers: bool, wrap: bool) -> (Fx, H) {
    let fx = Fx::new();
    let path = fx.notes().join("Caret.md");
    std::fs::write(&path, NOTE).expect("write note");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.caret_glide_ms = 0;
    o.config.caret_trail = false;
    o.config.show_line_numbers = numbers;
    o.config.ui_zoom = ppp;
    o.config.editor_wrap = wrap;
    let mut h = harness_dt(o, 1.0 / 60.0);
    h.state_mut()
        .app()
        .state
        .indexer
        .wait_idle(Duration::from_secs(10));
    h.get_all_by_label("Caret.md")
        .next()
        .expect("file in tree")
        .click();
    settle(&mut h);
    if let Some(t) = h.state_mut().app().state.tabs.active_tab_mut() {
        t.view = ViewMode::Source;
    }
    settle(&mut h);
    h.get_by_role(Role::MultilineTextInput).click();
    settle(&mut h);
    (fx, h)
}

fn caret_at(h: &mut H, at: usize) -> image::RgbaImage {
    if let Some(t) = h.state_mut().app().state.tabs.active_tab_mut() {
        t.pending_cursor = Some(at..at);
    }
    for _ in 0..4 {
        h.step();
    }
    h.render().expect("render")
}

fn widths(
    a: &image::RgbaImage,
    away: &image::RgbaImage,
    caret: egui::Color32,
) -> Vec<(usize, f32)> {
    let d = |p: [u8; 4], q: [u8; 4]| {
        (0..3)
            .map(|i| (f32::from(p[i]) - f32::from(q[i])).abs())
            .sum::<f32>()
    };
    let c = [caret.r(), caret.g(), caret.b(), 255];
    let mut out = Vec::new();
    for y in 0..a.height() {
        let px = |x: u32| a.get_pixel(x, y).0;
        let hit = |x: u32| d(px(x), c) < 40.0 && d(px(x), away.get_pixel(x, y).0) > 40.0;
        let Some(x) = (0..a.width()).rev().find(|&x| hit(x)) else {
            continue;
        };
        let bg = px((x + 8).min(a.width() - 1));
        let cover: Vec<f32> = (x.saturating_sub(4)..=x + 2)
            .map(|x| (d(px(x), bg) / d(c, bg).max(1.0)).min(1.0))
            .filter(|&v| v > 0.05)
            .collect();
        out.push((cover.len(), cover.iter().sum()));
    }
    out
}

#[test]
fn caret_has_one_crisp_width_at_column_zero_and_mid_line() {
    let mut fails = Vec::new();
    for (ppp, numbers, wrap) in [
        (1.0, false, true),
        (1.0, true, true),
        (1.0, false, false),
        (1.25, false, true),
        (1.5, true, false),
    ] {
        let (_fx, mut h) = setup(ppp, numbers, wrap);
        let caret = h.ctx.global_style().visuals.text_cursor.stroke.color;
        let away = caret_at(&mut h, NOTE.len() - 1);
        let want = (1.5 * ppp).floor().max(1.0);
        for (name, at) in [("col0", NOTE.find("\n\n").unwrap_or(0) + 1), ("mid", 5)] {
            let img = caret_at(&mut h, at);
            let shot_name = format!("caret-{name}-{ppp}-{numbers}-{wrap}");
            shot(&mut h, &shot_name);
            let w = widths(&img, &away, caret);
            let (cols, cover) = w.get(w.len() / 2).copied().unwrap_or_default();
            if w.len() < 8 || cols as f32 != want || (cover - want).abs() > 0.1 {
                fails.push(format!(
                    "{shot_name}: want {want} px, rows {} {:?}",
                    w.len(),
                    (cols, cover)
                ));
            }
        }
    }
    assert!(fails.is_empty(), "{fails:#?}");
}

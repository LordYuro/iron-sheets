use crate::common::*;
use egui_kittest::Harness;
use iron_sheets::command::Command;
use iron_sheets_core::config::{ThemePref, ViewMode};
use std::time::Duration;

type H = Harness<'static, Slot>;

const NOTE: &str = "# Diagrams\n\n```mermaid\nflowchart LR\n  A[Start] --> B{Ok?}\n  B -->|yes| C[Done]\n  B -->|no| A\n```\n\n```mermaid\nsequenceDiagram\n  Alice->>Bob: Hello\n  Bob-->>Alice: Hi\n```\n\n```mermaid\nthis is not a diagram\n```\n";

fn open(on: bool) -> (Fx, H) {
    let fx = Fx::new();
    let p = fx.notes().join("M.md");
    std::fs::write(&p, NOTE).expect("write");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.theme = ThemePref::Dark;
    o.config.render_mermaid = on;
    let mut h = harness_dt(o, 0.05);
    let st = &mut h.state_mut().app().state;
    st.commands.push(Command::OpenPath {
        path: p,
        new_tab: true,
        line: None,
    });
    st.commands.push(Command::SetViewMode(ViewMode::Preview));
    for _ in 0..40 {
        h.step();
        std::thread::sleep(Duration::from_millis(50));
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

#[test]
fn diagrams_render_and_errors_fall_back() {
    let (_fx, mut h) = open(true);
    let hs = heights(&mut h);
    assert_eq!(hs.len(), 4, "{hs:?}");
    assert!(hs[1] > 90.0 && hs[2] > 90.0, "{hs:?}");
    shot(&mut h, "mermaid-dark");
    let on_err = hs[3];
    let (_fx2, mut off) = open(false);
    let hs_off = heights(&mut off);
    shot(&mut off, "mermaid-off");
    assert!(on_err > hs_off[3] + 8.0, "{on_err} vs {hs_off:?}");
}

const ONE: &str = "# Diagram\n\nText above.\n\n```mermaid\nflowchart LR\n  A[Start] --> B{Ok?}\n  B -->|yes| C[Done]\n```\n\nText below.\n";

fn open_one() -> (Fx, H) {
    let fx = Fx::new();
    let p = fx.notes().join("One.md");
    std::fs::write(&p, ONE).expect("write");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.theme = ThemePref::Dark;
    let mut h = harness_dt(o, 0.05);
    let st = &mut h.state_mut().app().state;
    st.commands.push(Command::OpenPath {
        path: p,
        new_tab: true,
        line: None,
    });
    st.commands.push(Command::SetViewMode(ViewMode::Preview));
    for _ in 0..200 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
        if heights(&mut h).get(2).is_some_and(|x| *x > 60.0) && idle(&mut h) {
            break;
        }
    }
    (fx, h)
}

fn idle(h: &mut H) -> bool {
    background_work(h).is_empty()
}

fn rects(h: &mut H) -> Vec<egui::Rect> {
    let mut v = h.state_mut().app().state.ui.md_preview.block_rects.clone();
    v.sort_by_key(|(i, _)| *i);
    v.into_iter().map(|(_, r)| r).collect()
}

fn started(h: &mut H) -> usize {
    h.state_mut().app().state.ui.md_preview.images_started()
}

#[test]
fn toggling_the_sidebar_keeps_the_diagram_without_a_new_render() {
    let (_fx, mut h) = open_one();
    let before = started(&mut h);
    let w0 = rects(&mut h)[2].width();
    for k in 0..2 {
        h.state_mut()
            .app()
            .state
            .commands
            .push(Command::ToggleSidebar);
        for f in 0..30 {
            h.step();
            std::thread::sleep(Duration::from_millis(10));
            let r = rects(&mut h);
            assert!(
                r.len() == 4 && r[2].height() > 60.0,
                "toggle {k} frame {f}: {r:?}"
            );
            assert!(
                !prev_hits(&mut h).iter().any(|l| l == "diagram-blank"),
                "toggle {k} frame {f}: the diagram background without its image"
            );
        }
    }
    shot(&mut h, "mermaid-sidebar-toggled");
    assert_eq!(
        started(&mut h),
        before,
        "a width change started a new render"
    );
    assert!(w0 > 60.0);
}

#[test]
fn zooming_keeps_the_diagram_under_the_text_above_in_every_frame() {
    let fx = Fx::new();
    let p = fx.notes().join("Long.md");
    let filler = "Some filler line of text in a paragraph.\n\n".repeat(30);
    let above = "Some filler line of text in a paragraph.\n\n".repeat(40);
    std::fs::write(&p, format!("{above}{ONE}{filler}")).expect("write");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.theme = ThemePref::Dark;
    let mut h = harness_dt(o, 1.0 / 60.0);
    let st = &mut h.state_mut().app().state;
    st.commands.push(Command::OpenPath {
        path: p,
        new_tab: true,
        line: None,
    });
    st.commands.push(Command::SetViewMode(ViewMode::Preview));
    let diagram = |h: &mut H| {
        let r = rects(h);
        r.iter().copied().find(|r| r.height() > 60.0)
    };
    for _ in 0..300 {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
        if diagram(&mut h).is_some() && idle(&mut h) {
            break;
        }
    }
    h.event(egui::Event::PointerMoved(egui::pos2(680.0, 400.0)));
    for _ in 0..200 {
        if diagram(&mut h).is_some_and(|d| d.top() < 450.0) && idle(&mut h) {
            break;
        }
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -60.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..30 {
        h.step();
    }
    let d = diagram(&mut h).expect("diagram painted");
    shot(&mut h, "mermaid-zoom-start");
    let img = render(&mut h);
    let bg = img.get_pixel(d.min.x as u32 + 3, d.min.y as u32 + 3).0;
    let before = started(&mut h);
    let mut rerender = false;
    for (k, cmd) in [Some(1.15f32), None, Some(1.15), None, Some(1.0 / 1.15)]
        .into_iter()
        .enumerate()
    {
        let st = &mut h.state_mut().app().state;
        match cmd {
            Some(_) => {}
            None if k == 1 => st.commands.push(Command::ZoomIn),
            None => st.commands.push(Command::ZoomOut),
        }
        for f in 0..25 {
            if let Some(z) = cmd.filter(|_| f < 6) {
                h.event(egui::Event::Zoom(z));
            }
            h.step();
            std::thread::sleep(Duration::from_millis(16));
            let hits = h.state_mut().app().state.ui.md_preview.hits.clone();
            let Some(d) = hits.iter().find(|(_, l)| l == "diagram").map(|(r, _)| *r) else {
                panic!("zoom {k} frame {f}: the fence is not drawn as a diagram: {hits:?}");
            };
            assert!(
                !prev_hits(&mut h).iter().any(|l| l == "diagram-blank"),
                "zoom {k} frame {f}: the diagram background without its image"
            );
            let img = render(&mut h);
            let ppp = h.ctx.pixels_per_point();
            let inside = d.expand(2.0);
            let mut stray = 0;
            for y in 0..img.height() {
                for x in 0..img.width() {
                    let q = egui::pos2(x as f32 / ppp, y as f32 / ppp);
                    if !inside.contains(q) && img.get_pixel(x, y).0 == bg {
                        stray += 1;
                    }
                }
            }
            if stray > 200 {
                shot(&mut h, &format!("mermaid-zoom-stray-{k}-{f}"));
            }
            assert!(
                stray <= 200,
                "zoom {k} frame {f}: {stray} pixels of the diagram background outside {d:?}"
            );
            if started(&mut h) > before {
                rerender = true;
            }
        }
    }
    assert!(rerender, "the zoom never crossed a pending re-render");
}

fn render(h: &mut H) -> image::RgbaImage {
    let _g = GPU_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    h.render().expect("render")
}

fn prev_hits(h: &mut H) -> Vec<String> {
    let m = &h.state_mut().app().state.ui.md_preview;
    m.hits.iter().map(|(_, l)| l.clone()).collect()
}

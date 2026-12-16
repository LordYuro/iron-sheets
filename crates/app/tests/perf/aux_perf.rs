use crate::common::*;
use crate::general::{frame, quiet, stats};
use egui::Event;
use iron_sheets::command::Command;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

fn native(ctx: &egui::Context, aux_runs: Rc<Cell<usize>>) {
    ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut vp| {
        aux_runs.set(aux_runs.get() + 1);
        let input = egui::RawInput {
            viewport_id: vp.ids.this,
            viewports: std::iter::once((vp.ids.this, egui::ViewportInfo::default())).collect(),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(760.0, 560.0),
            )),
            ..Default::default()
        };
        let out = ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui));
        let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
    });
}

#[test]
fn settings_window_cost_per_main_frame() {
    for mode in ["closed", "embedded", "native"] {
        let fx = Fx::new();
        let mut h = harness(fx.opts(vec![fx.notes()]));
        let runs = Rc::new(Cell::new(0));
        if mode == "native" {
            native(&h.ctx, runs.clone());
        }
        let p = fx.notes().join("Welcome.md");
        h.state_mut().app().state.commands.push(Command::OpenPath {
            path: p,
            new_tab: true,
            line: None,
        });
        if mode != "closed" {
            h.state_mut()
                .app()
                .state
                .commands
                .push(Command::OpenSettings);
        }
        settle(&mut h);
        quiet(&mut h);
        let r0 = runs.get();
        let idle: Vec<_> = (0..200).map(|_| frame(&mut h, vec![])).collect();
        let r1 = runs.get();
        let moves: Vec<_> = (0..200)
            .map(|i| {
                let pos = egui::pos2(300.0 + (i % 50) as f32, 300.0);
                frame(&mut h, vec![Event::PointerMoved(pos)])
            })
            .collect();
        std::thread::sleep(Duration::from_millis(5));
        println!(
            "settings {mode}: idle main frame {}; pointer-move main frame {}; aux runs per main frame {:.2}",
            stats(idle),
            stats(moves),
            (r1 - r0) as f32 / 200.0
        );
    }
}

#[test]
fn settings_sections_cost_and_idle_repaints() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    h.state_mut()
        .app()
        .state
        .commands
        .push(Command::OpenSettings);
    settle(&mut h);
    for s in iron_sheets::settings::Section::ALL {
        h.state_mut().app().state.settings.section = s;
        settle(&mut h);
        quiet(&mut h);
        let idle: Vec<_> = (0..100).map(|_| frame(&mut h, vec![])).collect();
        h.step();
        h.step();
        let delay = h
            .output()
            .viewport_output
            .values()
            .map(|v| v.repaint_delay)
            .min()
            .unwrap_or(Duration::MAX);
        println!(
            "settings {s:?}: idle main frame {}; next repaint in {delay:?}",
            stats(idle)
        );
    }
}

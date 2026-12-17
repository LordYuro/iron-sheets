use crate::common::*;
use crate::general::{quiet, stats};
use egui::Event;
use iron_sheets::command::Command;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

type H = egui_kittest::Harness<'static, Slot>;

fn native(ctx: &egui::Context, aux_runs: Rc<Cell<usize>>) {
    ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut vp| {
        aux_runs.set(aux_runs.get() + 1);
        let input = aux_input(vp.ids.this, ctx.input(|i| i.time));
        let mut out = ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui));
        out.textures_delta.clear();
        let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
    });
}

fn aux_input(id: egui::ViewportId, time: f64) -> egui::RawInput {
    egui::RawInput {
        viewport_id: id,
        viewports: std::iter::once((id, egui::ViewportInfo::default())).collect(),
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(760.0, 560.0),
        )),
        time: Some(time),
        ..Default::default()
    }
}

struct Frame {
    main: Duration,
    aux: Option<Duration>,
    cb: Option<std::sync::Arc<egui::DeferredViewportUiCallback>>,
}

fn frame(h: &mut H, events: Vec<Event>) -> Frame {
    let ctx = h.ctx.clone();
    ctx.disable_accesskit();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1100.0, 720.0),
        )),
        events,
        predicted_dt: 1.0 / 60.0,
        ..Default::default()
    };
    let slot = h.state_mut();
    let t = Instant::now();
    let mut out = ctx.run_ui(input, |ui| slot.app().frame(ui));
    let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    let main = t.elapsed();
    out.textures_delta.clear();
    let vid = iron_sheets::aux_window::viewport_id("settings");
    let cb = out
        .viewport_output
        .get(&vid)
        .and_then(|v| v.viewport_ui_cb.clone());
    let aux = out
        .viewport_output
        .get(&vid)
        .filter(|v| v.repaint_delay == Duration::ZERO)
        .and(cb.clone())
        .map(|cb| {
            let t = Instant::now();
            let mut out = ctx.run_ui(aux_input(vid, ctx.input(|i| i.time)), |ui| cb(ui));
            out.textures_delta.clear();
            let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
            t.elapsed()
        });
    ctx.enable_accesskit();
    Frame { main, aux, cb }
}

fn report(mode: &str, what: &str, frames: Vec<Frame>, imm: usize) {
    let n = frames.len();
    let deferred: Vec<Duration> = frames.iter().filter_map(|f| f.aux).collect();
    let aux = (imm + deferred.len()) as f32 / n as f32;
    let aux_ms = if deferred.is_empty() {
        String::new()
    } else {
        format!(" (deferred pass {})", stats(deferred))
    };
    println!(
        "settings {mode}: {what} main frame {}; settings passes per main frame {aux:.2}{aux_ms}",
        stats(frames.into_iter().map(|f| f.main).collect()),
    );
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
        settle(&mut h);
        if mode != "closed" {
            h.state_mut()
                .app()
                .state
                .commands
                .push(Command::OpenSettings);
        }
        for _ in 0..20 {
            frame(&mut h, vec![]);
        }
        quiet(&mut h);
        let r0 = runs.get();
        let idle: Vec<_> = (0..200).map(|_| frame(&mut h, vec![])).collect();
        let r1 = runs.get();
        report(mode, "idle", idle, r1 - r0);
        let moves: Vec<_> = (0..200)
            .map(|i| {
                let pos = egui::pos2(300.0 + (i % 50) as f32, 300.0);
                frame(&mut h, vec![Event::PointerMoved(pos)])
            })
            .collect();
        let r2 = runs.get();
        report(mode, "pointer-move", moves, r2 - r1);
        if mode == "embedded" {
            continue;
        }
        if let Some(t) = h.state_mut().app().state.tabs.active_tab_mut() {
            t.pending_cursor = Some(0..0);
        }
        quiet(&mut h);
        let len = |h: &mut H| {
            let st = &h.state_mut().app().state;
            st.tabs
                .active_path()
                .and_then(|p| st.docs.get(p))
                .map_or(0, |d| d.text.len())
        };
        let l0 = len(&mut h);
        let r3 = runs.get();
        let keys: Vec<_> = (0..200)
            .map(|_| frame(&mut h, vec![Event::Text("a".into())]))
            .collect();
        let r4 = runs.get();
        assert!(
            len(&mut h) >= l0 + 200,
            "{mode}: the keys reached the editor"
        );
        report(mode, "keystroke", keys, r4 - r3);
        if mode == "native" {
            let vid = iron_sheets::aux_window::viewport_id("settings");
            let cb = frame(&mut h, vec![])
                .cb
                .expect("deferred Settings viewport");
            let ctx = h.ctx.clone();
            let own: Vec<_> = (0..100)
                .map(|i| {
                    let mut input = aux_input(vid, ctx.input(|i| i.time));
                    input.events = vec![Event::PointerMoved(egui::pos2(300.0, 100.0 + i as f32))];
                    let t = Instant::now();
                    let mut out = ctx.run_ui(input, |ui| cb(ui));
                    out.textures_delta.clear();
                    let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
                    t.elapsed()
                })
                .collect();
            println!(
                "settings native: Settings pass on its own input {}",
                stats(own)
            );
        }
        std::thread::sleep(Duration::from_millis(5));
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
        let idle: Vec<_> = (0..100).map(|_| frame(&mut h, vec![]).main).collect();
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

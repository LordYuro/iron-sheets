use crate::common::*;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use iron_sheets::command::Command;
use iron_sheets_core::config::ViewMode;
use std::time::Duration;

type H = Harness<'static, Slot>;

const SIZE: egui::Vec2 = egui::vec2(900.0, 650.0);

fn prev(h: &mut H) -> &mut iron_sheets::preview::markdown::MarkdownPreview {
    &mut h.state_mut().app().state.ui.md_preview
}

fn hit(h: &mut H, label: &str) -> Option<Rect> {
    prev(h)
        .hits
        .iter()
        .find(|(_, l)| l == label)
        .map(|(r, _)| *r)
}

fn wait(h: &mut H, what: &str, cond: impl Fn(&mut H) -> bool) {
    for _ in wait_frames() {
        h.step();
        if cond(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out: {what}");
}

fn press(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn click(h: &mut H, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(press(pos, pressed));
        h.step();
    }
}

fn open(fx: &Fx, body: &str) -> H {
    let p = fx.notes().join("Host.md");
    std::fs::write(&p, body).expect("write");
    let mut h = harness_dt(fx.opts(vec![fx.notes()]), 0.05);
    h.ctx.set_embed_viewports(false);
    let st = &mut h.state_mut().app().state;
    st.commands.push(Command::OpenPath {
        path: p,
        new_tab: true,
        line: None,
    });
    st.commands.push(Command::SetViewMode(ViewMode::Preview));
    settle(&mut h);
    h
}

fn open_window(h: &mut H, label: &str) {
    wait(h, label, |h| hit(h, label).is_some());
    let r = hit(h, label).expect("painted");
    h.event(Event::PointerMoved(r.center()));
    wait(h, "view buttons", |h| hit(h, "view-window").is_some());
    let b = hit(h, "view-window").expect("button");
    click(h, b.center());
}

struct Pass {
    shapes: Vec<egui::epaint::ClippedShape>,
    main_asked: bool,
}

fn deferred(h: &H, id: &str) -> Option<std::sync::Arc<egui::DeferredViewportUiCallback>> {
    let vid = iron_sheets::aux_window::viewport_id(id);
    h.output()
        .viewport_output
        .get(&vid)
        .and_then(|v| v.viewport_ui_cb.clone())
}

fn asks_repaint(h: &H, id: &str) -> bool {
    let vid = iron_sheets::aux_window::viewport_id(id);
    h.output()
        .viewport_output
        .get(&vid)
        .is_some_and(|v| v.repaint_delay == Duration::ZERO)
}

fn window_pass(h: &H, id: &str, events: Vec<Event>, close: bool) -> Pass {
    let vid = iron_sheets::aux_window::viewport_id(id);
    let cb = deferred(h, id).expect("a deferred viewport");
    let rect = Rect::from_min_size(Pos2::ZERO, SIZE);
    let info = egui::ViewportInfo {
        inner_rect: Some(rect),
        outer_rect: Some(rect),
        focused: Some(true),
        native_pixels_per_point: Some(1.0),
        events: if close {
            vec![egui::ViewportEvent::Close]
        } else {
            vec![]
        },
        ..Default::default()
    };
    let ctx = h.ctx.clone();
    let input = egui::RawInput {
        viewport_id: vid,
        viewports: std::iter::once((vid, info)).collect(),
        screen_rect: Some(rect),
        events,
        time: Some(ctx.input(|i| i.time) + 0.01),
        focused: true,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| cb(ui));
    out.textures_delta.clear();
    let asked = |v: egui::ViewportId| {
        out.viewport_output
            .get(&v)
            .is_some_and(|v| v.repaint_delay == Duration::ZERO)
    };
    Pass {
        main_asked: asked(egui::ViewportId::ROOT),
        shapes: out.shapes,
    }
}

fn paints(p: &Pass, tex: egui::TextureId) -> bool {
    p.shapes.iter().any(|s| match &s.shape {
        egui::Shape::Mesh(m) => m.texture_id == tex,
        _ => false,
    })
}

fn settle_window(h: &mut H, id: &str) {
    for _ in 0..6 {
        h.step();
        if deferred(h, id).is_some() {
            window_pass(h, id, vec![], false);
        }
    }
}

#[test]
fn the_image_window_draws_pans_zooms_and_closes_outside_the_main_frame() {
    let fx = Fx::new();
    std::fs::copy(fx.journal().join("picture.png"), fx.notes().join("pic.png")).expect("copy");
    let mut h = open(&fx, "# T\n\n![[pic.png]]\n");
    open_window(&mut h, "image");
    settle_window(&mut h, "image-viewer");
    let win = prev(&mut h).image_win.clone().expect("window open");
    let tex = win
        .lock()
        .item
        .tex
        .as_ref()
        .map(egui::TextureHandle::id)
        .expect("fed");
    let first = window_pass(&h, "image-viewer", vec![], false);
    assert!(paints(&first, tex), "the window paints the image");
    h.step();
    h.step();
    assert!(
        !asks_repaint(&h, "image-viewer"),
        "an idle main frame does not repaint the window"
    );
    h.state_mut().app().state.touch_config();
    h.step();
    assert!(
        asks_repaint(&h, "image-viewer"),
        "a settings or theme change repaints the window"
    );
    window_pass(&h, "image-viewer", vec![], false);
    let c = (SIZE / 2.0).to_pos2();
    let pan0 = win.lock().item.view.pan;
    let mut drag = vec![Event::PointerMoved(c), press(c, true)];
    let mut asked = false;
    for k in 1..=6 {
        drag.push(Event::PointerMoved(c + egui::vec2(10.0 * k as f32, 0.0)));
        asked |= window_pass(&h, "image-viewer", std::mem::take(&mut drag), false).main_asked;
    }
    asked |= window_pass(
        &h,
        "image-viewer",
        vec![press(c + egui::vec2(60.0, 0.0), false)],
        false,
    )
    .main_asked;
    let pan1 = win.lock().item.view.pan;
    assert!(pan1.x > pan0.x + 20.0, "drag pans: {pan0:?} -> {pan1:?}");
    assert!(!asked, "panning does not run the main frame");
    let zoom = vec![Event::PointerMoved(c), Event::Zoom(1.5)];
    let asked = window_pass(&h, "image-viewer", zoom, false).main_asked;
    let z = win.lock().item.view.zoom;
    assert!(z > 1.4, "a pinch zooms: {z}");
    assert!(!asked, "zooming the image does not run the main frame");
    let closing = window_pass(&h, "image-viewer", vec![], true);
    assert!(closing.main_asked, "closing wakes the main window");
    h.step();
    assert!(prev(&mut h).image_win.is_none(), "closed");
    h.step();
    assert!(
        deferred(&h, "image-viewer").is_none(),
        "the viewport is gone"
    );
}

#[cfg(feature = "mermaid")]
#[test]
fn the_diagram_window_draws_and_its_links_reach_the_main_state() {
    let fx = Fx::new();
    let mut h = open(
        &fx,
        "# D\n\n```mermaid\nflowchart LR\n  A[Start] --> B[Docs]\n  B --> C[Ideas]\n  class C internal-link;\n```\n",
    );
    open_window(&mut h, "diagram");
    for _ in wait_frames() {
        settle_window(&mut h, "mermaid-diagram");
        let w = prev(&mut h).diagram_win.clone().expect("window open");
        if !w.lock().item.text_rects().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let win = prev(&mut h).diagram_win.clone().expect("window open");
    let pass = window_pass(&h, "mermaid-diagram", vec![], false);
    assert!(
        pass.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default())),
        "the window paints the diagram"
    );
    let ideas = win.lock().item.text_rects()[2].center();
    let mut asked = false;
    for e in [
        vec![Event::PointerMoved(ideas)],
        vec![press(ideas, true)],
        vec![press(ideas, false)],
    ] {
        asked |= window_pass(&h, "mermaid-diagram", e, false).main_asked;
    }
    assert!(asked, "a link click wakes the main window");
    for _ in 0..20 {
        h.step();
    }
    let active = h
        .state_mut()
        .app()
        .state
        .tabs
        .active_path()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned());
    assert_eq!(active.as_deref(), Some("Ideas.md"));
}

#[cfg(feature = "mermaid")]
#[test]
fn zooming_the_diagram_window_gets_a_sharper_render_with_an_idle_main_window() {
    let fx = Fx::new();
    let mut h = open(
        &fx,
        "# D\n\n```mermaid\nflowchart LR\n  A[Start] --> B[Docs]\n```\n",
    );
    open_window(&mut h, "diagram");
    let width = |h: &mut H| {
        let w = prev(h).diagram_win.clone().expect("window open");
        let g = w.lock();
        g.item.tex_width()
    };
    for _ in wait_frames() {
        settle_window(&mut h, "mermaid-diagram");
        if width(&mut h) > 0 {
            break;
        }
    }
    let base = width(&mut h);
    let c = (SIZE / 2.0).to_pos2();
    let zoom = vec![Event::PointerMoved(c), Event::Zoom(4.0)];
    assert!(
        window_pass(&h, "mermaid-diagram", zoom, false).main_asked,
        "a zoom asks the main window for a sharper render"
    );
    let root_delay = |h: &H| {
        h.output()
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |v| v.repaint_delay)
    };
    let mut root = Duration::ZERO;
    for _ in 0..10 {
        h.step();
        root = root_delay(&h);
        if root > Duration::ZERO {
            break;
        }
    }
    assert!(
        root <= Duration::from_millis(300),
        "the main window wakes when the debounced render is due: {root:?}"
    );
    for _ in wait_frames() {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
        if asks_repaint(&h, "mermaid-diagram") {
            window_pass(&h, "mermaid-diagram", vec![], false);
        }
        if width(&mut h) > base {
            return;
        }
    }
    panic!("no sharper render: {base}");
}

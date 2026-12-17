use crate::common::*;
use egui::{Event, Key, Modifiers, PointerButton, ViewportId};
use iron_sheets::command::Command;
use iron_sheets_app_core::layout::{Area, DockOp};
use std::path::PathBuf;
use std::time::Duration;

type H = egui_kittest::Harness<'static, Slot>;

struct Win {
    h: H,
    tab: u64,
    vid: ViewportId,
    path: PathBuf,
}

fn open(h: &mut H, path: PathBuf) {
    h.state_mut().app().state.commands.push(Command::OpenPath {
        path,
        new_tab: true,
        line: None,
    });
    settle(h);
}

fn start(fx: &Fx) -> Win {
    let mut h = harness(fx.opts(vec![fx.notes()]));
    host_windows(&mut h);
    open(&mut h, fx.notes().join("Welcome.md"));
    let path = fx.notes().join("Ideas.md");
    open(&mut h, path.clone());
    let st = &mut h.state_mut().app().state;
    let tab = st.tabs.active_tab().map(|t| t.id).expect("tab");
    st.commands.push(Command::Dock(DockOp::NewWindow));
    h.step();
    let Some(Area::Window(id)) = area_of(&mut h, tab) else {
        panic!("the note moved into a window");
    };
    let vid = ViewportId::from_hash_of(("dock_window", id));
    let mut w = Win { h, tab, vid, path };
    pass(&mut w, vec![]);
    settle(&mut w.h);
    w
}

fn due(w: &Win) -> bool {
    w.h.output()
        .viewport_output
        .get(&w.vid)
        .is_some_and(|v| v.repaint_delay == Duration::ZERO)
}

fn shown(w: &Win) -> bool {
    w.h.output().viewport_output.contains_key(&w.vid)
}

fn pass(w: &mut Win, events: Vec<Event>) -> egui::FullOutput {
    let cb =
        w.h.output()
            .viewport_output
            .get(&w.vid)
            .and_then(|v| v.viewport_ui_cb.clone())
            .expect("the window is a deferred viewport");
    let input = window_input(w.vid, w.h.ctx.input(|i| i.time), events);
    run_deferred(&mut w.h, &cb, input)
}

fn root_quiet(w: &mut Win) {
    for _ in 0..50 {
        let busy =
            w.h.output()
                .viewport_output
                .get(&ViewportId::ROOT)
                .is_some_and(|v| v.repaint_delay == Duration::ZERO);
        if !busy {
            return;
        }
        w.h.step();
    }
    panic!("the main window kept asking for frames");
}

fn wakes_main(out: &egui::FullOutput) -> bool {
    out.viewport_output
        .get(&ViewportId::ROOT)
        .is_some_and(|v| v.repaint_delay == Duration::ZERO)
}

fn text(w: &mut Win) -> String {
    let st = &w.h.state_mut().app().state;
    st.docs
        .get(&w.path)
        .map(|d| d.text.clone())
        .unwrap_or_default()
}

fn click_editor(w: &mut Win) {
    let at = egui::pos2(200.0, 200.0);
    for pressed in [true, false] {
        pass(
            w,
            vec![
                Event::PointerMoved(at),
                Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    w.h.step();
}

fn quiet_main(w: &mut Win) {
    for _ in wait_frames() {
        let before = iron_sheets::platform_egui::wakes(&w.h.ctx);
        w.h.step();
        if iron_sheets::platform_egui::wakes(&w.h.ctx) == before && !due(w) {
            return;
        }
        if due(w) {
            pass(w, vec![]);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("main frames kept repainting the window");
}

#[test]
fn an_idle_tab_window_costs_the_main_frame_no_pass() {
    let fx = Fx::new();
    let mut w = start(&fx);
    quiet_main(&mut w);
    let mut quiet = 0;
    let start = iron_sheets::platform_egui::wakes(&w.h.ctx);
    let mut prev = [start, start];
    for i in 0..40 {
        w.h.event(Event::PointerMoved(egui::pos2(300.0 + i as f32, 300.0)));
        w.h.step();
        let now = iron_sheets::platform_egui::wakes(&w.h.ctx);
        let woke = prev[0] != now;
        prev = [prev[1], now];
        if !woke {
            assert!(
                !due(&w),
                "a pointer move in the main window repainted the tab window"
            );
            quiet += 1;
        }
    }
    assert!(
        quiet > 20,
        "too few frames without background wakes ({quiet})"
    );
    assert!(shown(&w), "the window stays open");
    pass(&mut w, vec![Event::PointerMoved(egui::pos2(100.0, 100.0))]);
    let moves = (0..10)
        .filter(|i| {
            let at = egui::pos2(120.0 + *i as f32 * 7.0, 150.0);
            root_quiet(&mut w);
            wakes_main(&pass(&mut w, vec![Event::PointerMoved(at)]))
        })
        .count();
    assert!(
        moves <= 1,
        "pointer moves in the window ran {moves} main frames"
    );
}

#[test]
fn typing_in_a_tab_window_reaches_the_main_state_and_is_saved() {
    let fx = Fx::new();
    let mut w = start(&fx);
    click_editor(&mut w);
    root_quiet(&mut w);
    let out = pass(&mut w, vec![Event::Text("Zq".into())]);
    assert!(
        text(&mut w).contains("Zq"),
        "typed in the window: {}",
        text(&mut w)
    );
    assert!(
        wakes_main(&out),
        "an edit in the window wakes the main window"
    );
    let p = w.path.clone();
    for _ in wait_frames() {
        w.h.step();
        if std::fs::read_to_string(&p).is_ok_and(|s| s.contains("Zq")) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the edit from the window was not saved");
}

#[test]
fn a_shortcut_in_a_tab_window_runs_in_the_main_window() {
    let fx = Fx::new();
    let mut w = start(&fx);
    root_quiet(&mut w);
    let out = pass(
        &mut w,
        vec![Event::Key {
            key: Key::O,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
    );
    assert!(wakes_main(&out));
    w.h.step();
    w.h.step();
    assert!(
        w.h.state_mut().app().state.palette.open,
        "Ctrl+O in the window opened Quick open"
    );
}

#[test]
fn a_background_result_repaints_the_tab_window() {
    let fx = Fx::new();
    let mut w = start(&fx);
    quiet_main(&mut w);
    iron_sheets::platform_egui::wake_root(&w.h.ctx);
    w.h.step();
    assert!(
        due(&w),
        "a worker result repaints the window after the main frame polled it"
    );
    pass(&mut w, vec![]);
    w.h.step();
    let st = &mut w.h.state_mut().app().state;
    st.commands.push(Command::CycleViewMode);
    w.h.step();
    assert!(due(&w), "a command repaints the window");
}

#[test]
fn a_tab_window_tab_goes_back_and_the_window_closes() {
    let fx = Fx::new();
    let mut w = start(&fx);
    let st = &mut w.h.state_mut().app().state;
    st.ui.dock.layout.show(w.tab);
    st.commands.push(Command::Dock(DockOp::To(Area::Main)));
    settle(&mut w.h);
    assert_eq!(area_of(&mut w.h, w.tab), Some(Area::Main));
    assert!(!shown(&w), "the empty window is gone");
}

#[test]
fn closing_a_tab_window_closes_its_saved_note() {
    let fx = Fx::new();
    let mut w = start(&fx);
    let cb =
        w.h.output()
            .viewport_output
            .get(&w.vid)
            .and_then(|v| v.viewport_ui_cb.clone())
            .expect("window");
    let mut input = window_input(w.vid, w.h.ctx.input(|i| i.time), vec![]);
    if let Some(v) = input.viewports.get_mut(&w.vid) {
        v.events.push(egui::ViewportEvent::Close);
    }
    root_quiet(&mut w);
    let out = run_deferred(&mut w.h, &cb, input);
    assert!(wakes_main(&out));
    settle(&mut w.h);
    let tab = w.tab;
    assert!(
        !w.h.state_mut()
            .app()
            .state
            .tabs
            .tabs
            .iter()
            .any(|t| t.id == tab)
    );
    assert!(!shown(&w));
}

#[test]
fn quitting_with_a_tab_window_open_saves_its_edit() {
    let fx = Fx::new();
    let mut w = start(&fx);
    w.h.state_mut().app().state.config.autosave_delay_ms = 60_000;
    click_editor(&mut w);
    pass(&mut w, vec![Event::Text("Qx".into())]);
    w.h.step();
    w.h.state_mut().app().on_quit();
    let saved = std::fs::read_to_string(&w.path).unwrap_or_default();
    assert!(saved.contains("Qx"), "{saved}");
}

struct LateWake(egui::Context, std::sync::Arc<std::sync::atomic::AtomicBool>);

impl iron_sheets_app_core::modules::Module for LateWake {
    fn id(&self) -> &'static str {
        "late_wake"
    }

    fn poll(&mut self) -> bool {
        if self.1.swap(false, std::sync::atomic::Ordering::Relaxed) {
            iron_sheets::platform_egui::wake_root(&self.0);
        }
        false
    }
}

#[test]
fn a_wake_after_the_polls_still_repaints_the_window_next_frame() {
    let fx = Fx::new();
    let mut w = start(&fx);
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ctx = w.h.ctx.clone();
    let st = &mut w.h.state_mut().app().state;
    let mut cx = iron_sheets_app_core::modules::ModuleCx {
        waker: &st.waker,
        commands: &mut st.commands,
    };
    st.modules
        .enable(Box::new(LateWake(ctx, armed.clone())), &mut cx);
    quiet_main(&mut w);
    armed.store(true, std::sync::atomic::Ordering::Relaxed);
    w.h.step();
    assert!(
        !due(&w),
        "the window does not repaint before the main frame polled what the wake announced"
    );
    w.h.step();
    assert!(
        due(&w),
        "a wake that landed after the main frame polled repaints the window in the next frame"
    );
}

#[test]
fn a_minimised_tab_window_gets_no_repaint_requests() {
    let fx = Fx::new();
    let mut w = start(&fx);
    let mut input = window_input(w.vid, w.h.ctx.input(|i| i.time), vec![]);
    if let Some(v) = input.viewports.get_mut(&w.vid) {
        v.minimized = Some(true);
    }
    let cb =
        w.h.output()
            .viewport_output
            .get(&w.vid)
            .and_then(|v| v.viewport_ui_cb.clone())
            .expect("window");
    quiet_main(&mut w);
    run_deferred(&mut w.h, &cb, input);
    iron_sheets::platform_egui::wake_root(&w.h.ctx);
    w.h.step();
    w.h.step();
    assert!(!due(&w), "a minimised window is not woken");
    assert!(shown(&w), "it stays open");
}

#[test]
fn typing_in_the_main_find_bar_repaints_the_tab_window() {
    let fx = Fx::new();
    let mut w = start(&fx);
    let main =
        w.h.state_mut()
            .app()
            .state
            .tabs
            .tabs
            .iter()
            .position(|t| t.id != w.tab)
            .expect("main tab");
    let st = &mut w.h.state_mut().app().state;
    st.commands.push(Command::ActivateTab(main));
    st.commands.push(Command::FindInNote);
    settle(&mut w.h);
    let field = egui::pos2(360.0, 80.0);
    w.h.event(Event::PointerMoved(field));
    for pressed in [true, false] {
        w.h.event(Event::PointerButton {
            pos: field,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        w.h.step();
    }
    quiet_main(&mut w);
    w.h.event(Event::Text("Wel".into()));
    w.h.step();
    assert!(
        due(&w),
        "a find query change repaints the window in the same frame"
    );
}

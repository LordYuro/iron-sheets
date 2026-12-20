use crate::common::*;
use crate::general::quiet;
use egui::{Event, Key, Modifiers};
use std::time::{Duration, Instant};

type H = egui_kittest::Harness<'static, Slot>;

fn key(k: Key, modifiers: Modifiers) -> Vec<Event> {
    [true, false]
        .map(|pressed| Event::Key {
            key: k,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        })
        .to_vec()
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn frame(h: &mut H, events: Vec<Event>) -> (Duration, bool) {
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
    let d = t.elapsed();
    let px: usize = out
        .textures_delta
        .set
        .values()
        .flatten()
        .map(|d| d.image.width() * d.image.height())
        .sum();
    if px > 0 {
        eprintln!("  texture upload {px} px");
    }
    let again = out
        .viewport_output
        .values()
        .any(|v| v.repaint_delay == Duration::ZERO);
    out.textures_delta.clear();
    ctx.enable_accesskit();
    (d, again)
}

fn open_palette(h: &mut H) -> [Duration; 2] {
    let (first, again) = frame(h, key(Key::P, Modifiers::COMMAND));
    assert!(
        h.state_mut().app().state.palette.open || again,
        "the frame after Ctrl+P comes at once"
    );
    let (second, _) = frame(h, vec![]);
    assert!(
        h.state_mut().app().state.palette.open,
        "Ctrl+P opened the palette"
    );
    frame(h, key(Key::Escape, Modifiers::NONE));
    quiet(h);
    [first, second]
}

fn run(h: &mut H, label: &str) -> [Duration; 2] {
    quiet(h);
    let cold = open_palette(h);
    let warm = open_palette(h);
    eprintln!(
        "first Ctrl+P {label}: cold {:.2} + {:.2} ms, again {:.2} + {:.2} ms",
        ms(cold[0]),
        ms(cold[1]),
        ms(warm[0]),
        ms(warm[1])
    );
    cold
}

#[test]
fn perf_first_command_palette() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    let cold = run(&mut h, "no plugins");
    assert!(cold[0] + cold[1] < Duration::from_millis(250), "{cold:?}");
}

#[cfg(feature = "plugins")]
#[test]
fn perf_first_command_palette_with_plugin_commands() {
    let fx = Fx::new();
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.module_plugins = true;
    for p in 0..8 {
        let id = format!("cmds{p}");
        let cmds: String = (0..50)
            .map(|c| format!("[[commands]]\nid = \"c{c}\"\ntitle = \"Plugin {p} command {c}\"\n"))
            .collect();
        plugins::install(&fx.dirs(), &id, &cmds, &plugins::on_command("{}"));
        plugins::grant(&mut o.config, &id, true, false);
    }
    let mut h = harness(o);
    let t = Instant::now();
    let n = |h: &mut H| {
        h.state_mut()
            .app()
            .state
            .modules
            .get::<iron_sheets::core::plugins::PluginHost>(iron_sheets::core::modules::PLUGINS)
            .map_or(0, |p| p.commands().len())
    };
    while n(&mut h) < 400 && t.elapsed() < Duration::from_secs(30) {
        frame(&mut h, vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(n(&mut h), 400, "plugin commands registered");
    let cold = run(&mut h, "400 plugin commands");
    assert!(cold[0] + cold[1] < Duration::from_millis(250), "{cold:?}");
}

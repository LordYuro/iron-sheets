use crate::common::*;
use crate::general::{frame, note_100k, open, quiet, stats};
use egui::Event;
use iron_sheets::command::Command;
use iron_sheets::core::modules::{Module, PLUGINS};
use iron_sheets::core::plugins::PluginHost;
use iron_sheets_core::config::ViewMode;
use std::time::{Duration, Instant};

fn host<'a>(h: &'a mut egui_kittest::Harness<'static, Slot>) -> &'a PluginHost {
    h.state_mut()
        .app()
        .state
        .modules
        .get::<PluginHost>(PLUGINS)
        .expect("plugin host")
}

fn settled(h: &mut egui_kittest::Harness<'static, Slot>) {
    let t = Instant::now();
    while host(h).cached() == 0 || host(h).in_flight() > 0 {
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "decorations answered"
        );
        frame(h, vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn perf_typing_100k_decorate_plugin() {
    for on in [false, true, false, true] {
        let fx = Fx::new();
        let text = note_100k();
        let p = fx.notes().join("Big100k.md");
        std::fs::write(&p, &text).expect("write");
        let mut o = fx.opts(vec![fx.notes()]);
        o.config.module_plugins = on;
        if on {
            plugins::install(&fx.dirs(), "deco", plugins::DECORATE, &plugins::decorate());
            plugins::grant(&mut o.config, "deco", true, false);
        }
        let mut h = harness(o);
        h.state_mut()
            .app()
            .state
            .indexer
            .wait_idle(Duration::from_secs(10));
        open(&mut h, &p);
        h.state_mut()
            .app()
            .state
            .commands
            .push(Command::SetViewMode(ViewMode::Source));
        quiet(&mut h);
        if on {
            settled(&mut h);
        }
        let mid = (0..=text.len() / 2)
            .rev()
            .find(|&i| text.is_char_boundary(i) && text[..i].ends_with(' '))
            .unwrap_or(0);
        if let Some(t) = h.state_mut().app().state.tabs.active_tab_mut() {
            t.pending_cursor = Some(mid..mid);
        }
        quiet(&mut h);
        let cached = if on { host(&mut h).cached() } else { 0 };
        let mut keys = Vec::new();
        let mut next = Vec::new();
        for k in 0..40 {
            let c = if k % 6 == 5 { " " } else { "a" };
            keys.push(frame(&mut h, vec![Event::Text(c.to_string())]));
            next.push(frame(&mut h, vec![]));
            std::thread::sleep(Duration::from_millis(30));
        }
        let asked = if on {
            settled(&mut h);
            host(&mut h).cached() - cached
        } else {
            0
        };
        eprintln!(
            "decorate plugin {}: keystroke frame {}; next frame {}; paragraphs asked again {asked}",
            if on { "on " } else { "off" },
            stats(keys),
            stats(next)
        );
        if on {
            assert!(asked <= 40, "one paragraph per keystroke at most: {asked}");
        }
    }
}

#[test]
fn perf_preview_decorate_plugin_1000_ranges() {
    let text: String = (0..334)
        .map(|i| format!("Paragraph {i:04} carries plain words for the plugin to mark.\n\n"))
        .collect();
    for on in [false, true, false, true] {
        let fx = Fx::new();
        let p = fx.notes().join("Deco1000.md");
        std::fs::write(&p, &text).expect("write");
        let mut o = fx.opts(vec![fx.notes()]);
        o.config.module_plugins = on;
        if on {
            plugins::install(&fx.dirs(), "deco", plugins::DECORATE, &plugins::decorate());
            plugins::grant(&mut o.config, "deco", true, false);
        }
        let mut h = harness(o);
        open(&mut h, &p);
        h.state_mut()
            .app()
            .state
            .commands
            .push(Command::SetViewMode(ViewMode::Preview));
        quiet(&mut h);
        let mut pages = Vec::new();
        let mut fresh = Vec::new();
        let mut y = 0.0;
        loop {
            let st = &mut h.state_mut().app().state;
            let Some(t) = st.tabs.active_tab_mut() else {
                break;
            };
            if y > t.preview_scroll.content_h {
                break;
            }
            t.preview_scroll.force = Some(y);
            frame(&mut h, vec![]);
            let t = Instant::now();
            while on && host(&mut h).in_flight() > 0 && t.elapsed() < Duration::from_secs(30) {
                frame(&mut h, vec![]);
                std::thread::sleep(Duration::from_millis(5));
            }
            fresh.push(frame(&mut h, vec![]));
            y += 600.0;
        }
        let asked = if on { host(&mut h).cached() } else { 0 };
        let mapped = h
            .state_mut()
            .app()
            .state
            .ui
            .md_preview
            .plugin_deco_computes();
        assert!(!on || mapped > 0, "the preview mapped decorations");
        let mut idle = Vec::new();
        for k in 0..30 {
            idle.push(frame(&mut h, vec![]));
            if let Some(t) = h.state_mut().app().state.tabs.active_tab_mut() {
                t.preview_scroll.force = Some(600.0 * (k % 8) as f32);
            }
            pages.push(frame(&mut h, vec![]));
        }
        eprintln!(
            "decorate plugin {} preview, 334 paragraphs x 3 ranges: frame {}; page jump {}; first frame with a page's answers {}; paragraphs decorated {asked}",
            if on { "on " } else { "off" },
            stats(idle),
            stats(pages),
            stats(fresh)
        );
    }
}

#[test]
fn perf_preview_decorate_long_code_block() {
    let para =
        |i: usize| format!("Paragraph {i:04} carries plain words for the plugin to mark.\n\n");
    let mut text: String = (0..1000).map(para).collect();
    text.push_str("```rust-example\n");
    for i in 0..2000 {
        text.push_str(&format!("let value_{i:04} = compute({i});\n"));
    }
    text.push_str("````````````\n\n");
    text.extend((1000..2000).map(para));
    for on in [false, true, false, true] {
        let fx = Fx::new();
        let p = fx.notes().join("LongCode.md");
        std::fs::write(&p, &text).expect("write");
        let mut o = fx.opts(vec![fx.notes()]);
        o.config.module_plugins = on;
        if on {
            plugins::install(&fx.dirs(), "deco", plugins::DECORATE, &plugins::decorate());
            plugins::grant(&mut o.config, "deco", true, false);
        }
        let mut h = harness(o);
        open(&mut h, &p);
        h.state_mut()
            .app()
            .state
            .commands
            .push(Command::SetViewMode(ViewMode::Preview));
        quiet(&mut h);
        let code_top = {
            let st = &mut h.state_mut().app().state;
            let t = st.tabs.active_tab().expect("tab");
            t.preview_scroll.map.y_for_line(2000.0)
        };
        let mut settle = Vec::new();
        for k in 0..6 {
            if let Some(t) = h.state_mut().app().state.tabs.active_tab_mut() {
                t.preview_scroll.force = Some(code_top + 600.0 * k as f32);
            }
            settle.push(frame(&mut h, vec![]));
            let t = Instant::now();
            while on && host(&mut h).in_flight() > 0 && t.elapsed() < Duration::from_secs(30) {
                settle.push(frame(&mut h, vec![]));
                std::thread::sleep(Duration::from_millis(5));
            }
            settle.push(frame(&mut h, vec![]));
        }
        let mut idle = Vec::new();
        let mut remap = Vec::new();
        let computes = h
            .state_mut()
            .app()
            .state
            .ui
            .md_preview
            .plugin_deco_computes();
        let blocks: Vec<usize> = h
            .state_mut()
            .app()
            .state
            .ui
            .md_preview
            .block_rects
            .iter()
            .map(|(i, _)| *i)
            .collect();
        assert!(
            !on || host(&mut h).decorates(),
            "the plugin still decorates"
        );
        for _ in 0..30 {
            idle.push(frame(&mut h, vec![]));
            h.state_mut()
                .app()
                .state
                .ui
                .md_preview
                .forget_plugin_decos();
            remap.push(frame(&mut h, vec![]));
        }
        eprintln!(
            "decorate plugin {} preview, 2000-line code block in a {} KB note: frames while answers arrive {}; idle frame {}; frame that maps the visible blocks again {} (blocks {blocks:?}, {} maps)",
            if on { "on " } else { "off" },
            text.len() / 1024,
            stats(settle),
            stats(idle),
            stats(remap),
            h.state_mut()
                .app()
                .state
                .ui
                .md_preview
                .plugin_deco_computes()
                - computes
        );
        let maps = h
            .state_mut()
            .app()
            .state
            .ui
            .md_preview
            .plugin_deco_computes()
            - computes;
        assert!(!on || maps > 0, "the code block is mapped again");
    }
}

use crate::common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;
use iron_sheets_core::FileKind;
use iron_sheets_core::config::ViewMode;
use std::time::{Duration, Instant};

type H = Harness<'static, Slot>;

const LOGO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 80" width="120" height="80">
  <rect x="4" y="4" width="112" height="72" rx="10" fill="#a5d8ff" stroke="#1971c2" stroke-width="3"/>
  <circle cx="40" cy="40" r="20" fill="#ffc9c9"/>
  <text x="66" y="46" font-size="16" fill="#1e1e1e">SVG</text>
</svg>
"##;

fn wait(h: &mut H, what: &str, mut cond: impl FnMut(&mut H) -> bool) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(12) {
        h.step();
        if cond(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for: {what}");
}

fn rendered(h: &mut H) -> bool {
    let p = &h.state_mut().app().state.ui.excalidraw_preview;
    p.in_flight() == 0 && p.textures() == 1
}

#[test]
fn svg_opens_as_source_with_a_live_preview_that_keeps_the_last_good_render() {
    let fx = Fx::new();
    let p = fx.notes().join("logo.svg");
    std::fs::write(&p, LOGO).expect("write");
    assert_eq!(FileKind::from_path(&p), FileKind::Svg);
    let mut h = harness_dt(fx.opts(vec![fx.notes()]), 0.05);
    h.state_mut().app().state.commands.push(Command::OpenPath {
        path: p.clone(),
        new_tab: true,
        line: None,
    });
    wait(&mut h, "first render", |h| {
        rendered(h) && h.query_by_label("Fit").is_some()
    });
    settle(&mut h);
    assert_eq!(
        h.state_mut().app().state.tabs.active_tab().map(|t| t.view),
        Some(ViewMode::Split)
    );
    assert_eq!(
        h.state_mut().app().state.docs.get(&p).map(|d| d.text.len()),
        Some(LOGO.len()),
        "loaded as text"
    );
    shot(&mut h, "svg-split");

    {
        let st = &mut h.state_mut().app().state;
        let d = st.docs.get_mut(&p).expect("doc");
        let i = d.text.find("</svg>").expect("end tag");
        d.apply_edit(i..i + 6, "</sv");
    }
    wait(&mut h, "error banner over the previous render", |h| {
        rendered(h) && h.query_by_label_contains("Render error").is_some()
    });
    settle(&mut h);
    shot(&mut h, "svg-error-keeps-previous");

    {
        let st = &mut h.state_mut().app().state;
        let d = st.docs.get_mut(&p).expect("doc");
        let i = d.text.find("</sv").expect("broken tag");
        d.apply_edit(i..i + 4, "</svg>");
    }
    wait(&mut h, "fixed", |h| {
        rendered(h) && h.query_by_label_contains("Render error").is_none()
    });

    h.get_by_label("+").click();
    settle(&mut h);
    assert!(h.query_by_label("125%").is_some(), "zoom in");
    h.get_by_label("Fit").click();
    settle(&mut h);
    assert!(h.query_by_label("125%").is_none(), "fit resets the zoom");
}

#[test]
fn svg_images_render_in_markdown_previews() {
    let fx = Fx::new();
    std::fs::write(fx.notes().join("pic.svg"), LOGO).expect("write");
    let host = fx.notes().join("Host.md");
    std::fs::write(&host, "# Pics\n\n![logo](pic.svg)\n\n![[pic.svg]]\n").expect("write");
    let mut h = harness_dt(fx.opts(vec![fx.notes()]), 0.05);
    let st = &mut h.state_mut().app().state;
    st.commands.push(Command::OpenPath {
        path: host,
        new_tab: true,
        line: None,
    });
    st.commands.push(Command::SetViewMode(ViewMode::Preview));
    wait(&mut h, "two images painted", |h| {
        h.state_mut()
            .app()
            .state
            .ui
            .md_preview
            .hits
            .iter()
            .filter(|(_, l)| l == "image")
            .count()
            == 2
    });
    settle(&mut h);
    shot(&mut h, "svg-in-markdown");
}

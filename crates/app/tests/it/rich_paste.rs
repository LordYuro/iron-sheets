use super::own_editor::{H, open, st};
use crate::common::*;
use egui::Event;

fn doc(h: &mut H) -> String {
    let p = st(h)
        .tabs
        .active_tab()
        .map(|t| t.path.clone())
        .unwrap_or_default();
    st(h)
        .docs
        .get(&p)
        .map(|d| d.text.clone())
        .unwrap_or_default()
}

fn at_end(fx: &Fx, text: &str) -> H {
    let mut h = open(fx, "P.md", text, true);
    if let Some(t) = st(&mut h).tabs.active_tab_mut() {
        t.pending_cursor = Some(text.len()..text.len());
    }
    settle(&mut h);
    h
}

fn pasted(h: &mut H, before: &str) {
    let t = std::time::Instant::now();
    while doc(h) == before {
        assert!(
            t.elapsed() < std::time::Duration::from_secs(5),
            "the paste lands"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step();
    }
    settle(h);
}

#[test]
fn plain_text_bullets_paste_as_a_markdown_list() {
    let fx = Fx::new();
    let mut h = at_end(&fx, "top\n\n");
    h.event(Event::Paste("• one\n◦ inner\n• two".into()));
    settle(&mut h);
    assert_eq!(doc(&mut h), "top\n\n- one\n  - inner\n- two");
}

const IMG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAYAAACp8Z5+AAAAT0lEQVR4AQFEALv/AAcDC/9DAwv/fwML/7sDC/8ABz8L/0M/Kf9/P0f/uz9l/wAHewv/Q3tH/397g/+7e7//AAe3C/9Dt2X/f7e//7u3Gf+cQR+5LgLW7AAAAABJRU5ErkJggg==";

const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

#[test]
fn html_with_images_and_text_saves_the_images_and_links_them_in_place() {
    let fx = Fx::new();
    let text = "top\n\n";
    let mut h = at_end(&fx, text);
    st(&mut h).ui.editor.clip_html = Some(|| {
        Some(format!(
            "<p><b>Before</b> <img src=\"data:image/png;base64,{IMG}\" alt=\"dot\"> middle \
             <img src=\"data:image/png;base64,{PIXEL}\" alt=\"tracker\">\
             <img src=\"https://example.org/r.png\"></p><ul><li>after</li></ul>"
        ))
    });
    h.event(Event::Paste("Before middle\nafter".into()));
    pasted(&mut h, text);
    let assets = fx.notes().join("assets");
    let files: Vec<_> = std::fs::read_dir(&assets)
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert_eq!(files.len(), 1, "{files:?}");
    let name = files[0].to_string_lossy().into_owned();
    assert!(image::open(assets.join(&name)).is_ok());
    assert_eq!(
        doc(&mut h),
        format!(
            "top\n\n**Before** ![dot](<assets/{name}>) middle ![](https://example.org/r.png)\n\n- after"
        )
    );
    let before = doc(&mut h);
    h.event(Event::Paste("Before middle\nafter".into()));
    pasted(&mut h, &before);
    assert_eq!(
        std::fs::read_dir(&assets).map(Iterator::count).ok(),
        Some(1),
        "the same image is linked again, not saved twice"
    );
}

use crate::common::*;
use iron_sheets::command::Command;
use iron_sheets_core::config::ViewMode;
use std::path::PathBuf;
use std::time::{Duration, Instant};

type H = egui_kittest::Harness<'static, Slot>;

fn book(open_main: bool) -> (Fx, H, PathBuf, PathBuf) {
    let fx = Fx::new();
    let dir = fx.notes().join("book");
    std::fs::create_dir_all(dir.join("ch")).expect("dir");
    let main = dir.join("main.typ");
    std::fs::write(
        &main,
        "#set page(width: 200pt, height: 150pt)\n= Main\n#include \"ch/one.typ\"\n",
    )
    .expect("write");
    let ch = dir.join("ch").join("one.typ");
    std::fs::write(&ch, "Chapter on disk.\n").expect("write");
    let mut h = harness(fx.opts(vec![fx.notes()]));
    h.state_mut()
        .app()
        .state
        .indexer
        .wait_idle(Duration::from_secs(10));
    for p in [main.clone(), ch.clone()]
        .into_iter()
        .skip(usize::from(!open_main))
    {
        h.state_mut().app().state.commands.push(Command::OpenPath {
            path: p.clone(),
            new_tab: true,
            line: None,
        });
        let t = Instant::now();
        while h.state_mut().app().state.docs.get(&p).is_none() {
            assert!(t.elapsed() < Duration::from_secs(10), "{p:?} loads");
            h.step();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    h.state_mut()
        .app()
        .state
        .commands
        .push(Command::SetViewMode(ViewMode::Split));
    (fx, h, main, ch)
}

struct Snap {
    version: u64,
    ok: bool,
    width: f32,
    lines: Vec<u32>,
    errors: String,
}

fn snap(h: &mut H, version: u64) -> Snap {
    let t = Instant::now();
    loop {
        h.step();
        let st = &h.state_mut().app().state;
        let s = st
            .tabs
            .active_tab()
            .and_then(|t| st.typst.document(t.id))
            .filter(|s| s.version >= version);
        if let Some(s) = s {
            return Snap {
                version: s.version,
                ok: s.ok,
                width: s.pages.first().map_or(0.0, |p| p[0]),
                lines: s.anchors.iter().map(|a| a.line).collect(),
                errors: format!("{:?}", s.diagnostics),
            };
        }
        assert!(t.elapsed() < Duration::from_secs(30), "no snapshot");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn edit(h: &mut H, path: &std::path::Path, range: std::ops::Range<usize>, insert: &str) {
    h.state_mut().app().state.commands.push(Command::ApplyEdit {
        path: path.to_path_buf(),
        range,
        insert: insert.into(),
        select: None,
    });
}

#[test]
fn an_included_file_previews_its_main_with_the_unsaved_buffer() {
    let (_fx, mut h, _main, ch) = book(false);
    let s = snap(&mut h, 0);
    assert!(s.ok, "{}", s.errors);
    assert_eq!(s.width, 200.0, "the page setup of main.typ applies");
    edit(&mut h, &ch, 0..0, "\n\nEdited line.\n");
    let s = snap(&mut h, s.version + 1);
    assert!(
        s.lines.contains(&2),
        "anchors follow the buffer of the open file: {:?}",
        s.lines
    );
    shot(&mut h, "typst-main-of-include");
}

#[test]
fn an_edit_of_the_open_main_file_gives_the_included_preview_a_new_version() {
    let (_fx, mut h, main, _ch) = book(true);
    let before = snap(&mut h, 0);
    assert_eq!(before.width, 200.0);
    edit(&mut h, &main, 17..20, "300");
    let t = Instant::now();
    let s = loop {
        let s = snap(&mut h, 0);
        if s.width == 300.0 || t.elapsed() > Duration::from_secs(20) {
            break s;
        }
    };
    assert_eq!(s.width, 300.0, "the main file's edit shows");
    assert!(
        s.version > before.version,
        "a compile of new main text carries a new version (PDF and sync caches key on it)"
    );
}

#[test]
fn typing_in_an_included_file_is_debounced() {
    let (_fx, mut h, _main, ch) = book(false);
    let s = snap(&mut h, 0);
    edit(&mut h, &ch, 0..0, "x");
    h.step();
    std::thread::sleep(Duration::from_millis(300));
    let st = &h.state_mut().app().state;
    let now = st
        .tabs
        .active_tab()
        .and_then(|t| st.typst.document(t.id))
        .map_or(0, |s| s.version);
    assert_eq!(now, s.version, "no compile on the keystroke frame");
    let s = snap(&mut h, s.version + 1);
    assert!(s.ok, "{}", s.errors);
}

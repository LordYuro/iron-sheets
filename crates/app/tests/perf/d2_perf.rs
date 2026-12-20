use crate::common::*;
use crate::general::{frame, stats};
use iron_sheets::command::Command;
use iron_sheets_core::config::ViewMode;
use std::time::{Duration, Instant};

#[test]
fn d2_animated_edges_frame_time_shown_and_scrolled_away() {
    let fx = Fx::new();
    let chain: String = (0..12)
        .map(|i| format!("n{i} -> n{}: {{style.animated: true}}\n", i + 1))
        .collect();
    let filler: String = (0..150).map(|i| format!("line {i}\n\n")).collect();
    let p = fx.notes().join("anim.md");
    std::fs::write(&p, format!("# A\n\n```d2\n{chain}```\n\n{filler}")).expect("write");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.render_d2 = true;
    let mut h = harness(o);
    let st = &mut h.state_mut().app().state;
    st.commands.push(Command::OpenPath {
        path: p,
        new_tab: true,
        line: None,
    });
    st.commands.push(Command::SetViewMode(ViewMode::Preview));
    let t = Instant::now();
    let shown = |h: &mut crate::common::Slot| {
        let hits = &h.app().state.ui.md_preview.hits;
        hits.iter().any(|(_, l)| l == "diagram") && hits.iter().any(|(_, l)| l == "diagram-text")
    };
    while !shown(h.state_mut()) && t.elapsed() < Duration::from_secs(60) {
        frame(&mut h, vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(shown(h.state_mut()), "the diagram renders");
    let mut on = Vec::new();
    for _ in 0..60 {
        on.push(frame(&mut h, vec![]));
    }
    let animating = |h: &egui_kittest::Harness<'static, Slot>| {
        h.ctx
            .repaint_causes()
            .iter()
            .any(|c| c.file.ends_with("diagram.rs"))
    };
    assert!(animating(&h), "the edges move");
    h.state_mut()
        .app()
        .state
        .tabs
        .active_tab_mut()
        .expect("tab")
        .preview_scroll
        .force = Some(1.0e6);
    for _ in 0..10 {
        frame(&mut h, vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!shown(h.state_mut()), "scrolled away");
    let mut off = Vec::new();
    for _ in 0..60 {
        off.push(frame(&mut h, vec![]));
    }
    assert!(
        !animating(&h),
        "no animation repaints off screen: {:?}",
        h.ctx.repaint_causes()
    );
    eprintln!(
        "[d2, 12 animated edges, preview] frame shown {}; scrolled away {}",
        stats(on),
        stats(off)
    );
}

fn icon_frames(animations: bool) -> Vec<Duration> {
    let fx = Fx::new();
    let p = fx.notes().join("icons.md");
    std::fs::write(
        &p,
        "# I\n\n```d2\ndirection: right\napi: Pricing API\ncache: \"Price cache\\n200 ms\" {width: 120}\ndb: \"Catalog DB\\n1200 ms\" {width: 120}\napi -> db: {icon.style.animated: 1200ms}\napi -> cache: {icon.style.animated: 200ms}\n```\n",
    )
    .expect("write");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.render_d2 = true;
    o.config.animations = animations;
    let mut h = harness(o);
    let st = &mut h.state_mut().app().state;
    st.commands.push(Command::OpenPath {
        path: p,
        new_tab: true,
        line: None,
    });
    st.commands.push(Command::SetViewMode(ViewMode::Preview));
    let t = Instant::now();
    let shown = |h: &mut crate::common::Slot| {
        h.app()
            .state
            .ui
            .md_preview
            .hits
            .iter()
            .any(|(_, l)| l == "diagram-text")
    };
    while !shown(h.state_mut()) && t.elapsed() < Duration::from_secs(60) {
        frame(&mut h, vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(shown(h.state_mut()), "the diagram renders");
    for _ in 0..10 {
        frame(&mut h, vec![]);
    }
    (0..120).map(|_| frame(&mut h, vec![])).collect()
}

#[test]
fn d2_two_moving_icons_frame_time() {
    let still = icon_frames(false);
    let moving = icon_frames(true);
    eprintln!(
        "[d2, 2 moving icons, preview] animations off {}; on {}",
        stats(still),
        stats(moving)
    );
}

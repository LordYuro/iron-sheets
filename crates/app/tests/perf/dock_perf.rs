use crate::common::*;
use crate::general::{frame, quiet, stats};
use iron_sheets::command::Command;

#[test]
fn dock_idle_frame_three_leaves_sixty_tabs() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    for k in 0..60 {
        let p = fx.notes().join(format!("Tab note {k:02}.md"));
        std::fs::write(&p, "text\n").expect("write");
        h.state_mut().app().state.commands.push(Command::OpenPath {
            path: p,
            new_tab: true,
            line: None,
        });
        h.step();
    }
    settle(&mut h);
    let ids: Vec<u64> = h
        .state_mut()
        .app()
        .state
        .tabs
        .tabs
        .iter()
        .map(|t| t.id)
        .collect();
    for id in [ids[0], ids[1]] {
        split_off(&mut h.state_mut().app().state, id);
        settle(&mut h);
    }
    assert_eq!(h.state_mut().app().state.ui.dock.leaves(), 3);
    quiet(&mut h);
    let idle: Vec<_> = (0..300).map(|_| frame(&mut h, vec![])).collect();
    println!("dock idle frame, 3 leaves / 60 tabs: {}", stats(idle));
}

#[test]
fn file_tree_frame_with_one_and_two_tree_instances() {
    let fx = Fx::new();
    let big = fx.notes().join("big");
    for d in 0..20 {
        let dir = big.join(format!("d{d:02}"));
        std::fs::create_dir_all(&dir).expect("dir");
        for f in 0..100 {
            std::fs::write(dir.join(format!("f{f:03}.md")), "x\n").expect("write");
        }
    }
    let mut h = harness(fx.opts(vec![fx.notes()]));
    h.state_mut()
        .app()
        .state
        .commands
        .push(Command::SetSidebarView(
            iron_sheets::state::SidebarView::Files,
        ));
    settle(&mut h);
    let st = &mut h.state_mut().app().state;
    st.tree.set_expanded(&big, true);
    for d in 0..20 {
        st.tree.set_expanded(&big.join(format!("d{d:02}")), true);
    }
    settle(&mut h);
    let hover = |k: usize| {
        vec![egui::Event::PointerMoved(egui::pos2(
            120.0,
            150.0 + (k % 20) as f32 * 20.0,
        ))]
    };
    let run = |h: &mut _, what: &str| {
        quiet(h);
        let idle: Vec<_> = (0..300).map(|_| frame(h, vec![])).collect();
        let moved: Vec<_> = (0..300).map(|k| frame(h, hover(k))).collect();
        println!("{what}: idle {}, hover {}", stats(idle), stats(moved));
    };
    run(&mut h, "one file tree, 2000 rows open");
    h.state_mut().app().state.commands.push(Command::Dock(
        iron_sheets_app_core::layout::DockOp::AnotherTree,
    ));
    settle(&mut h);
    assert!(
        h.state_mut()
            .app()
            .state
            .ui
            .dock
            .layout
            .contains(iron_sheets::state::SidebarView::TREE_BASE)
    );
    run(&mut h, "two file trees in the sidebar, 2000 rows open each");
    let tree = iron_sheets::state::SidebarView::TREE_BASE;
    h.state_mut().app().state.ui.dock.layout.move_tabs(
        &[tree],
        iron_sheets_app_core::layout::Place::Area(iron_sheets_app_core::layout::Area::Main),
        0.5,
    );
    settle(&mut h);
    run(&mut h, "second file tree in the main area");
}

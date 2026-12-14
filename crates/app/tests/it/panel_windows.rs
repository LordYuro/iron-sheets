use crate::common::*;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use iron_sheets::command::Command;
use iron_sheets::state::{AppState, SidebarView};
use std::path::PathBuf;

type H = Harness<'static, Slot>;

fn st(h: &mut H) -> &mut AppState {
    &mut h.state_mut().app().state
}

fn strip_icon(h: &H, label: &str) -> egui::Rect {
    h.query_all_by_label(label)
        .find(|n| n.accesskit_node().role() == egui::Role::Button)
        .map(|n| n.rect())
        .unwrap_or_else(|| panic!("strip icon {label}"))
}

fn drag(h: &mut H, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.step();
    h.event(Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for k in 1..=12 {
        h.event(Event::PointerMoved(from + (to - from) * (k as f32 / 12.0)));
        h.step();
    }
    h.event(Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.step();
    settle(h);
}

fn right_click_at(h: &mut H, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    settle(h);
}

fn in_window(h: &mut H, id: u64) -> bool {
    st(h)
        .ui
        .dock
        .state
        .find_tab(&id)
        .is_some_and(|p| !p.surface.is_main())
}

fn window_rect(h: &H, title: &str) -> egui::Rect {
    h.get_by_label(title).rect()
}

fn move_window_away(h: &mut H, title: &str) {
    let w = window_rect(h, title);
    let at = egui::pos2(w.center().x, w.top() + 8.0);
    drag(h, at, at + egui::vec2(420.0, 80.0));
}

fn label_in(h: &H, label: &str, area: egui::Rect) -> Pos2 {
    h.query_all_by_label(label)
        .map(|n| n.rect())
        .find(|r| area.contains(r.center()))
        .unwrap_or_else(|| panic!("{label} inside {area:?}"))
        .center()
}

#[test]
fn a_sidebar_panel_dragged_out_of_the_app_gets_its_own_window_and_comes_back() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    st(&mut h).commands.push(Command::OpenPath {
        path: fx.notes().join("Reading.md"),
        new_tab: false,
        line: None,
    });
    settle(&mut h);
    let outline = SidebarView::Outline.tab_id();
    let from = strip_icon(&h, "Outline").center();
    drag(&mut h, from, egui::pos2(-60.0, 400.0));
    assert_eq!(st(&mut h).ui.dock.windows(), 1, "a window for the panel");
    assert!(in_window(&mut h, outline), "the outline is in it");
    assert!(st(&mut h).ui.dock.side.find_tab(&outline).is_none());
    move_window_away(&mut h, "Outline - iron sheets");
    let w = window_rect(&h, "Outline - iron sheets");
    label_in(&h, "Books", w);
    shot(&mut h, "panel_window_outline");
    h.state_mut().app().on_quit();
    drop(h);

    let mut h = harness(fx.opts(vec![fx.notes()]));
    settle(&mut h);
    assert!(
        in_window(&mut h, outline),
        "the window comes back after a restart"
    );
    let tab = h
        .query_all_by_label("Outline panel")
        .find(|n| n.accesskit_node().role() == egui::Role::Tab)
        .map(|n| n.rect())
        .expect("outline tab in its window");
    right_click_at(&mut h, tab.center());
    h.get_by_label("Move to the sidebar").click();
    settle(&mut h);
    assert_eq!(st(&mut h).ui.dock.windows(), 0);
    assert!(
        st(&mut h).ui.dock.side.find_tab(&outline).is_some(),
        "back in the sidebar"
    );
}

#[test]
fn the_files_panel_dragged_out_opens_a_second_tree_with_its_own_focus() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes(), fx.journal()]));
    st(&mut h)
        .commands
        .push(Command::SetSidebarView(SidebarView::Files));
    settle(&mut h);
    let files = SidebarView::Files.tab_id();
    let from = strip_icon(&h, "Files").center();
    drag(&mut h, from, egui::pos2(-60.0, 400.0));
    let tree = SidebarView::TREE_BASE;
    assert_eq!(st(&mut h).ui.dock.windows(), 1);
    assert!(in_window(&mut h, tree), "a new tree in a window");
    assert!(
        st(&mut h).ui.dock.side.find_tab(&files).is_some(),
        "the sidebar keeps its tree"
    );
    move_window_away(&mut h, "File tree 2 - iron sheets");
    let w = window_rect(&h, "File tree 2 - iron sheets");
    let projects = label_in(&h, "Projects", w);
    ctrl_click(&mut h, projects);
    let journal = label_in(&h, "journal", w);
    ctrl_click(&mut h, journal);
    right_click_at(&mut h, journal);
    h.get_by_label("Show only these 2 folders").click();
    settle(&mut h);
    assert_eq!(
        st(&mut h).tree.focus(),
        None,
        "the sidebar tree is untouched"
    );
    assert_eq!(
        st(&mut h).tree.focus(),
        None,
        "the sidebar tree is untouched"
    );
    let want: Vec<PathBuf> = vec![fx.notes().join("Projects"), fx.journal()];
    let saved = |h: &mut H| {
        st(h).dock_layout.as_ref().and_then(|l| {
            l.trees
                .iter()
                .find(|t| t.id == tree)
                .map(|t| t.focus.clone())
        })
    };
    assert_eq!(
        saved(&mut h),
        Some(want.clone()),
        "two folders in the window's tree"
    );
    label_in(&h, "Plan.md", w);
    shot(&mut h, "panel_window_second_tree");
    h.state_mut().app().on_quit();
    drop(h);

    let mut h = harness(fx.opts(vec![fx.notes(), fx.journal()]));
    settle(&mut h);
    assert!(in_window(&mut h, tree), "the second tree comes back");
    assert_eq!(saved(&mut h), Some(want), "with its focus");
    assert_eq!(st(&mut h).tree.focus(), None);
    shot(&mut h, "panel_window_second_tree_restored");
}

#[test]
fn several_folders_and_a_root_can_be_shown_only() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes(), fx.journal()]));
    st(&mut h)
        .commands
        .push(Command::SetSidebarView(SidebarView::Files));
    settle(&mut h);
    let at = h.get_by_label("journal").rect().center();
    right_click_at(&mut h, at);
    h.get_by_label("Show only this folder").click();
    settle(&mut h);
    assert_eq!(
        st(&mut h).tree.focuses(),
        [fx.journal()],
        "a root can be the focus"
    );
    h.get_by_label("Show the whole tree (Esc)").click();
    settle(&mut h);
    assert!(st(&mut h).tree.focuses().is_empty());
    let at = h.get_by_label("Projects").rect().center();
    ctrl_click(&mut h, at);
    let at = h.get_by_label("journal").rect().center();
    ctrl_click(&mut h, at);
    assert!(
        !st(&mut h).tree.is_expanded(&fx.notes().join("Projects")),
        "ctrl+click picks, not opens"
    );
    right_click_at(&mut h, at);
    h.get_by_label("Show only these 2 folders").click();
    settle(&mut h);
    assert_eq!(
        st(&mut h).tree.focuses(),
        [fx.notes().join("Projects"), fx.journal()]
    );
    assert_eq!(h.query_all_by_label("Stop showing this folder").count(), 2);
    shot(&mut h, "tree_two_folders_shown");
    h.query_all_by_label("Stop showing this folder")
        .next()
        .expect("close")
        .click();
    settle(&mut h);
    assert_eq!(st(&mut h).tree.focuses(), [fx.journal()]);
}

fn ctrl_click(h: &mut H, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.event(Event::ModifiersChanged(Modifiers::COMMAND));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::COMMAND,
        });
        h.step();
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    settle(h);
}

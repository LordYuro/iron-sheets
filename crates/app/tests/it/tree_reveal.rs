use crate::common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;

#[test]
fn opening_a_note_leaves_the_tree_alone_until_reveal_is_asked() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    settle(&mut h);
    let plan = fx.notes().join("Projects").join("Plan.md");
    h.state_mut().app().state.commands.push(Command::OpenPath {
        path: plan,
        new_tab: false,
        line: None,
    });
    settle(&mut h);
    assert!(
        h.query_by_role_and_label(Role::TreeItem, "Plan.md")
            .is_none(),
        "the collapsed folder stays collapsed"
    );
    h.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::R,
    );
    settle(&mut h);
    assert!(
        h.query_by_role_and_label(Role::TreeItem, "Plan.md")
            .is_some()
    );
    shot(&mut h, "tree_reveal_on_demand");

    h.state_mut().app().state.config.tree_follow_active = true;
    h.state_mut().app().state.commands.push(Command::OpenPath {
        path: fx.notes().join("Projects").join("Archive").join("Old.md"),
        new_tab: true,
        line: None,
    });
    settle(&mut h);
    assert!(
        h.query_by_role_and_label(Role::TreeItem, "Old.md")
            .is_some(),
        "with the setting on, the opened note is revealed"
    );
}

use crate::common::*;
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;
use iron_sheets_core::workspace::Workspace;

#[test]
fn a_setting_changed_for_one_workspace_does_not_leak_into_another() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    {
        let st = &mut h.state_mut().app().state;
        st.store.save(&Workspace::new("other")).unwrap();
        st.settings.open = true;
        st.settings.search = "line numbers".into();
    }
    settle(&mut h);
    let global = h.state_mut().app().state.config.show_line_numbers;
    h.get_by_label_contains("This workspace (").click();
    settle(&mut h);
    h.get_by_label("Show line numbers").click();
    settle(&mut h);
    assert_ne!(h.state_mut().app().state.config.show_line_numbers, global);
    h.get_by_label("Set for this workspace");
    shot(&mut h, "settings_workspace_override");

    let switch = |h: &mut egui_kittest::Harness<'static, Slot>, name: &str| {
        h.state_mut()
            .app()
            .state
            .commands
            .push(Command::SwitchWorkspace(name.into()));
        settle(h);
        assert_eq!(h.state_mut().app().state.workspace.name, name);
    };
    switch(&mut h, "other");
    assert_eq!(h.state_mut().app().state.config.show_line_numbers, global);
    assert!(h.query_by_label("Set for this workspace").is_none());
    shot(&mut h, "settings_workspace_other");
    switch(&mut h, "test");
    assert_ne!(h.state_mut().app().state.config.show_line_numbers, global);

    h.get_by_label("Use the value for all workspaces").click();
    settle(&mut h);
    h.state_mut().app().state.settings.search = "port settings".into();
    settle(&mut h);
    shot(&mut h, "settings_import_export");
    assert!(h.query_all_by_label("Export settings").next().is_some());
    assert!(h.query_all_by_label("Import settings").next().is_some());
    h.state_mut().app().state.settings.search = "autosave delay".into();
    settle(&mut h);
    h.get_by_label("Applies to all workspaces");
    let st = &mut h.state_mut().app().state;
    assert_eq!(st.config.show_line_numbers, global);
    assert!(st.workspace.settings.is_empty());
    st.save_config_now();
    assert_eq!(
        iron_sheets_core::config::AppConfig::load(&fx.dirs()).show_line_numbers,
        global
    );
}

fn open_settings(h: &mut egui_kittest::Harness<'static, Slot>, search: &str) {
    let st = &mut h.state_mut().app().state;
    st.settings.open = true;
    st.settings.search = search.into();
    settle(h);
}

#[test]
fn a_global_change_shows_no_workspace_mark_even_for_one_frame() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    open_settings(&mut h, "line numbers");
    h.get_by_label("Show line numbers").click();
    for _ in 0..3 {
        h.step();
        assert!(h.query_by_label("Set for this workspace").is_none());
    }
}

#[test]
fn a_workspace_pin_equal_to_the_global_value_stays_until_reset() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    open_settings(&mut h, "line numbers");
    let global = h.state_mut().app().state.config.show_line_numbers;
    h.get_by_label_contains("This workspace (").click();
    settle(&mut h);
    h.get_by_label("Show line numbers").click();
    settle(&mut h);
    h.get_by_label("Show line numbers").click();
    settle(&mut h);
    let st = &mut h.state_mut().app().state;
    assert_eq!(st.config.show_line_numbers, global);
    assert!(
        st.workspace
            .settings
            .get("show_line_numbers")
            .is_some_and(|v| *v == global)
    );
    h.get_by_label("Set for this workspace");
    h.get_by_label("Use the value for all workspaces").click();
    settle(&mut h);
    assert!(h.state_mut().app().state.workspace.settings.is_empty());
    assert!(h.query_by_label("Set for this workspace").is_none());
}

#[test]
fn a_half_typed_text_setting_never_reaches_the_global_config() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    open_settings(&mut h, "attachment subfolder");
    h.get_by_label_contains("This workspace (").click();
    settle(&mut h);
    let global = h
        .state_mut()
        .app()
        .state
        .config_global
        .attachment_subfolder
        .clone();
    h.get_by_label("Attachment subfolder name").click();
    settle(&mut h);
    h.get_by_label("Attachment subfolder name").type_text("xyz");
    settle(&mut h);
    {
        let st = &mut h.state_mut().app().state;
        st.config_gen += 1;
        st.save_config_async();
    }
    settle(&mut h);
    let st = &mut h.state_mut().app().state;
    assert_eq!(st.config_global.attachment_subfolder, global);
    assert!(!st.workspace.settings.contains_key("attachment_subfolder"));
    h.state_mut().app().on_quit();
    let st = &mut h.state_mut().app().state;
    let typed = format!("{global}xyz");
    assert_eq!(
        iron_sheets_core::config::AppConfig::load(&fx.dirs()).attachment_subfolder,
        global
    );
    assert!(
        st.store
            .load("test")
            .unwrap()
            .settings
            .get("attachment_subfolder")
            .is_some_and(|v| *v == typed.as_str())
    );
}

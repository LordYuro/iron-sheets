use crate::common::*;
use crate::narrow::cut_off;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use iron_sheets::command::Command;
use iron_sheets::settings::Section;
use iron_sheets::state::{AppState, SidebarView};
use iron_sheets_core::config::ViewMode;
use std::time::{Duration, Instant};

type H = Harness<'static, Slot>;

fn st(h: &mut H) -> &mut AppState {
    &mut h.state_mut().app().state
}

fn open(h: &mut H, path: std::path::PathBuf, view: ViewMode) {
    st(h).commands.push(Command::OpenPath {
        path,
        new_tab: true,
        line: None,
    });
    st(h).commands.push(Command::SetViewMode(view));
    settle(h);
}

fn wait(h: &mut H, what: &str, f: impl Fn(&mut H) -> bool) {
    let t = Instant::now();
    while !f(h) {
        assert!(
            t.elapsed() < Duration::from_secs(15),
            "timeout waiting for {what}"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn labels(h: &H) -> Vec<String> {
    h.query_all_by(|a| a.role() == Role::Label)
        .filter_map(|n| n.accesskit_node().value())
        .collect()
}

fn tooltip_of(h: &mut H, name: &str) -> Vec<String> {
    h.event(Event::PointerGone);
    for _ in 0..3 {
        h.step();
    }
    let before = labels(h);
    h.get_by_label(name).hover();
    for _ in 0..4 {
        h.step();
    }
    let tip = labels(h)
        .into_iter()
        .filter(|l| !before.contains(l))
        .collect();
    h.event(Event::PointerGone);
    for _ in 0..3 {
        h.step();
    }
    tip
}

fn check_find_bar(h: &mut H, what: &str) {
    let q = h.get_by_label("Find in note").rect();
    let close = h
        .query_all_by_label("Close")
        .map(|n| n.rect())
        .find(|r| (r.center().y - q.center().y).abs() < 4.0 && r.left() > q.right());
    assert!(close.is_some(), "{what}: close sits on the query row");
    let toggle = h.get_by_label("Show/hide replace").rect();
    assert!(
        (toggle.center().y - q.center().y).abs() < 4.0,
        "{what}: replace toggle on the query row"
    );
    assert!(
        h.query_by_label("Replace…").is_none(),
        "{what}: no Replace… toggle label"
    );
    let field = h.get_by_label("Replace with").rect();
    let all = h.get_by_label("Replace all").rect();
    assert!(field.top() > q.bottom(), "{what}: replace field on row 2");
    assert!(
        (field.left() - q.left()).abs() < 1.0,
        "{what}: replace field lines up with the query"
    );
    assert!(
        (all.center().y - field.center().y).abs() < 4.0,
        "{what}: Replace all next to the replace field"
    );
    let window = h.ctx.content_rect();
    let bad = cut_off(h, window);
    assert!(bad.is_empty(), "{what}: cut off:\n{}", bad.join("\n"));
}

#[test]
fn find_bar_has_a_stable_query_row_and_a_replace_row() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    open(&mut h, fx.notes().join("Welcome.md"), ViewMode::Source);
    open(&mut h, fx.notes().join("Ideas.md"), ViewMode::Source);
    h.key_press_modifiers(Modifiers::COMMAND, Key::H);
    settle(&mut h);
    check_find_bar(&mut h, "full width");
    shot(&mut h, "panels_find_full");
    let tip = tooltip_of(&mut h, "Show/hide replace");
    assert!(
        tip.iter().any(|t| t.contains("Ctrl+H")),
        "toggle tooltip names the shortcut: {tip:?}"
    );
    h.key_press(Key::Escape);
    settle(&mut h);
    let welcome = st(&mut h).tabs.tabs[0].id;
    split_off(st(&mut h), welcome);
    settle(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::H);
    settle(&mut h);
    check_find_bar(&mut h, "split pane");
    shot(&mut h, "panels_find_split");
}

#[test]
fn find_bar_fits_a_narrow_pane_also_with_a_regex_error() {
    let fx = Fx::new();
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.sidebar_width = 250.0;
    let mut h = harness(o);
    h.set_size(egui::vec2(600.0, 720.0));
    open(&mut h, fx.notes().join("Ideas.md"), ViewMode::Source);
    h.key_press_modifiers(Modifiers::COMMAND, Key::H);
    settle(&mut h);
    let pane = h.get_by_label("Find in note").rect().left();
    assert!(600.0 - pane < 360.0, "a narrow pane: starts at {pane}");
    check_find_bar(&mut h, "narrow pane");
    h.get_by_label("Regular expression").click();
    settle(&mut h);
    h.get_by_label("Find in note").type_text("(");
    settle(&mut h);
    check_find_bar(&mut h, "narrow pane, bad regex");
    shot(&mut h, "panels_find_narrow");
}

fn open_settings(h: &mut H, section: Section) {
    let st = st(h);
    st.settings.open = true;
    st.settings.section = section;
    settle(h);
}

#[test]
fn keyboard_record_sits_right_after_its_shortcut() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    open_settings(&mut h, Section::Keyboard);
    let removes: Vec<Rect> = h
        .query_all_by(|a| a.label().is_some_and(|l| l.starts_with("Remove ")))
        .map(|n| n.rect())
        .collect();
    let records: Vec<Rect> = h.query_all_by_label("Record").map(|n| n.rect()).collect();
    assert!(records.len() > 3, "several rows");
    let mut checked = 0;
    for r in &records {
        let Some(x) = removes
            .iter()
            .filter(|x| (x.center().y - r.center().y).abs() < 3.0)
            .map(Rect::right)
            .reduce(f32::max)
        else {
            continue;
        };
        checked += 1;
        assert!(
            r.left() - x < 16.0 && r.left() >= x,
            "Record {r:?} is far from its shortcut ending at {x}"
        );
    }
    assert!(checked > 3, "rows with a shortcut");
    assert!(
        records
            .iter()
            .all(|r| (r.left() - records[0].left()).abs() < 0.5),
        "Record keeps one column"
    );
    shot(&mut h, "panels_keyboard");
}

fn group<'a>(h: &'a H, name: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_role_and_label(Role::Button, name)
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("group header")
}

#[test]
fn a_keyboard_group_header_collapses_its_rows() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    open_settings(&mut h, Section::Keyboard);
    let save = {
        let st = st(&mut h);
        let i = st.keymap.index_of("file.save").expect("id");
        iron_sheets_app_core::i18n::tr(st.keymap.entries[i].title).to_string()
    };
    assert!(h.query_by_label(&save).is_some());
    group(&h, "File").click();
    settle(&mut h);
    shot(&mut h, "panels_keyboard_file_closed");
    assert!(h.query_by_label(&save).is_none(), "File rows hidden");
    group(&h, "File").click();
    settle(&mut h);
    assert!(h.query_by_label(&save).is_some(), "open again");
}

#[test]
fn keyboard_page_has_one_search_box_that_filters_commands() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    open_settings(&mut h, Section::Keyboard);
    assert_eq!(
        h.query_all_by(|a| a.role() == Role::TextInput).count(),
        1,
        "one search box"
    );
    assert!(
        h.query_by_label("Search settings").is_none(),
        "named for what it does here"
    );
    let title = {
        let st = st(&mut h);
        let i = st.keymap.index_of("view.sync").expect("id");
        iron_sheets_app_core::i18n::tr(st.keymap.entries[i].title).to_string()
    };
    h.get_by_label("Filter commands").type_text("synchronized");
    settle(&mut h);
    assert_eq!(
        st(&mut h).settings.section,
        Section::Keyboard,
        "stays on the page"
    );
    h.get_by_label(&title);
    assert!(
        h.query_all_by_label("Record").count() <= 3,
        "the filter narrowed the table"
    );
    h.get_by_label("Find by shortcut");
    shot(&mut h, "panels_keyboard_filter");
}

#[test]
fn settings_subsections_stay_on_one_line() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    let mut bad = Vec::new();
    for s in Section::ALL {
        if s == Section::Keyboard {
            continue;
        }
        open_settings(&mut h, s);
        for n in h.query_all_by(|a| a.label().is_some_and(|l| l.starts_with("Jump to "))) {
            if n.rect().height() > 22.0 {
                bad.push(format!("{:?} {:?}", n.accesskit_node().label(), n.rect()));
            }
        }
    }
    open_settings(&mut h, Section::General);
    shot(&mut h, "panels_settings_nav");
    assert!(bad.is_empty(), "wrapped:\n{}", bad.join("\n"));
}

#[test]
fn toolbar_arrows_share_one_column() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    open_settings(&mut h, Section::Toolbars);
    let xs: Vec<f32> = h
        .query_all_by(|a| {
            a.label()
                .is_some_and(|l| l.starts_with("Move ") && l.ends_with(" down"))
        })
        .map(|n| n.rect().left())
        .collect();
    assert!(xs.len() > 3, "sidebar views listed: {xs:?}");
    assert!(
        xs.iter().all(|x| (x - xs[0]).abs() < 0.5),
        "arrows in one column: {xs:?}"
    );
    shot(&mut h, "panels_toolbars");
}

#[test]
fn symbol_insert_modes_are_labelled_with_examples() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    st(&mut h)
        .commands
        .push(Command::SetSidebarView(SidebarView::Symbols));
    settle(&mut h);
    h.get_by_label("Insert as:");
    for (chip, example) in [
        ("Auto", "#sym.alpha"),
        ("Name", "alpha"),
        ("#sym.name", "#sym.alpha"),
        ("Char", "α"),
    ] {
        let tip = tooltip_of(&mut h, chip);
        assert!(
            tip.iter().any(|t| t.contains(example)),
            "{chip}: tooltip {tip:?} lacks {example:?}"
        );
    }
    shot(&mut h, "panels_symbols");
}

#[cfg(feature = "typst")]
#[test]
fn typst_preview_shows_pages_and_hides_the_compile_time() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes(), fx.journal()]));
    open(&mut h, fx.journal().join("Report.typ"), ViewMode::Preview);
    wait(&mut h, "pages", |h| h.query_by_label("1 page").is_some());
    settle(&mut h);
    assert!(
        !labels(&h).iter().any(|l| l.ends_with(" ms")),
        "no compile time in the toolbar"
    );
    let tip = tooltip_of(&mut h, "1 page");
    assert!(
        tip.iter().any(|t| t.contains(" ms")),
        "time in the tooltip: {tip:?}"
    );
    shot(&mut h, "panels_typst_pages");
}

#[cfg(feature = "git")]
#[test]
fn git_panel_shows_the_real_git_identity() {
    use iron_sheets_app_core::git::{GitAvailability, GitModule};
    let git = |dir: &std::path::Path, args: &[&str]| {
        std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let fx = Fx::new();
    if !git(&fx.notes(), &["init", "-b", "main"]) {
        return;
    }
    git(&fx.notes(), &["config", "user.email", "ann@example.org"]);
    git(&fx.notes(), &["config", "user.name", "Ann Real"]);
    git(&fx.notes(), &["add", "."]);
    git(&fx.notes(), &["commit", "-m", "init"]);
    std::fs::write(fx.notes().join("Ideas.md"), "changed\n").expect("write");
    let mut h = harness(fx.opts(vec![fx.notes()]));
    wait(&mut h, "git ready", |h| {
        GitModule::of(st(h)).is_some_and(|g| g.snapshot().availability == GitAvailability::Ready)
    });
    st(&mut h)
        .commands
        .push(Command::SetSidebarView(SidebarView::Git));
    settle(&mut h);
    h.get_by_label("Commits as Ann Real <ann@example.org>");
    shot(&mut h, "panels_git_identity");
}

#[test]
fn keyboard_filter_links_to_matching_options_in_other_pages() {
    let fx = Fx::new();
    let mut h = harness(fx.opts(vec![fx.notes()]));
    open_settings(&mut h, Section::Keyboard);
    h.get_by_label("Filter commands").type_text("font");
    settle(&mut h);
    h.get_by_label_contains("matching options in other pages")
        .click();
    settle(&mut h);
    assert_ne!(st(&mut h).settings.section, Section::Keyboard);
    assert_eq!(st(&mut h).settings.search, "font", "the query stays");
    h.get_by_label("Editor font size");
    h.get_by_label("Search settings");
    shot(&mut h, "panels_keyboard_to_options");
}

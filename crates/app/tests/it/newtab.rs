use crate::common::*;
use egui::{Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;
use iron_sheets::state::AppState;
use std::time::Duration;

type H = Harness<'static, Slot>;

fn st(h: &mut H) -> &mut AppState {
    &mut h.state_mut().app().state
}

fn ready(fx: &Fx, f: impl FnOnce(&mut iron_sheets_core::config::AppConfig)) -> H {
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.theme = iron_sheets_core::config::ThemePref::Dark;
    f(&mut o.config);
    let mut h = harness(o);
    h.ctx
        .set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
    h.set_size(vec2(1000.0, 640.0));
    wait_background_idle(&mut h);
    h
}

fn wait_frames(h: &mut H, n: usize) {
    for _ in 0..n {
        h.step();
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(feature = "quotes")]
fn quotes_file(fx: &Fx) -> String {
    let p = fx.journal().join("quotes.txt");
    std::fs::write(&p, "Only quote here — Tester\n").expect("write");
    p.display().to_string()
}

#[test]
fn newtab_shows_the_background_image_and_quote_and_professional_mode_hides_them() {
    let fx = Fx::new();
    #[cfg(feature = "quotes")]
    let q = quotes_file(&fx);
    let img = fx.journal().join("picture.png").display().to_string();
    let mut h = ready(&fx, |c| {
        #[cfg(feature = "quotes")]
        {
            c.newtab_quotes_file = q;
        }
        c.newtab_images = vec![img.clone()];
    });
    wait_frames(&mut h, 40);
    #[cfg(feature = "quotes")]
    {
        h.get_by_role_and_label(Role::Label, "Only quote here");
        h.get_by_role_and_label(Role::Label, "— Tester");
    }
    let _ = shot(&mut h, "newtab_quote_image");
    assert!(
        st(&mut h).status.current().is_none(),
        "no error for a good image"
    );

    st(&mut h).commands.push(Command::ToggleProfessional);
    wait_frames(&mut h, 4);
    #[cfg(feature = "quotes")]
    assert!(
        h.query_by_label("Only quote here").is_none(),
        "professional mode hides the quote"
    );
    assert_eq!(
        st(&mut h).config.newtab_images,
        [img],
        "the stored setting is untouched"
    );
    h.get_by_role_and_label(Role::Button, "Professional mode");
    let size = st(&mut h).config.editor_font_size;
    st(&mut h).commands.push(Command::FontZoom(1));
    wait_frames(&mut h, 3);
    assert_eq!(
        st(&mut h).config.editor_font_size,
        size,
        "font zoom is a no-op in professional mode"
    );
    let _ = shot(&mut h, "newtab_professional");

    st(&mut h).commands.push(Command::ToggleProfessional);
    wait_frames(&mut h, 4);
    #[cfg(feature = "quotes")]
    h.get_by_role_and_label(Role::Label, "Only quote here");
    assert!(!st(&mut h).config.professional);
}

#[test]
fn a_bad_background_image_reports_once() {
    let fx = Fx::new();
    let mut h = ready(&fx, |c| c.newtab_images = vec!["/no/such/image.png".into()]);
    wait_frames(&mut h, 10);
    let n = st(&mut h).status.msgs.iter().filter(|m| m.error).count();
    assert_eq!(n, 1);
}

#[test]
fn builtin_theme_is_applied_and_a_bad_theme_file_falls_back_with_an_error() {
    let fx = Fx::new();
    let mut h = ready(&fx, |c| {
        c.theme_file = "sepia".into();
        c.theme = iron_sheets_core::config::ThemePref::Light;
    });
    assert_eq!(
        st(&mut h).ui.theme.model.ui.edit_bg,
        iron_sheets::theme_model::Rgba::rgb(0xf4, 0xec, 0xd8)
    );
    assert!(!st(&mut h).ui.theme.dark, "sepia is a light theme");
    let _ = shot(&mut h, "theme_sepia_newtab");

    let fx2 = Fx::new();
    let dir = iron_sheets_core::themes::themes_dir(&fx2.dirs());
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("broken.toml"), "name = \"x\"\nbase = = 1\n").expect("write");
    let mut h = ready(&fx2, |c| c.theme_file = "broken".into());
    let msg = st(&mut h)
        .status
        .msgs
        .iter()
        .find(|m| m.error)
        .map(|m| m.text.clone())
        .unwrap_or_default();
    assert!(
        msg.contains("broken.toml") && msg.contains("line 2"),
        "{msg}"
    );
    assert!(
        st(&mut h).ui.theme.dark,
        "fell back to the base theme (Dark here)"
    );
}

#[cfg(feature = "quotes")]
#[test]
fn quote_apostrophes_keep_their_glyph_and_the_space_before_them() {
    let fx = Fx::new();
    let p = fx.journal().join("quotes.txt");
    let quote = "You accept 'gotta' and they'll say it's fine — Tester";
    std::fs::write(&p, format!("{quote}\n")).expect("write");
    let q = p.display().to_string();
    let mut h = ready(&fx, |c| c.newtab_quotes_file = q);
    wait_frames(&mut h, 40);
    let shown = "You accept 'gotta' and they'll say it's fine";
    h.get_by_role_and_label(Role::Label, shown);
    h.get_by_role_and_label(Role::Label, "— Tester");
    let _ = shot(&mut h, "newtab_quote_apostrophes");
    let shapes = &h.output().shapes;
    let mut galleys = Vec::new();
    for c in shapes {
        if let egui::epaint::Shape::Text(t) = &c.shape
            && t.galley.text() == shown
        {
            galleys.push(t.galley.clone());
        }
    }
    let g = galleys.first().expect("the quote is painted as one galley");
    assert_eq!(g.text(), shown);
    assert!(
        g.job.sections.iter().all(|s| !s.format.italics),
        "no synthetic italics: egui skews each glyph from its own bottom, so an apostrophe drifts left"
    );
}

fn frames_for(h: &mut H, d: Duration) {
    let t = std::time::Instant::now();
    while t.elapsed() < d {
        h.step();
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(feature = "quotes")]
#[test]
fn an_edited_quotes_file_shows_on_the_next_new_tab_without_a_restart() {
    let fx = Fx::new();
    let p = fx.journal().join("quotes.txt");
    std::fs::write(&p, "Old words here — A\n").expect("write");
    let q = p.display().to_string();
    let mut h = ready(&fx, |c| c.newtab_quotes_file = q);
    wait_frames(&mut h, 40);
    h.get_by_role_and_label(Role::Label, "Old words here");

    std::fs::write(&p, "Fresh words here — B\n").expect("write");
    frames_for(&mut h, Duration::from_millis(2600));
    st(&mut h).commands.push(Command::NewTab);
    wait_frames(&mut h, 10);
    h.get_by_role_and_label(Role::Label, "Fresh words here");
    let _ = shot(&mut h, "newtab_quote_live");
    assert!(st(&mut h).status.msgs.iter().all(|m| !m.error));

    std::fs::write(&p, "# nothing\n").expect("write");
    frames_for(&mut h, Duration::from_millis(2600));
    st(&mut h).commands.push(Command::NewTab);
    wait_frames(&mut h, 10);
    h.get_by_role_and_label(Role::Label, "Fresh words here");
    let errors = st(&mut h).status.msgs.iter().filter(|m| m.error).count();
    assert_eq!(
        errors, 1,
        "a broken file reports once and keeps the last good quotes"
    );
}

#[test]
fn a_folder_of_background_images_is_listed_and_refreshed() {
    let fx = Fx::new();
    let dir = fx.dir.path().join("backgrounds");
    std::fs::create_dir_all(&dir).expect("dir");
    let pic = fx.journal().join("picture.png");
    std::fs::copy(&pic, dir.join("a.png")).expect("copy");
    std::fs::write(dir.join("notes.txt"), "not an image").expect("write");
    let folder = dir.display().to_string();
    let mut h = ready(&fx, |c| c.newtab_images = vec![folder]);
    wait_frames(&mut h, 40);
    assert_eq!(
        st(&mut h).ui.newtab.shown.as_deref(),
        Some(dir.join("a.png").as_path())
    );

    std::fs::copy(&pic, dir.join("b.png")).expect("copy");
    let b = dir.join("b.png").display().to_string();
    frames_for(&mut h, Duration::from_millis(2600));
    let ctx = h.ctx.clone();
    let list = iron_sheets::newtab::image_lines(&ctx, st(&mut h));
    assert_eq!(*list, [dir.join("a.png").display().to_string(), b.clone()]);
    st(&mut h).config.newtab_image_pick = b;
    st(&mut h).commands.push(Command::NewTab);
    wait_frames(&mut h, 20);
    assert_eq!(
        st(&mut h).ui.newtab.shown.as_deref(),
        Some(dir.join("b.png").as_path())
    );
    assert!(st(&mut h).status.msgs.iter().all(|m| !m.error));
    let _ = shot(&mut h, "newtab_image_folder");
}

#[test]
fn the_next_image_is_decoded_while_a_note_is_in_front_and_closed_pages_free_textures() {
    let fx = Fx::new();
    let dir = fx.dir.path().join("bgs");
    std::fs::create_dir_all(&dir).expect("dir");
    let pic = fx.journal().join("picture.png");
    for i in 0..6 {
        std::fs::copy(&pic, dir.join(format!("{i}.png"))).expect("copy");
    }
    let mut h = ready(&fx, |_| {});
    st(&mut h).commands.push(Command::OpenPath {
        path: fx.notes().join("Welcome.md"),
        new_tab: false,
        line: None,
    });
    wait_frames(&mut h, 4);
    st(&mut h).config.newtab_images = vec![dir.display().to_string()];
    st(&mut h).touch_config();
    frames_for(&mut h, Duration::from_millis(1000));
    assert_eq!(
        st(&mut h).ui.newtab.textures(),
        1,
        "the next pick is decoded ahead"
    );
    st(&mut h).ui.newtab.shown = None;
    st(&mut h).commands.push(Command::NewTab);
    h.step();
    assert!(
        st(&mut h).ui.newtab.shown.is_some(),
        "the new tab shows its image on its first frame"
    );
    for _ in 0..8 {
        st(&mut h).commands.push(Command::NewTab);
        wait_frames(&mut h, 6);
    }
    assert!(st(&mut h).ui.newtab.textures() <= 4);
    st(&mut h).commands.push(Command::OpenPath {
        path: fx.notes().join("Welcome.md"),
        new_tab: false,
        line: None,
    });
    wait_frames(&mut h, 4);
    assert!(
        st(&mut h).ui.newtab.textures() <= 1,
        "only the prefetched texture stays while no new-tab page is shown"
    );
}

#[test]
fn an_open_tab_keeps_its_image_when_the_folder_grows() {
    let fx = Fx::new();
    let dir = fx.dir.path().join("bgs");
    std::fs::create_dir_all(&dir).expect("dir");
    let pic = fx.journal().join("picture.png");
    std::fs::copy(&pic, dir.join("a.png")).expect("copy");
    let folder = dir.display().to_string();
    let mut h = ready(&fx, |c| c.newtab_images = vec![folder]);
    wait_frames(&mut h, 20);
    let first = st(&mut h).ui.newtab.shown.clone();
    assert_eq!(first.as_deref(), Some(dir.join("a.png").as_path()));
    for i in 0..30 {
        std::fs::copy(&pic, dir.join(format!("{i:02}.png"))).expect("copy");
    }
    frames_for(&mut h, Duration::from_millis(2600));
    let ctx = h.ctx.clone();
    assert_eq!(iron_sheets::newtab::image_lines(&ctx, st(&mut h)).len(), 31);
    wait_frames(&mut h, 4);
    assert_eq!(
        st(&mut h).ui.newtab.shown,
        first,
        "the tab keeps its picture"
    );
}

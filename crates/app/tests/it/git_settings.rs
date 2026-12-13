use crate::common::*;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use iron_sheets::command::Command;
use iron_sheets::state::{AppState, SidebarView};
use iron_sheets_app_core::git::GitModule;
use iron_sheets_core::workspace::WorkspaceStore;
use std::path::{Path, PathBuf};
use std::process::Command as SysCommand;
use std::time::{Duration, Instant};

type H = Harness<'static, Slot>;

fn st(h: &mut H) -> &mut AppState {
    &mut h.state_mut().app().state
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = SysCommand::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn wait(h: &mut H, what: &str, mut f: impl FnMut(&mut H) -> bool) {
    let t0 = Instant::now();
    loop {
        h.step();
        if f(h) {
            settle(h);
            return;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "timeout: {what}");
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn repos(h: &mut H) -> Vec<PathBuf> {
    GitModule::of(st(h)).map_or_else(Vec::new, |g| {
        g.snapshot()
            .repos
            .iter()
            .map(|r| r.repo_root.clone())
            .collect()
    })
}

fn search(h: &mut H, q: &str) {
    let s = st(h);
    s.settings.open = true;
    s.settings.search = q.into();
    settle(h);
}

fn enter(h: &mut H, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).click();
    h.step();
    h.get_by_role_and_label(Role::TextInput, label)
        .type_text(text);
    h.step();
    h.key_press(Key::Enter);
    settle(h);
}

#[test]
fn git_settings_limit_folders_hide_repos_and_set_the_author() {
    let fx = Fx::new();
    let notes = fx.notes();
    for sub in ["a", "b", "vendor/c"] {
        let dir = notes.join(sub);
        std::fs::create_dir_all(&dir).unwrap();
        if git(&dir, &["init", "-b", "main"]).is_none() {
            return;
        }
        std::fs::write(dir.join("x.md"), "x\n").unwrap();
    }
    let mut h = harness(fx.opts(vec![notes.clone()]));
    wait(&mut h, "three repos", |h| repos(h).len() == 3);

    search(&mut h, "Never look for repositories");
    enter(
        &mut h,
        "    Never look for repositories in these folders",
        "vendor",
    );
    assert_eq!(st(&mut h).workspace.git.exclude, ["vendor"]);
    wait(&mut h, "vendor/c left out", |h| {
        repos(h) == [notes.join("a"), notes.join("b")]
    });
    shot(&mut h, "git_settings_exclude");

    search(&mut h, "Repositories in the Git panel");
    h.get_by_label("notes/a").click();
    settle(&mut h);
    assert_eq!(st(&mut h).workspace.git.hidden_repos, [notes.join("a")]);
    shot(&mut h, "git_settings_repos");

    search(&mut h, "Git author email");
    enter(&mut h, "    Git author email", "ann@example.com");
    search(&mut h, "Author name in this workspace");
    enter(&mut h, "    Author name in this workspace", "Ann");
    let s = st(&mut h);
    assert_eq!(
        (s.config.git_email.as_str(), s.workspace.git.name.as_str()),
        ("ann@example.com", "Ann")
    );
    st(&mut h).settings.open = false;
    st(&mut h)
        .commands
        .push(Command::SetSidebarView(SidebarView::Git));
    settle(&mut h);
    assert!(h.query_by_label("Repository notes/a").is_none());
    assert!(h.query_by_label("Repository notes/b").is_some());
    h.get_by_label("Commits as Ann <ann@example.com>");
    shot(&mut h, "git_settings_panel");

    let b = notes.join("b");
    for (id, arg) in [("git.stage_all", ""), ("git.commit", "first")] {
        st(&mut h).commands.push(Command::Module {
            id,
            path: b.clone(),
            arg: arg.into(),
        });
    }
    wait(&mut h, "commit done", |h| {
        GitModule::of(st(h))
            .and_then(|g| g.last_outcome())
            .is_some_and(|o| o.op == "Commit")
    });
    let o = GitModule::of(st(&mut h)).and_then(|g| g.last_outcome().cloned());
    assert!(o.as_ref().is_some_and(|o| o.result.is_ok()), "{o:?}");
    assert_eq!(
        git(&b, &["log", "-1", "--format=%an <%ae>"]).as_deref(),
        Some("Ann <ann@example.com>\n")
    );
    let cfg = std::fs::read_to_string(b.join(".git").join("config")).unwrap();
    assert!(!cfg.contains("Ann"), "the repo config is untouched: {cfg}");

    wait(&mut h, "the workspace file has the git settings", |_| {
        WorkspaceStore::new(&fx.dirs())
            .load("test")
            .is_some_and(|w| w.git.name == "Ann" && w.git.exclude == ["vendor"])
    });
}

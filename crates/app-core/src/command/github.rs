use super::*;
use iron_sheets_core::config::MathSyntax;

fn to_latex(m: &str) -> Option<String> {
    #[cfg(feature = "typst")]
    return iron_sheets_typst::typst_math_to_latex(m);
    #[cfg(not(feature = "typst"))]
    {
        let _ = m;
        None
    }
}

pub(super) fn make_github_compatible(state: &mut CoreMut<'_>) {
    let Some(path) = state.tabs.active_path().map(Path::to_path_buf) else {
        return;
    };
    let Some(doc) = state.docs.get(&path).filter(|d| !d.read_only) else {
        return state.status.info(tr("The note is read-only"));
    };
    let syntax = state.config.math_syntax;
    let index = state.indexer.index();
    let Some(idx) = index.try_read() else {
        return state
            .status
            .info(tr("The index is busy: try again in a moment"));
    };
    let dir = path.parent().unwrap_or(Path::new(""));
    let link = |t: &str| {
        let p = idx.resolve_file(t, Some(&path))?;
        iron_sheets_core::relink::rel_path(dir, &p)
    };
    let math = |m: &str| match syntax {
        MathSyntax::Latex => Some(m.to_string()),
        MathSyntax::Auto if iron_sheets_md::looks_like_latex(m) => Some(m.to_string()),
        _ => to_latex(m),
    };
    let out = iron_sheets_md::github::github_edits(
        &doc.text,
        &iron_sheets_md::github::GithubHooks {
            math: &math,
            link: &link,
        },
    );
    drop(idx);
    let n = out.edits.len();
    if n > 0 {
        let edits = out
            .edits
            .into_iter()
            .map(|(range, insert)| Edit { range, insert })
            .collect();
        let tx = Transaction {
            edits,
            select: None,
            origin: Origin::Command,
        };
        let before = state
            .tabs
            .find(&path)
            .map(|i| state.tabs.tabs[i].sel.clone());
        let res = state
            .docs
            .get_mut(&path)
            .map(|d| d.apply_at(tx, before, std::time::Instant::now()));
        if let Some(Err(e)) = res {
            return state.status.error(fill(
                tr("The note could not be changed: {error}"),
                &[("error", &e.to_string())],
            ));
        }
    }
    match out.failed.first() {
        Some(first) => state.status.error(fill(
            tr("{count} formulas could not be converted to LaTeX, first: {formula}"),
            &[("count", &out.failed.len().to_string()), ("formula", first)],
        )),
        None if n == 0 => state
            .status
            .info(tr("The note is already GitHub compatible")),
        None => state.status.info(fill(
            tr("Made GitHub compatible: {count} changes, Undo restores them"),
            &[("count", &n.to_string())],
        )),
    }
}

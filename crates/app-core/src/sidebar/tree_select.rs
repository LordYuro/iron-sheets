use iron_sheets_core::tree::{TreeEntry, TreeRow};
use std::path::Path;

pub fn range(rows: &[TreeRow], from: &Path, to: &Path) -> Vec<TreeEntry> {
    let at = |p: &Path| rows.iter().position(|r| !r.skeleton && r.entry.path == p);
    let Some(j) = at(to) else {
        return Vec::new();
    };
    let i = at(from).unwrap_or(j);
    rows[i.min(j)..=i.max(j)]
        .iter()
        .filter(|r| !r.skeleton && !r.is_root)
        .map(|r| r.entry.clone())
        .collect()
}

pub fn toggle(marked: &mut Vec<TreeEntry>, e: &TreeEntry) {
    match marked.iter().position(|m| m.path == e.path) {
        Some(i) => drop(marked.remove(i)),
        None => marked.push(e.clone()),
    }
}

pub fn outermost(marked: &[TreeEntry]) -> Vec<TreeEntry> {
    marked
        .iter()
        .filter(|e| {
            !marked
                .iter()
                .any(|o| o.path != e.path && e.path.starts_with(&o.path))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_sheets_core::FileKind;
    use std::path::PathBuf;

    fn row(path: &str, depth: u16, is_dir: bool) -> TreeRow {
        TreeRow {
            depth,
            entry: entry(path, is_dir),
            expanded: false,
            is_root: depth == 0,
            skeleton: false,
            note: None,
            folder_note: None,
            empty: false,
        }
    }

    fn entry(path: &str, is_dir: bool) -> TreeEntry {
        TreeEntry {
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            path: PathBuf::from(path),
            is_dir,
            kind: FileKind::from_path(Path::new(path)),
        }
    }

    fn paths(v: &[TreeEntry]) -> Vec<&str> {
        v.iter().filter_map(|e| e.path.to_str()).collect()
    }

    fn rows() -> Vec<TreeRow> {
        let mut skel = row("", 2, false);
        skel.skeleton = true;
        vec![
            row("/r", 0, true),
            row("/r/a", 1, true),
            skel,
            row("/r/b.md", 1, false),
            row("/r/c.md", 1, false),
            row("/s", 0, true),
            row("/s/d.md", 1, false),
        ]
    }

    #[test]
    fn range_takes_the_shown_rows_between_both_ends_in_either_order() {
        let rows = rows();
        let r = |a: &str, b: &str| range(&rows, Path::new(a), Path::new(b));
        assert_eq!(paths(&r("/r/a", "/r/c.md")), ["/r/a", "/r/b.md", "/r/c.md"]);
        assert_eq!(paths(&r("/r/c.md", "/r/a")), ["/r/a", "/r/b.md", "/r/c.md"]);
        assert_eq!(
            paths(&r("/r/b.md", "/s/d.md")),
            ["/r/b.md", "/r/c.md", "/s/d.md"],
            "no workspace roots, no skeletons"
        );
        assert_eq!(paths(&r("/gone.md", "/r/b.md")), ["/r/b.md"], "lost anchor");
        assert!(r("/r/a", "/gone.md").is_empty());
    }

    #[test]
    fn toggle_adds_and_removes_one_entry() {
        let mut m = Vec::new();
        toggle(&mut m, &entry("/r/a", true));
        toggle(&mut m, &entry("/r/b.md", false));
        assert_eq!(paths(&m), ["/r/a", "/r/b.md"]);
        toggle(&mut m, &entry("/r/a", true));
        assert_eq!(paths(&m), ["/r/b.md"]);
    }

    #[test]
    fn outermost_drops_entries_inside_a_marked_folder() {
        let m = [
            entry("/r/a/x.md", false),
            entry("/r/a", true),
            entry("/r/ab.md", false),
            entry("/r/a/sub", true),
        ];
        assert_eq!(paths(&outermost(&m)), ["/r/a", "/r/ab.md"]);
    }
}

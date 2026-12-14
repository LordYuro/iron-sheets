use super::paragraphs::{LineCache, Sections};
use crate::state::AppState;
use egui::text::LayoutSection;
use egui::{Color32, Mesh, Rect, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use iron_sheets_app_core::editor::find_model::Match;
use iron_sheets_app_core::i18n::tr;
use iron_sheets_core::FileKind;
use std::hash::BuildHasher;

pub const ROW_H: f32 = 2.0;
const COL_W: f32 = 1.0;
const PAD: f32 = 4.0;
const MIN_SLIDER: f32 = 6.0;

const SETTLE: f64 = 0.4;

type Key = (u64, usize, usize, u64, u64, u8, bool, u16, usize);

type Run = (u32, u16, u16, Color32);

type Placed = ((u64, u32, u32), std::sync::Arc<Mesh>);

#[derive(Default)]
pub struct Mini {
    key: Option<Key>,
    runs: Vec<Run>,
    rows: Vec<(u64, u32, u32, u32)>,
    reused: Option<f64>,
    generation: u64,
    drag: Option<(f32, f32)>,
    mesh: Option<Placed>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reuse {
    None,
    Unit,
    Text,
}

pub fn reuse_of(old: Option<Key>, key: Key, pending: bool, settled: bool) -> Reuse {
    match old {
        Some(k)
            if (k.3, k.4, k.5, k.6, k.7, k.8) == (key.3, key.4, key.5, key.6, key.7, key.8)
                && !settled =>
        {
            if k.0 != key.0 || pending {
                Reuse::Text
            } else {
                Reuse::Unit
            }
        }
        _ => Reuse::None,
    }
}

pub fn width(state: &AppState, avail: f32) -> Option<f32> {
    let w = state.config.minimap_width.clamp(40.0, 200.0);
    (state.config.minimap && avail >= 3.0 * w).then_some(w)
}

pub fn scroll_of(units: usize, strip_h: f32, offset: f32, max_offset: f32) -> f32 {
    let total = units as f32 * ROW_H;
    if total <= strip_h || max_offset <= 0.0 {
        0.0
    } else {
        (offset / max_offset).clamp(0.0, 1.0) * (total - strip_h)
    }
}

pub fn unit_at(ys: &[f32], end: f32, y: f32) -> f32 {
    let Some(i) = ys.partition_point(|&t| t <= y).checked_sub(1) else {
        return 0.0;
    };
    let next = ys.get(i + 1).copied().unwrap_or(end);
    i as f32 + ((y - ys[i]) / (next - ys[i]).max(1e-3)).clamp(0.0, 1.0)
}

pub fn y_at(ys: &[f32], end: f32, u: f32) -> f32 {
    let Some(&last) = ys.last() else {
        return 0.0;
    };
    let i = (u.max(0.0) as usize).min(ys.len() - 1);
    let next = ys.get(i + 1).copied().unwrap_or(end.max(last));
    ys[i] + (u - i as f32).clamp(0.0, 1.0) * (next - ys[i])
}

pub fn summarize(
    line: &str,
    secs: &[LayoutSection],
    (cols, tab): (usize, usize),
    blocks: bool,
    plain: Color32,
    mut emit: impl FnMut(u16, u16, Color32),
) {
    let mut k = 0;
    let mut col = 0usize;
    let mut run: Option<(usize, usize, Color32)> = None;
    let mut votes: [(Color32, usize); 4] = [(plain, 0); 4];
    let mut span: Option<(usize, usize)> = None;
    for (b, c) in line.char_indices() {
        if col >= cols || c == '\n' || c == '\r' {
            break;
        }
        let w = if c == '\t' { tab - col % tab } else { 1 };
        if !c.is_whitespace() {
            while secs.get(k).is_some_and(|s| s.byte_range.end.0 <= b) {
                k += 1;
            }
            let color = secs
                .get(k)
                .filter(|s| s.byte_range.start.0 <= b)
                .map_or(plain, |s| s.format.color);
            if blocks {
                match &mut run {
                    Some((_, e, rc)) if *e == col && *rc == color => *e = col + 1,
                    _ => {
                        if let Some((a, e, rc)) = run.take() {
                            emit(a as u16, e as u16, rc);
                        }
                        run = Some((col, col + 1, color));
                    }
                }
            } else {
                span = Some((span.map_or(col, |s| s.0), col + 1));
                match votes.iter_mut().find(|v| v.0 == color) {
                    Some(v) => v.1 += 1,
                    None => {
                        if let Some(v) = votes.iter_mut().min_by_key(|v| v.1) {
                            *v = (color, 1);
                        }
                    }
                }
            }
        }
        col += w;
    }
    if let Some((a, e, rc)) = run {
        emit(a as u16, e as u16, rc);
    }
    if let Some((a, e)) = span {
        let best = votes.iter().max_by_key(|v| v.1).map_or(plain, |v| v.0);
        emit(a as u16, e as u16, best);
    }
}

struct Marks<'a> {
    hits: Option<(&'a [Match], usize)>,
    diff: &'a [super::gutter::DiffMark],
    peers: Vec<(usize, Color32)>,
}

pub fn show(
    ui: &mut Ui,
    strip: Rect,
    state: &mut AppState,
    ti: usize,
    hits: Option<(&[Match], usize)>,
) {
    #[cfg(feature = "codehl")]
    let code = state
        .modules
        .enabled(iron_sheets_app_core::modules::CODEHL)
        .then(|| crate::preview::markdown::codehl::SyntectHighlighter::shared(&state.waker));
    #[cfg(not(feature = "codehl"))]
    let code: Option<std::sync::Arc<crate::preview::markdown::codehl::SyntectHighlighter>> = None;
    let blocks = state.config.minimap_blocks;
    let tab_w = state.config.tab_width.max(1) as usize;
    let AppState {
        tabs,
        docs,
        ui: ustate,
        #[cfg(feature = "git")]
        modules,
        #[cfg(feature = "collab")]
        collab,
        ..
    } = state;
    let Some(tab) = tabs.tabs.get_mut(ti) else {
        return;
    };
    let Some(doc) = docs.get(&tab.path) else {
        return;
    };
    let Some(entry) = ustate.editor.cache.get_mut(&tab.id) else {
        return;
    };
    #[cfg(feature = "git")]
    let diff = super::diff_marks(ui, modules, &tab.path, doc);
    #[cfg(not(feature = "git"))]
    let diff: std::sync::Arc<[super::gutter::DiffMark]> = std::sync::Arc::from([]);
    #[cfg(feature = "collab")]
    let peers = super::view::peers(collab, &tab.path, doc)
        .into_iter()
        .map(|p| (p.sel.head, p.color))
        .collect();
    #[cfg(not(feature = "collab"))]
    let peers = Vec::new();
    let marks = Marks {
        hits,
        diff: &diff,
        peers,
    };
    let style = &ustate.theme.editor;
    let painter = ui.painter_at(strip);
    painter.rect_filled(strip, 0.0, ui.visuals().faint_bg_color);
    let resp = ui.interact(
        strip,
        egui::Id::NULL.with(("minimap", tab.id)),
        Sense::click_and_drag(),
    );
    resp.widget_info(|| WidgetInfo::labeled(Role::ScrollBar, true, tr("Minimap")));
    let lines = &entry.lines;
    let n = lines.len();
    let s = &mut tab.editor_scroll;
    if n == 0 {
        return;
    }
    let ys = lines.ys();
    let end = lines.content_height();
    let mm = scroll_of(n, strip.height(), s.offset, s.max_offset());
    let first = (mm / ROW_H) as usize;
    let count = ((strip.height() / ROW_H) as usize + 2).min(n - first.min(n));
    let cols = ((strip.width() - 2.0 * PAD) / COL_W).max(1.0) as u16;
    let current = entry.ver.is_some_and(|v| v.1 == doc.version);
    let coloured = doc.kind == FileKind::Markdown || entry.lang.is_some();
    let code = code.as_deref().filter(|_| coloured && entry.path != 1);
    let key = (
        doc.version,
        first,
        count,
        super::style_epoch(code, None),
        ustate.theme.generation,
        entry.path,
        blocks,
        cols,
        tab_w,
    );
    let now = ui.input(|i| i.time);
    let settled = entry.mini.reused.is_some_and(|t| now - t >= SETTLE);
    if current && (entry.mini.key != Some(key) || settled) {
        let code_hl = code.map(|c| c as &dyn crate::services::CodeHighlighter);
        let src = super::lazy_sections(
            entry.path,
            entry.big.as_ref(),
            doc.kind,
            style,
            code_hl,
            None,
            None,
            (entry.lang.as_deref(), Some(&entry.chunks)),
        );
        let edited = entry.mini.key.is_some_and(|k| k.0 != key.0);
        let reuse = reuse_of(entry.mini.key, key, entry.mini.reused.is_some(), settled);
        let mini = &mut entry.mini;
        let any = fill(
            mini,
            lines,
            &doc.text,
            src.as_ref().map(|s| s as &dyn Sections),
            first..first + count,
            (cols as usize, tab_w),
            (blocks, reuse),
            style.text,
        );
        if reuse == Reuse::None {
            mini.reused = None;
        } else if any && edited {
            mini.reused = Some(now);
        }
        mini.generation += 1;
        mini.key = Some(key);
    }
    if let Some(t) = entry.mini.reused {
        let left = (t + SETTLE - now).max(0.0);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    let top = strip.top() - mm;
    let x0 = strip.left() + PAD;
    let place = (entry.mini.generation, top.to_bits(), x0.to_bits());
    if entry.mini.mesh.as_ref().is_none_or(|m| m.0 != place) {
        let mut mesh = Mesh::default();
        for &(row, a, b, c) in &entry.mini.runs {
            let y = top + row as f32 * ROW_H;
            mesh.add_colored_rect(
                Rect::from_min_max(
                    pos2(x0 + f32::from(a) * COL_W, y),
                    pos2(x0 + f32::from(b) * COL_W, y + ROW_H * 0.75),
                ),
                c.gamma_multiply(0.85),
            );
        }
        entry.mini.mesh = Some((place, std::sync::Arc::new(mesh)));
    }
    if let Some((_, m)) = &entry.mini.mesh {
        painter.add(egui::Shape::mesh(std::sync::Arc::clone(m)));
    }
    let mut mesh = Mesh::default();
    paint_marks(
        &mut mesh,
        &marks,
        lines,
        (strip, top),
        first..first + count,
        ui,
    );
    if !mesh.is_empty() {
        painter.add(egui::Shape::mesh(mesh));
    }
    let t = unit_at(&ys, end, s.offset);
    let b = unit_at(&ys, end, s.offset + s.viewport_h);
    let h = ((b - t) * ROW_H).max(MIN_SLIDER);
    let h = h.min(strip.height());
    let y = (top + t * ROW_H).min(strip.bottom() - h).max(strip.top());
    let slider = Rect::from_min_size(pos2(strip.left(), y), vec2(strip.width(), h));
    let a = if resp.dragged() {
        0.28
    } else if resp.hovered() {
        0.2
    } else {
        0.12
    };
    painter.rect_filled(slider, 0.0, ui.visuals().text_color().gamma_multiply(a));
    let jump_to = |y: f32| {
        let u = (y - top) / ROW_H;
        y_at(&ys, end, u) - s.viewport_h / 2.0
    };
    let short = n as f32 * ROW_H <= strip.height();
    let track = strip.height() - h;
    let scale = s.max_offset() / track.max(1.0);
    let dragged_to = |base: f32, dy: f32| {
        if short {
            y_at(&ys, end, unit_at(&ys, end, base) + dy / ROW_H)
        } else {
            base + dy * scale
        }
    };
    let press = ui.input(|i| i.pointer.press_origin());
    let mut target = None;
    if resp.drag_started()
        && let Some(p) = press
    {
        let base = if slider.contains(p) {
            s.offset
        } else {
            jump_to(p.y)
        };
        entry.mini.drag = Some((p.y, base));
        target = Some(base);
    }
    if resp.dragged()
        && let (Some((y0, base)), Some(p)) = (entry.mini.drag, resp.interact_pointer_pos())
    {
        target = Some(dragged_to(base, p.y - y0));
    }
    if resp.drag_stopped() {
        entry.mini.drag = None;
    }
    if resp.clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        target = Some(jump_to(p.y));
    }
    if resp.hovered() {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy != 0.0 {
            target = Some(s.offset - dy);
        }
    }
    if let Some(y) = target {
        let y = y.clamp(0.0, s.max_offset());
        s.force = Some(y);
        s.follow = None;
        entry.view.self_scrolled = true;
        ui.ctx().request_repaint();
    }
}

#[allow(clippy::too_many_arguments)]
fn fill(
    mini: &mut Mini,
    lines: &LineCache,
    text: &str,
    src: Option<&dyn Sections>,
    rows: std::ops::Range<usize>,
    cols: (usize, usize),
    (blocks, reuse): (bool, Reuse),
    plain: Color32,
) -> bool {
    let old_runs = std::mem::take(&mut mini.runs);
    let old: rustc_hash::FxHashMap<u64, (u32, u32)> = match reuse {
        Reuse::None => Default::default(),
        Reuse::Unit => mini
            .rows
            .iter()
            .map(|&(_, u, a, b)| (u64::from(u), (a, b)))
            .collect(),
        Reuse::Text => mini.rows.iter().map(|&(h, _, a, b)| (h, (a, b))).collect(),
    };
    mini.rows.clear();
    let (out, mut secs, mut any) = (&mut mini.runs, Vec::new(), false);
    for i in rows {
        let Some(r) = lines.range(i) else {
            continue;
        };
        let end = text.floor_char_boundary(r.end.min(r.start + 4 * cols.0).min(text.len()));
        let start = r.start.min(end);
        let line = &text[start..end];
        let h = rustc_hash::FxBuildHasher.hash_one(line);
        let at = out.len() as u32;
        let probe = if reuse == Reuse::Unit { i as u64 } else { h };
        if let Some(&(a, b)) = old.get(&probe) {
            out.extend(
                old_runs[a as usize..b as usize]
                    .iter()
                    .map(|&(_, x, y, c)| (i as u32, x, y, c)),
            );
            any |= reuse == Reuse::Text;
        } else {
            secs.clear();
            if let Some(src) = src {
                src.sections(text, start, end, &mut secs);
            }
            summarize(line, &secs, cols, blocks, plain, |a, b, c| {
                out.push((i as u32, a, b, c));
            });
        }
        mini.rows.push((h, i as u32, at, out.len() as u32));
    }
    any
}

fn paint_marks(
    mesh: &mut Mesh,
    m: &Marks<'_>,
    lines: &LineCache,
    (strip, top): (Rect, f32),
    rows: std::ops::Range<usize>,
    ui: &Ui,
) {
    let row_y = |u: usize| top + u as f32 * ROW_H;
    let band = |mesh: &mut Mesh, u: usize, x: (f32, f32), c: Color32| {
        if rows.contains(&u) {
            let y = row_y(u);
            mesh.add_colored_rect(Rect::from_min_max(pos2(x.0, y), pos2(x.1, y + ROW_H)), c);
        }
    };
    if let Some((hits, cur)) = m.hits
        && let (Some(a), Some(b)) = (
            lines.range(rows.start),
            lines.range(rows.end.saturating_sub(1)),
        )
    {
        let from = hits.partition_point(|h| h.b.end <= a.start);
        for (k, h) in hits.iter().enumerate().skip(from) {
            if h.b.start > b.end {
                break;
            }
            let c = if k == cur {
                Color32::from_rgba_unmultiplied(255, 140, 0, 200)
            } else {
                Color32::from_rgba_unmultiplied(255, 210, 0, 140)
            };
            band(
                mesh,
                lines.unit_of_byte(h.b.start),
                (strip.left(), strip.right()),
                c,
            );
        }
    }
    #[cfg(feature = "git")]
    if !m.diff.is_empty() {
        let green = crate::theme::git_green(ui.visuals());
        for u in rows.clone() {
            let Some(d) = mark_at(m.diff, lines.line_of_unit(u) as u32) else {
                continue;
            };
            let c = match d.kind {
                super::gutter::DiffKind::Added => green,
                super::gutter::DiffKind::Modified => ui.visuals().warn_fg_color,
                super::gutter::DiffKind::Deleted => ui.visuals().error_fg_color,
            };
            band(mesh, u, (strip.left(), strip.left() + 2.0), c);
        }
    }
    #[cfg(not(feature = "git"))]
    let _ = (m.diff, ui);
    for &(at, c) in &m.peers {
        band(
            mesh,
            lines.unit_of_byte(at),
            (strip.left(), strip.right()),
            c,
        );
    }
}

#[cfg(feature = "git")]
fn mark_at(marks: &[super::gutter::DiffMark], line: u32) -> Option<&super::gutter::DiffMark> {
    use super::gutter::DiffKind::Deleted;
    let span = marks
        .get(marks.partition_point(|m| m.end <= line))
        .filter(|m| m.start <= line && line < m.end);
    let below = line + 1;
    let deleted = marks
        .get(marks.partition_point(|m| m.start < below))
        .filter(|m| m.start == below && m.kind == Deleted)
        .or_else(|| {
            marks
                .first()
                .filter(|m| line == 0 && m.start == 0 && m.kind == Deleted)
        });
    span.or(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::text::{ByteIndex, TextFormat};

    fn sec(a: usize, b: usize, c: Color32) -> LayoutSection {
        LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: ByteIndex(a)..ByteIndex(b),
            format: TextFormat {
                color: c,
                ..Default::default()
            },
        }
    }

    fn runs(
        line: &str,
        secs: &[LayoutSection],
        cols: usize,
        blocks: bool,
    ) -> Vec<(u16, u16, Color32)> {
        let mut v = Vec::new();
        summarize(line, secs, (cols, 4), blocks, Color32::GRAY, |a, b, c| {
            v.push((a, b, c));
        });
        v
    }

    #[test]
    fn blocks_follow_words_indent_and_token_colours() {
        let (r, g) = (Color32::RED, Color32::GREEN);
        let secs = [sec(0, 6, r), sec(6, 12, g)];
        assert_eq!(
            runs("  ab cd efg", &secs, 100, true),
            vec![(2, 4, r), (5, 6, r), (6, 7, g), (8, 11, g)]
        );
        assert_eq!(runs("\tx", &[], 100, true), vec![(4, 5, Color32::GRAY)]);
        assert_eq!(runs("abcdef", &[], 3, true), vec![(0, 3, Color32::GRAY)]);
        assert!(runs("   \n", &[], 100, true).is_empty());
    }

    #[test]
    fn lines_mode_is_one_bar_in_the_dominant_colour() {
        let (r, g) = (Color32::RED, Color32::GREEN);
        let secs = [sec(0, 3, r), sec(3, 20, g)];
        assert_eq!(
            runs("  # heading words", &secs, 100, false),
            vec![(2, 17, g)]
        );
    }

    #[test]
    fn minimap_scrolls_proportionally_only_when_taller_than_the_strip() {
        assert_eq!(scroll_of(100, 400.0, 50.0, 100.0), 0.0);
        assert_eq!(scroll_of(1000, 400.0, 0.0, 100.0), 0.0);
        assert_eq!(scroll_of(1000, 400.0, 100.0, 100.0), 1600.0);
        assert_eq!(scroll_of(1000, 400.0, 50.0, 100.0), 800.0);
    }

    #[test]
    fn rows_are_reused_by_text_only_for_an_edit_or_a_pending_recolour() {
        let k = |v: u64, first: usize| (v, first, 300, 1, 1, 3, true, 76, 4);
        assert_eq!(
            reuse_of(Some(k(1, 0)), k(2, 0), false, false),
            Reuse::Text,
            "edit"
        );
        assert_eq!(
            reuse_of(Some(k(1, 0)), k(1, 40), false, false),
            Reuse::Unit,
            "plain scroll"
        );
        assert_eq!(
            reuse_of(Some(k(2, 0)), k(2, 40), true, false),
            Reuse::Text,
            "scroll while a recolour is pending"
        );
        assert_eq!(
            reuse_of(Some(k(2, 0)), k(2, 0), true, true),
            Reuse::None,
            "settled"
        );
        assert_eq!(reuse_of(None, k(1, 0), false, false), Reuse::None);
        let mut other = k(2, 0);
        other.6 = false;
        assert_eq!(
            reuse_of(Some(k(1, 0)), other, false, false),
            Reuse::None,
            "mode change"
        );
    }

    #[cfg(feature = "git")]
    #[test]
    fn git_mark_lookup_covers_ranges_and_deleted_points() {
        use super::super::gutter::{DiffKind, DiffMark};
        let m = |start, end, kind| DiffMark {
            start,
            end,
            old_start: 0,
            old_end: 0,
            kind,
        };
        let marks = [
            m(2, 4, DiffKind::Added),
            m(6, 6, DiffKind::Deleted),
            m(9, 10, DiffKind::Modified),
        ];
        let at = |l| mark_at(&marks, l).map(|d| d.kind);
        assert_eq!(at(1), None);
        assert_eq!(at(2), Some(DiffKind::Added));
        assert_eq!(at(3), Some(DiffKind::Added));
        assert_eq!(at(4), None);
        assert_eq!(
            at(5),
            Some(DiffKind::Deleted),
            "deleted lines sit at the end of the line above, as in the gutter"
        );
        assert_eq!(at(6), None);
        assert_eq!(at(9), Some(DiffKind::Modified));
        assert_eq!(at(10), None);
        let top = [m(0, 0, DiffKind::Deleted)];
        assert_eq!(mark_at(&top, 0).map(|d| d.kind), Some(DiffKind::Deleted));
    }

    #[test]
    fn unit_and_y_round_trip_over_uneven_rows() {
        let ys = [0.0, 10.0, 40.0, 50.0];
        assert_eq!(unit_at(&ys, 60.0, 25.0), 1.5);
        assert_eq!(y_at(&ys, 60.0, 1.5), 25.0);
        assert_eq!(unit_at(&ys, 60.0, 55.0), 3.5);
        assert_eq!(y_at(&ys, 60.0, 3.5), 55.0);
        assert_eq!(y_at(&ys, 60.0, 99.0), 60.0);
        assert_eq!(unit_at(&[], 0.0, 5.0), 0.0);
    }
}

use super::layout::{BlockLayout, Body};
use crate::command::Command;
use crate::plugin_decos::c32;
use crate::theme::PreviewStyle;
use egui::epaint::text::Galley;
use egui::{Color32, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use iron_sheets_app_core::editor::buffer::LineIndex;
use iron_sheets_app_core::modules::{Deco, DecoStyle, Module, SURFACE_PREVIEW};
use iron_sheets_app_core::plugins::PluginHost;
use iron_sheets_md::model::Document;
use rustc_hash::FxHashMap;
use std::hash::BuildHasher;
use std::path::Path;
use std::sync::{Arc, Weak};

pub(super) struct Span {
    rects: Vec<Rect>,
    deco: Deco,
}

#[derive(Default)]
pub(super) struct Decorated {
    spans: Vec<Span>,
    glyphs: Vec<(Pos2, Arc<Galley>)>,
}

struct Entry {
    _layout: Weak<BlockLayout>,
    pending_epoch: Option<u64>,
    version: u64,
    src_hash: u64,
    out: Option<Arc<Decorated>>,
}

#[derive(Default)]
pub(super) struct DecoCache {
    generation: u64,
    map: FxHashMap<(usize, u64), Entry>,
    pub computed: usize,
}

const MAX_ENTRIES: usize = 512;
const MAX_SPANS: usize = 512;

pub(super) struct Source<'a> {
    pub host: &'a PluginHost,
    pub path: &'a Path,
    pub text: &'a str,
    pub li: &'a LineIndex,
    pub doc: &'a Document,
    pub version: u64,
}

impl DecoCache {
    pub fn clear(&mut self) {
        self.map.clear();
    }

    pub fn get(
        &mut self,
        s: &Source,
        i: usize,
        l: &Arc<BlockLayout>,
        col_w: f32,
    ) -> Option<Arc<Decorated>> {
        if s.host.generation() != self.generation || self.map.len() > MAX_ENTRIES {
            self.generation = s.host.generation();
            self.map.clear();
        }
        let key = (
            Arc::as_ptr(l) as usize,
            rustc_hash::FxBuildHasher.hash_one(s.path),
        );
        let epoch = s.host.epoch();
        let mut src = None;
        if let Some(e) = self
            .map
            .get_mut(&key)
            .filter(|e| e.pending_epoch.is_none_or(|p| p == epoch))
            && (e.version == s.version || {
                src = src_of(s, i);
                src.as_ref().is_some_and(|(h, _)| *h == e.src_hash)
            })
        {
            e.version = s.version;
            return e.out.clone();
        }
        self.computed += 1;
        let (src_hash, src) = src.or_else(|| src_of(s, i)).unwrap_or((0, 0..0));
        let (out, pending) = compute(s, i, l, col_w, src);
        let out = (!out.spans.is_empty()).then(|| Arc::new(out));
        self.map.insert(
            key,
            Entry {
                _layout: Arc::downgrade(l),
                pending_epoch: pending.then_some(epoch),
                version: s.version,
                src_hash,
                out: out.clone(),
            },
        );
        out
    }
}

fn src_of(s: &Source, i: usize) -> Option<(u64, std::ops::Range<usize>)> {
    let start_of = |n: u32| {
        if (n as usize) < s.li.lines() {
            s.li.start_of(n as usize)
        } else {
            s.text.len()
        }
    };
    let (_, src) = super::chunk_src(s.doc, s.text, i, start_of, None)?;
    let h = rustc_hash::FxBuildHasher.hash_one(s.text.get(src.clone())?);
    Some((h, src))
}

fn line_skip(
    all: &[std::ops::Range<usize>],
    k: &mut usize,
    ls: usize,
    le: usize,
) -> Vec<std::ops::Range<usize>> {
    while all.get(*k).is_some_and(|r| r.end <= ls) {
        *k += 1;
    }
    all[*k..]
        .iter()
        .take_while(|r| r.start < le)
        .map(|r| r.start.max(ls) - ls..r.end.min(le) - ls)
        .filter(|r| !r.is_empty())
        .collect()
}

fn compute(
    s: &Source,
    i: usize,
    l: &BlockLayout,
    col_w: f32,
    src: std::ops::Range<usize>,
) -> (Decorated, bool) {
    let mut out = Decorated::default();
    let text = s.text;
    let b = &s.doc.blocks[i];
    let body = (l.indent, l.head_h, col_w);
    let mut pending = false;
    let mut decos = Vec::new();
    let mapped = matches!(
        l.body,
        Body::Text { .. }
            | Body::Code { .. }
            | Body::Table(_)
            | Body::Math { .. }
            | Body::Diagram(_)
    );
    let whole = Rect::from_min_size(
        pos2(l.indent, l.head_h),
        vec2((col_w - l.indent).max(0.0), l.body_h),
    );
    let mut ls = s.li.start_of(s.li.line_of(src.start));
    let all: Vec<_> = crate::editor::highlight::skip_ranges_at(text, None, ls, src.end)
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.start + ls..r.end + ls)
        .collect();
    let mut k = 0;
    while ls < src.end && out.spans.len() < MAX_SPANS {
        let le = text[ls..].find('\n').map_or(text.len(), |n| ls + n);
        if le > ls {
            let skip = line_skip(&all, &mut k, ls, le);
            decos.clear();
            pending |= s.host.decorate(s.path, &text[ls..le], &skip, &mut decos);
            for d in decos.drain(..).filter(|d| d.shown_on(SURFACE_PREVIEW)) {
                let r = (ls + d.range.start).max(src.start)..(ls + d.range.end).min(src.end);
                if r.start >= r.end {
                    continue;
                }
                let mut rects = if mapped {
                    super::hit_rects(text, b, src.clone(), l, body, &r)
                } else {
                    vec![whole]
                };
                rects.retain(|r| r.width() > 2.05);
                if !rects.is_empty() && out.spans.len() < MAX_SPANS {
                    out.spans.push(Span {
                        rects,
                        deco: Deco { range: r, ..d },
                    });
                }
            }
        }
        ls = le + 1;
    }
    let fg: Vec<(Rect, Color32)> = out
        .spans
        .iter()
        .filter_map(|s| Some((s, c32(s.deco.extra.as_ref()?.fg?))))
        .flat_map(|(s, c)| s.rects.iter().map(move |r| (*r, c)))
        .collect();
    if !fg.is_empty() {
        for seg in super::select::segs(l, l.indent, l.head_h) {
            if let Some(g) = recolor(seg.galley, seg.pos, &fg) {
                out.glyphs.push((seg.pos, g));
            }
        }
    }
    (out, pending)
}

fn recolor(g: &Galley, at: Pos2, fg: &[(Rect, Color32)]) -> Option<Arc<Galley>> {
    let mut out = g.clone();
    let mut any = false;
    for placed in &mut out.rows {
        let off = at.to_vec2() + placed.pos.to_vec2();
        let row = Arc::make_mut(&mut placed.row);
        for v in &mut row.visuals.mesh.vertices {
            v.color = Color32::TRANSPARENT;
        }
        for gl in &row.glyphs {
            if gl.uv_rect.is_nothing() {
                continue;
            }
            let c = gl.logical_rect().translate(off).center();
            let Some(&(_, col)) = fg.iter().find(|(r, _)| r.contains(c)) else {
                continue;
            };
            let a = gl.first_vertex as usize;
            if let Some(vs) = row.visuals.mesh.vertices.get_mut(a..a + 4) {
                vs.iter_mut().for_each(|v| v.color = col);
                any = true;
            }
        }
    }
    any.then(|| Arc::new(out))
}

fn highlight_bg(style: &PreviewStyle) -> Color32 {
    if style.dark {
        Color32::from_rgb(110, 95, 20)
    } else {
        Color32::from_rgb(246, 234, 178)
    }
}

pub(super) fn paint_under(
    ui: &egui::Ui,
    d: &Decorated,
    at: Vec2,
    style: &PreviewStyle,
    alpha: f32,
) {
    let painter = ui.painter();
    let mut last = Rect::NOTHING;
    for s in &d.spans {
        let bg = s
            .deco
            .extra
            .as_ref()
            .and_then(|x| x.bg)
            .map(c32)
            .or((s.deco.style == DecoStyle::Highlight).then(|| highlight_bg(style)));
        if let Some(bg) = bg {
            for r in &s.rects {
                if *r != last {
                    painter.rect_filled(r.translate(at), 2.0, bg.gamma_multiply(alpha));
                }
                last = *r;
            }
        }
    }
}

fn squiggle(painter: &egui::Painter, r: Rect, color: Color32) {
    let y = r.bottom() - 1.5;
    let n = ((r.width() / 3.0).ceil() as usize).max(1);
    let pts: Vec<Pos2> = (0..=n)
        .map(|k| {
            let x = (r.left() + k as f32 * 3.0).min(r.right());
            pos2(x, if k % 2 == 0 { y } else { y - 2.0 })
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(1.0, color)));
}

pub(super) fn paint_over(
    ui: &egui::Ui,
    d: &Decorated,
    at: Vec2,
    clip: Rect,
    style: &PreviewStyle,
    id: egui::Id,
    cmds: &mut Vec<Command>,
) {
    let painter = &ui.painter().with_clip_rect(clip);
    for (p, g) in &d.glyphs {
        painter.galley(*p + at, g.clone(), style.text);
    }
    let font = egui::FontId::proportional(style.body_size);
    let look = crate::plugin_decos::SpanLook {
        font: &font,
        text: style.text,
        bg: ui.visuals().panel_fill,
    };
    let mut plugin_cmds = Vec::new();
    for (k, s) in d.spans.iter().enumerate() {
        let ex = s.deco.extra.as_deref();
        let line = match (ex.and_then(|x| x.underline_color), s.deco.style) {
            (Some(c), _) => Some((Stroke::new(1.5, c32(c)), false)),
            (None, DecoStyle::Underline) => Some((Stroke::new(1.0, style.link), false)),
            (None, DecoStyle::VirtualLink) => Some((Stroke::new(1.0, style.vlink), false)),
            (None, DecoStyle::Squiggle) => {
                Some((Stroke::new(1.0, crate::editor::highlight::SQUIGGLE), true))
            }
            _ => None,
        };
        for r in s.rects.iter().map(|r| r.translate(at)) {
            match line {
                Some((st, true)) => squiggle(painter, r, st.color),
                Some((st, false)) => {
                    painter.hline(r.x_range(), r.bottom() - 1.0, st);
                }
                None => {}
            }
            if ex.is_some_and(|x| x.strikethrough) {
                let c = ex.and_then(|x| x.fg).map_or(style.text, c32);
                painter.hline(r.x_range(), r.center().y, Stroke::new(1.0, c));
            }
        }
        if let Some(ex) = ex {
            let all = s
                .rects
                .iter()
                .fold(Rect::NOTHING, |a, r| a.union(*r))
                .translate(at)
                .intersect(clip);
            if !all.is_positive() {
                continue;
            }
            crate::plugin_decos::paint_span(
                ui,
                painter,
                all,
                ex,
                &look,
                id.with(k),
                &mut plugin_cmds,
            );
        }
    }
    cmds.extend(plugin_cmds.into_iter().map(|(c, arg)| Command::Plugin {
        id: Arc::from(c),
        arg,
    }));
}

pub(super) fn snap_block(
    s: &mut crate::editor::PluginEditorSnap,
    b: &iron_sheets_md::model::Block,
    r: Rect,
    ptr: Option<Pos2>,
) {
    use iron_sheets_app_core::plugins::{VisibleCallout, VisibleCodeBlock, VisibleHeading};
    use iron_sheets_md::model::{AlertKind, BlockKind, ContainerKind};
    const MAX_ITEMS: usize = 64;
    let line = b.lines.start as usize;
    let last = (b.lines.end as usize).saturating_sub(1).max(line);
    s.visible_lines[0] = s.visible_lines[0].min(line);
    s.visible_lines[1] = s.visible_lines[1].max(last);
    let rect = [r.left(), r.top(), r.width(), r.height()];
    let hovered = ptr.is_some_and(|p| r.contains(p));
    match &b.kind {
        BlockKind::Heading { level, content, .. } if s.visible_headings.len() < MAX_ITEMS => {
            s.visible_headings.push(VisibleHeading {
                line,
                level: *level,
                text: content.text.clone(),
                rect,
            });
        }
        BlockKind::Code { lang, .. } if s.visible_code_blocks.len() < MAX_ITEMS => {
            s.visible_code_blocks.push(VisibleCodeBlock {
                start_line: line,
                end_line: last,
                lang: lang.clone(),
                rect,
                hovered,
            });
        }
        _ => {}
    }
    let alert = b.containers.iter().find_map(|c| match &c.kind {
        ContainerKind::Alert { kind, .. } if c.first && *kind != AlertKind::Details => Some(kind),
        _ => None,
    });
    if let Some(kind) = alert.filter(|_| s.visible_callouts.len() < MAX_ITEMS) {
        let kind = match kind {
            AlertKind::Note => "NOTE",
            AlertKind::Tip => "TIP",
            AlertKind::Important => "IMPORTANT",
            AlertKind::Warning => "WARNING",
            AlertKind::Caution => "CAUTION",
            AlertKind::Details => "DETAILS",
            AlertKind::Other(k) => k,
        };
        s.visible_callouts.push(VisibleCallout {
            line,
            kind: kind.to_string(),
            rect,
            hovered,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::line_skip;

    #[test]
    fn one_block_lookup_matches_the_per_line_skip_ranges() {
        use crate::editor::highlight::skip_ranges_at;
        let text = "Intro.\n\n```rust\nlet a = 1;\nlet b = 2;\n```\n\nSome `code` here and\nmore `inline` text\nlast line.\n";
        let blocks = [(8, 41), (43, text.len() - 1)];
        let mut nonempty = 0;
        for (bs, be) in blocks {
            let all: Vec<_> = skip_ranges_at(text, None, bs, be)
                .unwrap_or_default()
                .into_iter()
                .map(|r| r.start + bs..r.end + bs)
                .collect();
            let mut k = 0;
            let mut ls = bs;
            while ls < be {
                let le = text[ls..].find('\n').map_or(text.len(), |n| ls + n);
                let want = skip_ranges_at(text, None, ls, le).unwrap_or_default();
                nonempty += usize::from(ls > bs && !want.is_empty());
                assert_eq!(
                    line_skip(&all, &mut k, ls, le),
                    want,
                    "line {:?}",
                    &text[ls..le]
                );
                ls = le + 1;
            }
        }
        assert!(nonempty >= 3, "later lines of each block have skip ranges");
    }

    #[test]
    fn block_skip_ranges_split_into_line_relative_ranges() {
        let all = vec![2..4, 8..20, 25..26];
        let mut k = 0;
        assert_eq!(line_skip(&all, &mut k, 0, 6), vec![2..4]);
        assert_eq!(line_skip(&all, &mut k, 7, 12), vec![1..5]);
        assert_eq!(line_skip(&all, &mut k, 13, 18), vec![0..5]);
        assert_eq!(line_skip(&all, &mut k, 19, 24), vec![0..1]);
        assert_eq!(line_skip(&all, &mut k, 25, 30), vec![0..1]);
        assert!(line_skip(&all, &mut k, 31, 40).is_empty());
    }
}

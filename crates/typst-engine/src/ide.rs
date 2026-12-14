use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use typst::WorldExt;
use typst::foundations::{Repr, Value};
use typst::syntax::{Side, Source};
use typst_ide::{CompletionKind, Definition, Tooltip};
use typst_layout::PagedDocument;

use crate::SourceTarget;
use crate::shared::Shared;
use crate::world::{DocFiles, DocWorld};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdeAsk {
    Complete { explicit: bool },
    Tooltip,
    Definition,
}

#[derive(Clone, Debug)]
pub struct IdeRequest {
    pub path: Option<PathBuf>,
    pub root: Option<PathBuf>,
    pub text: String,
    pub version: u64,
    pub cursor: usize,
    pub ask: IdeAsk,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdeItem {
    pub label: String,
    pub insert: String,
    pub select: Range<usize>,
    pub detail: Option<String>,
    pub kind: &'static str,
    pub glyph: Option<char>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdeAnswer {
    Complete { from: usize, items: Vec<IdeItem> },
    Tooltip { text: String, code: bool },
    Definition(SourceTarget),
    Builtin(String),
    Nothing,
}

#[derive(Clone, Debug)]
pub struct IdeReply {
    pub ask: IdeAsk,
    pub version: u64,
    pub cursor: usize,
    pub answer: IdeAnswer,
    pub ms: f32,
}

#[derive(Default)]
pub(crate) struct IdeCache {
    files: Arc<DocFiles>,
    source: Option<Source>,
    epoch: u64,
}

fn expand_snippet(apply: &str) -> (String, Range<usize>) {
    let mut out = String::with_capacity(apply.len());
    let mut first: Option<Range<usize>> = None;
    let mut rest = apply;
    while let Some(i) = rest.find("${") {
        let Some(j) = rest[i + 2..].find('}') else {
            break;
        };
        out.push_str(&rest[..i]);
        let start = out.len();
        let inner = &rest[i + 2..i + 2 + j];
        let inner = match inner.split_once(':') {
            Some((n, text)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => text,
            _ => inner,
        };
        out.push_str(inner);
        first.get_or_insert(start..out.len());
        rest = &rest[i + 3 + j..];
    }
    out.push_str(rest);
    let end = out.len();
    (out, first.unwrap_or(end..end))
}

fn kind_tag(kind: &CompletionKind) -> (&'static str, Option<char>) {
    match kind {
        CompletionKind::Syntax => ("syntax", None),
        CompletionKind::Func => ("fn", None),
        CompletionKind::Type => ("type", None),
        CompletionKind::Param => ("param", None),
        CompletionKind::Constant => ("const", None),
        CompletionKind::Path => ("path", None),
        CompletionKind::Package => ("package", None),
        CompletionKind::Label => ("label", None),
        CompletionKind::Font => ("font", None),
        CompletionKind::Symbol(s) => {
            let mut chars = s.chars();
            let one = chars.next().filter(|_| chars.next().is_none());
            ("symbol", crate::complete::drawable(one))
        }
    }
}

fn first_paragraph(docs: &str) -> String {
    let para = docs.trim().split("\n\n").next().unwrap_or("");
    para.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

pub(crate) fn answer(
    shared: &Arc<Shared>,
    cache: &mut IdeCache,
    doc: Option<&PagedDocument>,
    req: &IdeRequest,
) -> IdeAnswer {
    let (id, root) = crate::doc::main_id(&req.path, &req.root);
    let source = match &mut cache.source {
        Some(source) if source.id() == id => {
            source.replace(&req.text);
            source.clone()
        }
        _ => {
            let source = Source::new(id, req.text.clone());
            cache.source = Some(source.clone());
            source
        }
    };
    cache.epoch += 1;
    let world = DocWorld::new(
        shared.clone(),
        shared.fonts(),
        source.clone(),
        root,
        cache.files.clone(),
        cache.epoch,
    );
    let cursor = floor(&req.text, req.cursor);
    match req.ask {
        IdeAsk::Complete { explicit } => {
            let Some((from, list)) =
                typst_ide::autocomplete(&world, doc, &source, cursor, explicit)
            else {
                return IdeAnswer::Nothing;
            };
            let items = list
                .into_iter()
                .map(|c| {
                    let (insert, select) = expand_snippet(c.apply.as_deref().unwrap_or(&c.label));
                    let (kind, glyph) = kind_tag(&c.kind);
                    IdeItem {
                        label: c.label.to_string(),
                        insert,
                        select,
                        detail: c.detail.map(|d| d.to_string()),
                        kind,
                        glyph,
                    }
                })
                .collect();
            IdeAnswer::Complete {
                from: floor(&req.text, from),
                items,
            }
        }
        IdeAsk::Tooltip => match typst_ide::tooltip(&world, doc, &source, cursor, Side::After) {
            Some(Tooltip::Text(t)) => IdeAnswer::Tooltip {
                text: t.to_string(),
                code: false,
            },
            Some(Tooltip::Code(t)) => IdeAnswer::Tooltip {
                text: t.to_string(),
                code: true,
            },
            None => match typst_ide::definition(&world, doc, &source, cursor, Side::After) {
                Some(Definition::Std(value)) => {
                    value
                        .docs()
                        .map_or(IdeAnswer::Nothing, |d| IdeAnswer::Tooltip {
                            text: first_paragraph(d),
                            code: false,
                        })
                }
                _ => IdeAnswer::Nothing,
            },
        },
        IdeAsk::Definition => {
            let found = typst_ide::definition(&world, doc, &source, cursor, Side::After)
                .or_else(|| typst_ide::definition(&world, doc, &source, cursor, Side::Before));
            match found {
                Some(Definition::Span(span)) => match (span.id(), world.range(span)) {
                    (Some(file), Some(range)) => {
                        IdeAnswer::Definition(world.target(file, range.start))
                    }
                    _ => IdeAnswer::Nothing,
                },
                Some(Definition::File(file)) => IdeAnswer::Definition(world.target(file, 0)),
                Some(Definition::Std(value)) => IdeAnswer::Builtin(match &value {
                    Value::Func(f) => f.name().unwrap_or("function").to_string(),
                    v => v.repr().chars().take(60).collect(),
                }),
                None => IdeAnswer::Nothing,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::expand_snippet;

    #[test]
    fn snippets_keep_placeholder_text_and_select_the_first() {
        assert_eq!(expand_snippet("list(${})"), ("list()".into(), 5..5));
        assert_eq!(
            expand_snippet("#let ${name} = ${value}"),
            ("#let name = value".into(), 5..9)
        );
        assert_eq!(
            expand_snippet("linebreak()"),
            ("linebreak()".into(), 11..11)
        );
        assert_eq!(expand_snippet("a ${b"), ("a ${b".into(), 5..5));
        assert_eq!(expand_snippet("${x}_${2:2}"), ("x_2".into(), 0..1));
        assert_eq!(expand_snippet("${12:ab}"), ("ab".into(), 0..2));
    }
}

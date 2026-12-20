use crate::html::{decode_entities, parse_tag};
use crate::inline::Builder;
use crate::model::{AlertKind, Align, ContainerKind, Inlines};
use std::ops::Range;

pub(crate) enum Piece {
    Rule,
    Content {
        inlines: Inlines,
        heading: Option<u8>,
        align: Align,
    },
    Table {
        aligns: Vec<Align>,
        header: Vec<Inlines>,
        rows: Vec<Vec<Inlines>>,
    },
    Open(ContainerKind),
    Close,
}

pub(crate) struct Out {
    pub lines: Range<u32>,
    pub kind: Piece,
}

#[derive(Clone, Default)]
pub(crate) struct HtmlState {
    aligns: Vec<(String, Align)>,
    lists: Vec<(Option<u32>, bool, u8)>,
    open: u32,
}

impl HtmlState {
    pub fn align(&self) -> Align {
        self.aligns.last().map_or(Align::None, |a| a.1)
    }

    pub fn enter(&mut self) -> HtmlState {
        let saved = self.clone();
        self.open = 0;
        self.lists.clear();
        saved
    }

    pub fn is_open(&self) -> bool {
        self.open > 0 || self.aligns.iter().any(|a| a.1 != Align::None) || !self.lists.is_empty()
    }
}

fn parse_align(v: &str) -> Option<Align> {
    Some(match v.trim().to_ascii_lowercase().as_str() {
        "left" => Align::Left,
        "center" | "middle" => Align::Center,
        "right" => Align::Right,
        _ => return None,
    })
}

#[derive(Default)]
struct Table {
    rows: Vec<Vec<Inlines>>,
    aligns: Vec<Align>,
    cell: bool,
}

const KNOWN: &[&str] = &[
    "details",
    "summary",
    "div",
    "p",
    "center",
    "span",
    "section",
    "article",
    "aside",
    "header",
    "footer",
    "main",
    "nav",
    "figure",
    "figcaption",
    "picture",
    "source",
    "br",
    "hr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "a",
    "img",
    "b",
    "strong",
    "i",
    "em",
    "s",
    "del",
    "strike",
    "u",
    "ins",
    "mark",
    "kbd",
    "sub",
    "sup",
    "code",
    "tt",
    "small",
    "big",
    "font",
    "abbr",
    "cite",
    "q",
    "dfn",
    "var",
    "samp",
    "label",
    "ul",
    "ol",
    "li",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "th",
    "td",
];

const BOUNDARY: &[&str] = &[
    "details",
    "summary",
    "div",
    "p",
    "center",
    "section",
    "article",
    "aside",
    "header",
    "footer",
    "main",
    "nav",
    "figure",
    "figcaption",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "table",
    "tr",
    "th",
    "td",
];

const FORCE: &[&str] = &[
    "details", "summary", "ul", "ol", "li", "table", "tr", "th", "td",
];

const ALIGNED: &[&str] = &[
    "div",
    "p",
    "center",
    "section",
    "article",
    "aside",
    "header",
    "footer",
    "main",
    "nav",
    "figure",
    "figcaption",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
];

pub(crate) fn simplify(lit: &str, base: u32, state: &mut HtmlState) -> Option<Vec<Out>> {
    struct St {
        b: Builder,
        first: Option<u32>,
        last: u32,
        heading: Option<u8>,
        align: Align,
        out: Vec<Out>,
        base: u32,
        table: Option<(u32, Table)>,
        details: Option<usize>,
        summary: bool,
    }
    impl St {
        fn take(&mut self) -> Option<Inlines> {
            let b = std::mem::replace(&mut self.b, Builder::new());
            if b.text_len() == 0 {
                return None;
            }
            let inlines = b.finish(true);
            (!inlines.objects.is_empty() || !inlines.text.trim().is_empty()).then_some(inlines)
        }
        fn flush(&mut self) {
            let heading = self.heading.take();
            let first = self.first.take();
            let align = std::mem::replace(&mut self.align, Align::None);
            let Some(inlines) = self.take() else { return };
            let f = first.unwrap_or(0);
            self.out.push(Out {
                lines: self.base + f..self.base + self.last.max(f) + 1,
                kind: Piece::Content {
                    inlines,
                    heading,
                    align,
                },
            });
        }
        fn mark(&mut self, line: u32, hs: &HtmlState) {
            if self.first.is_none() {
                self.first = Some(line);
                self.align = hs.align();
            }
            self.last = line;
        }
        fn piece(&mut self, line: u32, kind: Piece) {
            self.out.push(Out {
                lines: self.base + line..self.base + line + 1,
                kind,
            });
        }
        fn close_cell(&mut self) {
            let cell = self.take();
            self.first = None;
            if let Some((_, t)) = &mut self.table
                && std::mem::take(&mut t.cell)
                && let Some(row) = t.rows.last_mut()
            {
                row.push(cell.unwrap_or_default());
            }
        }
    }
    let mut hs = state.clone();
    let mut st = St {
        b: Builder::new(),
        first: None,
        last: 0,
        heading: None,
        align: Align::None,
        out: Vec::new(),
        base,
        table: None,
        details: None,
        summary: false,
    };
    let bytes = lit.as_bytes();
    let mut line = 0u32;
    let mut i = 0usize;
    let mut pending_space = false;
    let mut counts: Option<Vec<(usize, u32)>> = None;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'<' {
            let rest = &lit[i..];
            if rest.starts_with("<!--") {
                let end = match rest.strip_prefix("<!--").unwrap_or("").find("-->") {
                    Some(p) => 4 + p + 3,
                    None => rest.len(),
                };
                line += memchr::memchr_iter(b'\n', &rest.as_bytes()[..end]).count() as u32;
                i += end;
                continue;
            }
            if rest.starts_with("<!") || rest.starts_with("<?") {
                return None;
            }
            if let Some((tag, len)) = parse_tag(rest) {
                if !KNOWN.contains(&tag.name.as_str()) {
                    return None;
                }
                let name = tag.name.as_str();
                let in_table = st.table.is_some();
                if in_table && matches!(name, "details" | "summary" | "ul" | "ol" | "li") {
                    return None;
                }
                let has_content = st.b.text_len() > 0;
                let title_end = name == "summary" && tag.closing && st.summary;
                if !in_table
                    && !title_end
                    && (BOUNDARY.contains(&name) || name == "hr")
                    && has_content
                {
                    if st.last < line || FORCE.contains(&name) {
                        st.flush();
                    } else {
                        pending_space = true;
                    }
                }
                if ALIGNED.contains(&name) {
                    if tag.closing {
                        if let Some(k) = hs.aligns.iter().rposition(|a| a.0 == name) {
                            hs.aligns.truncate(k);
                        }
                    } else {
                        let a = match name {
                            "center" => Some(Align::Center),
                            _ => tag.attr("align").and_then(parse_align),
                        };
                        let a = a.unwrap_or_else(|| hs.align());
                        hs.aligns.push((name.to_owned(), a));
                    }
                }
                if pending_space
                    && !tag.closing
                    && !BOUNDARY.contains(&name)
                    && st.b.text_len() > 0
                    && !st.b.text().ends_with(['\n', ' '])
                {
                    st.b.push_str(" ");
                    pending_space = false;
                }
                match (name, tag.closing) {
                    ("hr", _) if !in_table => st.piece(line, Piece::Rule),
                    ("table", false) if !in_table => {
                        st.flush();
                        st.table = Some((line, Table::default()));
                    }
                    ("table", true) if in_table => {
                        st.close_cell();
                        let (from, t) = st.table.take()?;
                        let n = t.rows.iter().map(Vec::len).max().unwrap_or(0);
                        let mut rows = t.rows.into_iter().filter(|r| !r.is_empty()).map(|mut r| {
                            r.resize_with(n, Inlines::default);
                            r
                        });
                        if let Some(header) = rows.next() {
                            let mut aligns = t.aligns;
                            aligns.resize(n, Align::None);
                            st.out.push(Out {
                                lines: base + from..base + line + 1,
                                kind: Piece::Table {
                                    aligns,
                                    header,
                                    rows: rows.collect(),
                                },
                            });
                        }
                    }
                    ("tr", false) => {
                        st.close_cell();
                        if let Some((_, t)) = &mut st.table {
                            t.rows.push(Vec::new());
                        }
                    }
                    ("td" | "th", false) => {
                        st.close_cell();
                        if let Some((_, t)) = &mut st.table {
                            if t.rows.is_empty() {
                                t.rows.push(Vec::new());
                            }
                            if t.rows.len() == 1 {
                                t.aligns.push(
                                    tag.attr("align")
                                        .and_then(parse_align)
                                        .unwrap_or(Align::None),
                                );
                            }
                            t.cell = true;
                        }
                    }
                    ("tr" | "td" | "th", true) => st.close_cell(),
                    ("details", false) => {
                        st.flush();
                        st.piece(
                            line,
                            Piece::Open(ContainerKind::Alert {
                                kind: AlertKind::Other("details".into()),
                                title: None,
                                folded: Some(tag.attr("open").is_none()),
                            }),
                        );
                        st.details = Some(st.out.len() - 1);
                        hs.open += 1;
                    }
                    ("details", true) => {
                        st.flush();
                        st.details = None;
                        if hs.open > 0 {
                            st.piece(line, Piece::Close);
                            hs.open -= 1;
                        }
                    }
                    ("summary", false) if st.details.is_some() => {
                        st.flush();
                        st.summary = true;
                    }
                    ("summary", true) if st.summary => {
                        st.summary = false;
                        st.first = None;
                        st.heading = None;
                        let t = st.take().map(|i| i.text.replace('\u{FFFC}', ""));
                        if let (Some(t), Some(k)) = (t, st.details)
                            && let Some(Out {
                                kind: Piece::Open(ContainerKind::Alert { title, .. }),
                                ..
                            }) = st.out.get_mut(k)
                        {
                            *title = Some(t.trim().to_owned());
                        }
                    }
                    ("ul" | "ol", false) => {
                        let start = tag.attr("start").and_then(|v| v.trim().parse().ok());
                        let next = (name == "ol").then(|| start.unwrap_or(1));
                        let last = next.map_or(0, |n: u32| {
                            let counts = counts.get_or_insert_with(|| list_items(lit));
                            let k = counts
                                .binary_search_by_key(&i, |c| c.0)
                                .map_or(0, |k| counts[k].1);
                            n.saturating_add(k.saturating_sub(1))
                        });
                        hs.lists
                            .push((next, false, (last.max(1).ilog10() + 1) as u8));
                    }
                    ("ul" | "ol", true) => {
                        if let Some((_, open, _)) = hs.lists.pop()
                            && open
                        {
                            st.piece(line, Piece::Close);
                            hs.open = hs.open.saturating_sub(1);
                        }
                    }
                    ("li", false) => {
                        let (next, open, digits) = hs.lists.last_mut()?;
                        let digits = *digits;
                        let close = std::mem::replace(open, true);
                        let ordered = *next;
                        if let Some(n) = next {
                            *n = n.saturating_add(1);
                        }
                        if close {
                            st.piece(line, Piece::Close);
                        } else {
                            hs.open += 1;
                        }
                        st.piece(
                            line,
                            Piece::Open(ContainerKind::ListItem {
                                ordered,
                                bullet: b'-',
                                digits: if ordered.is_some() { digits } else { 0 },
                                task: None,
                            }),
                        );
                    }
                    ("li", true) => {
                        if let Some((_, open, _)) = hs.lists.last_mut()
                            && std::mem::take(open)
                        {
                            st.piece(line, Piece::Close);
                            hs.open = hs.open.saturating_sub(1);
                        }
                    }
                    _ if in_table => st.b.html_tag(&tag, &rest[..len]),
                    _ => {
                        if let (Some(d), false) = (
                            name.strip_prefix('h').and_then(|d| d.parse::<u8>().ok()),
                            tag.closing,
                        ) {
                            if (1..=6).contains(&d) && st.b.text_len() == 0 {
                                st.heading = Some(d);
                            }
                        } else {
                            st.b.html_tag(&tag, &rest[..len]);
                            if name == "img" && !tag.closing && st.b.text_len() > 0 {
                                st.mark(line, &hs);
                            }
                        }
                    }
                }
                line += memchr::memchr_iter(b'\n', &rest.as_bytes()[..len]).count() as u32;
                i += len;
                continue;
            }
        }
        if c.is_ascii_whitespace() {
            if c == b'\n' {
                line += 1;
            }
            pending_space = true;
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < bytes.len() && bytes[j] != b'<' && !bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        let seg = decode_entities(&lit[i..j]);
        if pending_space && st.b.text_len() > 0 && !st.b.text().ends_with(['\n', ' ']) {
            st.b.push_str(" ");
        }
        pending_space = false;
        st.b.push_str(&seg);
        st.mark(line, &hs);
        i = j;
    }
    if st.table.is_some() {
        return None;
    }
    st.flush();
    *state = hs;
    Some(st.out)
}

fn list_items(lit: &str) -> Vec<(usize, u32)> {
    let (mut open, mut done) = (Vec::new(), Vec::new());
    let mut at = 0usize;
    while let Some(p) = memchr::memchr(b'<', &lit.as_bytes()[at..]) {
        let start = at + p;
        at = start + 1;
        let Some((tag, _)) = parse_tag(&lit[start..]) else {
            continue;
        };
        match (tag.name.as_str(), tag.closing) {
            ("ul" | "ol", false) => open.push((start, 0u32)),
            ("ul" | "ol", true) => done.extend(open.pop()),
            ("li", false) => {
                if let Some(top) = open.last_mut() {
                    top.1 += 1;
                }
            }
            _ => {}
        }
    }
    done.extend(open);
    done.sort_unstable();
    done
}

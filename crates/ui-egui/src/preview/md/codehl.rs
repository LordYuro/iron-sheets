use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use iron_sheets_app_core::platform::Waker;
use iron_sheets_app_core::services::{CodeClass, CodeHighlighter, CodeHl, CodeRun};
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use std::hash::BuildHasher;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

const MAX_BYTES: usize = 64 * 1024;
const MAX_LINES: usize = 2000;
const BUDGET: Duration = Duration::from_millis(150);
const IDLE: Duration = Duration::from_secs(60);
const MAX_LINE: usize = 4096;
const MAX_WEIGHT: usize = 1_000_000;
const RECENT: usize = 8;

#[cfg(bundled_syntaxes)]
include!(concat!(env!("OUT_DIR"), "/bundled_syntaxes.rs"));

struct Job {
    key: u64,
    lang: String,
    text: Arc<str>,
}

enum Slot {
    Busy,
    Plain,
    Runs(Arc<[CodeRun]>),
}

fn weight(s: &Slot) -> usize {
    match s {
        Slot::Runs(r) => 1 + r.len(),
        _ => 1,
    }
}

#[derive(Default)]
struct Inner {
    cache: FxHashMap<u64, (Slot, u64)>,
    weight: usize,
    tick: u64,
    recent: Vec<(String, Arc<str>, Arc<[CodeRun]>)>,
    tx: Option<Sender<Job>>,
    done: u64,
    loading: bool,
}

pub struct SyntectHighlighter {
    inner: Arc<Mutex<Inner>>,
    waker: Arc<dyn Waker>,
    idle: Duration,
}

impl SyntectHighlighter {
    pub fn new(waker: Arc<dyn Waker>) -> Self {
        Self::with_idle(waker, IDLE)
    }

    pub fn shared(waker: &Arc<dyn Waker>) -> Arc<SyntectHighlighter> {
        thread_local!(static SHARED: std::cell::OnceCell<Arc<SyntectHighlighter>> = const { std::cell::OnceCell::new() });
        SHARED.with(|c| {
            c.get_or_init(|| Arc::new(SyntectHighlighter::new(waker.clone())))
                .clone()
        })
    }

    pub fn epoch(&self) -> u64 {
        self.inner.lock().done
    }

    pub fn is_loading(&self) -> bool {
        self.inner.lock().loading
    }

    pub fn in_flight(&self) -> usize {
        self.inner
            .lock()
            .cache
            .values()
            .filter(|(s, _)| matches!(s, Slot::Busy))
            .count()
    }

    fn with_idle(waker: Arc<dyn Waker>, idle: Duration) -> Self {
        SyntectHighlighter {
            inner: Default::default(),
            waker,
            idle,
        }
    }
}

fn lang_token(lang: &str) -> String {
    lang.split(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

impl CodeHighlighter for SyntectHighlighter {
    fn get(&self, lang: &str, text: &str) -> CodeHl {
        let lang = lang_token(lang);
        if lang.is_empty()
            || text.len() > MAX_BYTES
            || text.bytes().filter(|&b| b == b'\n').count() > MAX_LINES
        {
            return CodeHl::Plain;
        }
        let key = rustc_hash::FxBuildHasher.hash_one((&lang, text));
        let mut g = self.inner.lock();
        g.tick += 1;
        let tick = g.tick;
        match g.cache.get_mut(&key) {
            Some((Slot::Plain, used)) => {
                *used = tick;
                return CodeHl::Plain;
            }
            Some((Slot::Runs(r), used)) => {
                *used = tick;
                return CodeHl::Runs(r.clone());
            }
            Some((Slot::Busy, _)) => return CodeHl::Pending(g.base_runs(&lang, text)),
            None => {}
        }
        g.evict();
        g.put(key, Slot::Busy);
        let prev = g.base_runs(&lang, text);
        let job = Job {
            key,
            lang,
            text: text.into(),
        };
        let job = match g.tx.take() {
            Some(tx) => match tx.send(job) {
                Ok(()) => {
                    g.tx = Some(tx);
                    return CodeHl::Pending(prev);
                }
                Err(e) => e.0,
            },
            None => job,
        };
        let (tx, rx) = crossbeam_channel::unbounded();
        let _ = tx.send(job);
        g.tx = Some(tx);
        let (weak, waker, idle) = (Arc::downgrade(&self.inner), self.waker.clone(), self.idle);
        if std::thread::Builder::new()
            .name("codehl".into())
            .spawn(move || worker(rx, weak, waker, idle))
            .is_err()
        {
            g.tx = None;
            g.put(key, Slot::Plain);
            return CodeHl::Plain;
        }
        CodeHl::Pending(prev)
    }
}

impl Inner {
    fn put(&mut self, key: u64, slot: Slot) {
        self.weight += weight(&slot);
        if let Some((old, _)) = self.cache.insert(key, (slot, self.tick)) {
            self.weight -= weight(&old);
        }
    }

    fn take(&mut self, key: u64) {
        if let Some((old, _)) = self.cache.remove(&key) {
            self.weight -= weight(&old);
        }
    }

    fn evict(&mut self) {
        if self.weight < MAX_WEIGHT {
            return;
        }
        let mut idle: Vec<(u64, u64)> = self
            .cache
            .iter()
            .filter(|(_, (s, _))| !matches!(s, Slot::Busy))
            .map(|(k, (_, used))| (*used, *k))
            .collect();
        idle.sort_unstable();
        for (_, k) in idle {
            if self.weight <= MAX_WEIGHT * 3 / 4 {
                break;
            }
            self.take(k);
        }
    }

    fn base_runs(&self, lang: &str, text: &str) -> Option<Arc<[CodeRun]>> {
        let affix = |old: &str| {
            let (a, b) = (old.as_bytes(), text.as_bytes());
            let mut p = a.iter().zip(b).take_while(|(x, y)| x == y).count();
            while !old.is_char_boundary(p) || !text.is_char_boundary(p) {
                p -= 1;
            }
            let mut s = a
                .iter()
                .rev()
                .zip(b.iter().rev())
                .take(a.len().min(b.len()) - p)
                .take_while(|(x, y)| x == y)
                .count();
            while !old.is_char_boundary(old.len() - s) || !text.is_char_boundary(text.len() - s) {
                s -= 1;
            }
            (p, s)
        };
        let (old, runs, p, s) = self
            .recent
            .iter()
            .filter(|(l, ..)| l == lang)
            .map(|(_, t, r)| (t, r, affix(t)))
            .max_by_key(|(_, _, (p, s))| p + s)
            .map(|(t, r, (p, s))| (t, r, p, s))?;
        if (p + s) * 4 < old.len().max(text.len()) * 3 {
            return None;
        }
        let tail = old.len() - s;
        let delta = text.len() as i64 - old.len() as i64;
        let moved: Vec<CodeRun> = runs
            .iter()
            .filter_map(|r| {
                if r.end as usize <= p {
                    Some(*r)
                } else if r.start as usize >= tail {
                    Some(CodeRun {
                        start: (i64::from(r.start) + delta) as u32,
                        end: (i64::from(r.end) + delta) as u32,
                        ..*r
                    })
                } else {
                    None
                }
            })
            .collect();
        (!moved.is_empty()).then(|| moved.into())
    }
}

fn similar(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    (pre + suf) * 4 >= a.len().max(b.len()) * 3
}

struct Exit(Weak<Mutex<Inner>>);
impl Drop for Exit {
    fn drop(&mut self) {
        if let Some(a) = self.0.upgrade() {
            let mut g = a.lock();
            g.tx = None;
            let busy: Vec<u64> = g
                .cache
                .iter()
                .filter(|(_, (s, _))| matches!(s, Slot::Busy))
                .map(|(k, _)| *k)
                .collect();
            for k in busy {
                g.take(k);
            }
        }
    }
}

fn worker(rx: Receiver<Job>, inner: Weak<Mutex<Inner>>, waker: Arc<dyn Waker>, idle: Duration) {
    let _exit = Exit(inner.clone());
    let mut sets = Sets::default();
    let mut queue = std::collections::VecDeque::new();
    loop {
        let job = match queue.pop_front().map_or_else(|| rx.recv_timeout(idle), Ok) {
            Ok(j) => j,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                let Some(a) = inner.upgrade() else { return };
                let mut g = a.lock();
                match rx.try_recv() {
                    Ok(j) => j,
                    Err(_) => {
                        g.tx = None;
                        return;
                    }
                }
            }
        };
        queue.extend(rx.try_iter());
        if queue
            .iter()
            .any(|n| n.lang == job.lang && similar(&n.text, &job.text))
        {
            let Some(a) = inner.upgrade() else { return };
            a.lock().take(job.key);
            continue;
        }
        if sets.core.is_none()
            && !is_bundled(&job.lang)
            && !is_typst(&job.lang)
            && !is_mermaid(&job.lang)
            && !is_d2(&job.lang)
        {
            let Some(a) = inner.upgrade() else { return };
            a.lock().loading = true;
            waker.wake();
        }
        let runs = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            sets.highlight(&job.lang, &job.text, BUDGET)
        }))
        .unwrap_or_else(|_| {
            sets = Sets::default();
            None
        });
        let Some(a) = inner.upgrade() else { return };
        {
            let mut g = a.lock();
            if let Some(r) = &runs {
                if g.recent.len() >= RECENT {
                    g.recent.remove(0);
                }
                g.recent
                    .push((job.lang.clone(), job.text.clone(), r.clone()));
            }
            g.put(job.key, runs.map_or(Slot::Plain, Slot::Runs));
            g.done += 1;
            g.loading = false;
        }
        waker.wake();
    }
}

#[derive(Default)]
struct Sets {
    core: Option<SyntaxSet>,
    #[cfg(bundled_syntaxes)]
    bundled: Option<Vec<Option<Option<SyntaxSet>>>>,
}

impl Sets {
    fn highlight(&mut self, lang: &str, text: &str, budget: Duration) -> Option<Arc<[CodeRun]>> {
        #[cfg(feature = "typst")]
        if is_typst(lang) {
            return typ_runs(text);
        }
        if is_mermaid(lang) {
            return mermaid_runs(text);
        }
        if is_d2(lang) {
            return d2_runs(text);
        }
        let (ss, bundled) = self.set_for(lang)?;
        let syn = find_syntax(ss, lang).or_else(|| ss.syntaxes().first().filter(|_| bundled))?;
        #[cfg(test)]
        assert!(!text.contains("PANIC_NOW"), "injected");
        let (mut runs, mut cut) = run(ss, syn, text, budget);
        if cut {
            (runs, cut) = run(ss, syn, text, budget);
        }
        let _ = cut;
        (!runs.is_empty()).then(|| runs.into())
    }

    fn set_for<'a>(&'a mut self, lang: &str) -> Option<(&'a SyntaxSet, bool)> {
        #[cfg(bundled_syntaxes)]
        {
            if let Some(i) = BUNDLED_SYNTAXES.iter().position(|(t, _)| t.contains(&lang)) {
                let slots = self
                    .bundled
                    .get_or_insert_with(|| vec![None; BUNDLED_SYNTAXES.len()]);
                let dump = BUNDLED_SYNTAXES[i].1;
                return slots[i]
                    .get_or_insert_with(|| syntect::dumps::from_uncompressed_data(dump).ok())
                    .as_ref()
                    .map(|s| (s, true));
            }
        }
        let core = self
            .core
            .get_or_insert_with(two_face::syntax::extra_no_newlines);
        find_syntax(core, lang)?;
        Some((core, false))
    }
}

fn is_typst(lang: &str) -> bool {
    cfg!(feature = "typst") && matches!(lang, "typst" | "typ")
}

#[cfg(feature = "typst")]
fn typ_runs(text: &str) -> Option<Arc<[CodeRun]>> {
    use CodeClass::*;
    use iron_sheets_typst::TypTok as T;
    let mut toks = Vec::new();
    iron_sheets_typst::highlight(text, &mut toks);
    let mut out: Vec<CodeRun> = Vec::new();
    for (r, tok) in toks {
        let class = match tok {
            T::Comment => Comment,
            T::String | T::Raw => Str,
            T::Number => Num,
            T::Keyword | T::Heading => Kw,
            T::Function => Func,
            T::Label | T::Ref | T::MathDelim | T::MathOp => Type,
            _ => continue,
        };
        let mut at = r.start;
        for part in text[r].split('\n') {
            let (a, b) = (at, at + part.trim_end_matches('\r').len());
            at += part.len() + 1;
            if b == a {
                continue;
            }
            match out.last_mut() {
                Some(l) if l.end as usize == a && l.class == class => l.end = b as u32,
                _ => out.push(CodeRun {
                    start: a as u32,
                    end: b as u32,
                    class,
                }),
            }
        }
    }
    (!out.is_empty()).then(|| out.into())
}

fn is_mermaid(lang: &str) -> bool {
    matches!(lang, "mermaid" | "mmd")
}

const MERMAID_KW: &[&str] = &[
    "graph",
    "flowchart",
    "sequenceDiagram",
    "classDiagram",
    "stateDiagram",
    "erDiagram",
    "gantt",
    "pie",
    "journey",
    "gitGraph",
    "mindmap",
    "timeline",
    "quadrantChart",
    "requirementDiagram",
    "xychart",
    "sankey",
    "block",
    "packet",
    "kanban",
    "architecture",
    "subgraph",
    "end",
    "direction",
    "TB",
    "TD",
    "BT",
    "RL",
    "LR",
    "participant",
    "actor",
    "loop",
    "alt",
    "else",
    "opt",
    "par",
    "and",
    "critical",
    "break",
    "rect",
    "note",
    "Note",
    "over",
    "activate",
    "deactivate",
    "autonumber",
    "class",
    "classDef",
    "style",
    "linkStyle",
    "click",
    "title",
    "section",
    "dateFormat",
    "axisFormat",
    "state",
    "as",
    "showData",
    "commit",
    "branch",
    "checkout",
    "merge",
];

fn mermaid_runs(text: &str) -> Option<Arc<[CodeRun]>> {
    let mut out: Vec<CodeRun> = Vec::new();
    let mut push = |a: usize, b: usize, class: CodeClass| {
        out.push(CodeRun {
            start: a as u32,
            end: b as u32,
            class,
        });
    };
    let mut base = 0;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw).as_bytes();
        let (mut i, mut label) = (0, 0u32);
        while i < line.len() {
            let c = line[i];
            let run =
                |i: usize, f: fn(u8) -> bool| i + line[i..].iter().take_while(|&&b| f(b)).count();
            let j = if line[i..].starts_with(b"%%") {
                push(base + i, base + line.len(), CodeClass::Comment);
                line.len()
            } else if c == b'"' {
                let j = line[i + 1..]
                    .iter()
                    .position(|&b| b == b'"')
                    .map_or(line.len(), |p| i + p + 2);
                push(base + i, base + j, CodeClass::Str);
                j
            } else if matches!(c, b'[' | b'(' | b'{') {
                label += 1;
                i + 1
            } else if matches!(c, b']' | b')' | b'}') {
                label = label.saturating_sub(1);
                i + 1
            } else if label > 0 {
                i + 1
            } else if c.is_ascii_alphabetic() || c == b'_' {
                let j = run(i, |b| b.is_ascii_alphanumeric() || b == b'_');
                if MERMAID_KW.contains(&std::str::from_utf8(&line[i..j]).unwrap_or("")) {
                    push(base + i, base + j, CodeClass::Kw);
                }
                j
            } else if c.is_ascii_digit() {
                let j = run(i, |b| b.is_ascii_digit() || b == b'.');
                push(base + i, base + j, CodeClass::Num);
                j
            } else if matches!(c, b'-' | b'=' | b'.' | b'<' | b'>') {
                let j = run(i, |b| matches!(b, b'-' | b'=' | b'.' | b'<' | b'>'));
                if j - i >= 2 && line[i..j].iter().any(|&b| b == b'-' || b == b'=') {
                    push(base + i, base + j, CodeClass::Type);
                }
                j
            } else {
                i + 1
            };
            i = j;
        }
        base += raw.len() + 1;
    }
    (!out.is_empty()).then(|| out.into())
}

fn is_d2(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("d2")
}

const D2_KW: &[&str] = &[
    "label",
    "shape",
    "icon",
    "constraint",
    "tooltip",
    "annotation",
    "link",
    "near",
    "width",
    "height",
    "direction",
    "elk-layer-constraint",
    "top",
    "left",
    "grid-rows",
    "grid-columns",
    "grid-gap",
    "vertical-gap",
    "horizontal-gap",
    "class",
    "vars",
    "style",
    "source-arrowhead",
    "target-arrowhead",
    "classes",
    "layers",
    "scenarios",
    "steps",
    "opacity",
    "stroke",
    "fill",
    "fill-pattern",
    "stroke-width",
    "stroke-dash",
    "border-radius",
    "font",
    "font-size",
    "font-color",
    "bold",
    "italic",
    "underline",
    "text-transform",
    "shadow",
    "multiple",
    "double-border",
    "3d",
    "animated",
    "filled",
    "d2-config",
];

const D2_CONFIG_KW: &[&str] = &[
    "layout-engine",
    "theme-id",
    "dark-theme-id",
    "theme-overrides",
    "dark-theme-overrides",
    "sketch",
    "pad",
    "center",
    "data",
];

const D2_TEXT_KW: &[&str] = &["label", "tooltip", "link", "icon", "annotation"];

fn d2_push(out: &mut Vec<CodeRun>, t: &[u8], a: usize, b: usize, class: CodeClass) {
    let mut s = a;
    for seg in t[a..b].split(|&c| c == b'\n') {
        let e = s + seg.len();
        let end = e - usize::from(seg.ends_with(b"\r"));
        if end > s {
            out.push(CodeRun {
                start: s as u32,
                end: end as u32,
                class,
            });
        }
        s = e + 1;
    }
}

fn d2_find(t: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    let h = t.get(from..)?;
    let first = *pat.first()?;
    h.iter()
        .enumerate()
        .filter(|(_, b)| **b == first)
        .find(|(k, _)| h[*k..].starts_with(pat))
        .map(|(k, _)| from + k)
}

fn d2_runs(text: &str) -> Option<Arc<[CodeRun]>> {
    use CodeClass::*;
    let t = text.as_bytes();
    let mut out: Vec<CodeRun> = Vec::new();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
    let (mut i, mut value, mut kw_key, mut sq) = (0, false, false, 0usize);
    let (mut le, mut depth, mut cfg_at, mut cfg_next) = (0, 0usize, None, false);
    while i < t.len() {
        if i >= le {
            le = d2_find(t, i, b"\n").unwrap_or(t.len());
        }
        let (c, rest) = (t[i], &t[i..]);
        let j = if c == b'\n' {
            (value, kw_key, sq, cfg_next) = (false, false, 0, false);
            i + 1
        } else if c.is_ascii_whitespace() {
            i + 1
        } else if rest.starts_with(b"\"\"\"") {
            let j = d2_find(t, i + 3, b"\"\"\"").map_or(t.len(), |p| p + 3);
            d2_push(&mut out, t, i, j, Comment);
            j
        } else if c == b'#' {
            let j = le;
            d2_push(&mut out, t, i, j, Comment);
            j
        } else if c == b'"' {
            let (end, mut j, mut from) = (le, i + 1, i);
            while j < end && t[j] != b'"' {
                if t[j] == b'\\' && j + 1 < end && t[j + 1].is_ascii() {
                    d2_push(&mut out, t, from, j, Str);
                    d2_push(&mut out, t, j, j + 2, Func);
                    from = j + 2;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            let j = (j + 1).min(end);
            d2_push(&mut out, t, from, j, Str);
            j
        } else if c == b'\'' {
            let end = le;
            let j = d2_find(&t[..end], i + 1, b"'").map_or(end, |p| p + 1);
            d2_push(&mut out, t, i, j, Str);
            j
        } else if c == b'|' {
            let q = i
                + 1
                + t[i + 1..]
                    .iter()
                    .take_while(|&&b| !b.is_ascii_whitespace() && !word(b))
                    .count();
            let tag = q + t[q..]
                .iter()
                .take_while(|&&b| !b.is_ascii_whitespace())
                .count();
            let mut close = t[i + 1..q].to_vec();
            close.push(b'|');
            let j = d2_find(t, tag, &close).map_or(t.len(), |p| p + close.len());
            d2_push(&mut out, t, i, q, Str);
            d2_push(&mut out, t, q, tag, Kw);
            d2_push(&mut out, t, tag, j, Str);
            j
        } else if rest.starts_with(b"${") || rest.starts_with(b"...${") {
            let end = le;
            let j = d2_find(&t[..end], i, b"}").map_or(end, |p| p + 1);
            d2_push(&mut out, t, i, j, Func);
            j
        } else if c == b'@' || rest.starts_with(b"...@") {
            let j = i + rest
                .iter()
                .take_while(|&&b| !b.is_ascii_whitespace() && !b";{}[]".contains(&b))
                .count();
            d2_push(&mut out, t, i, j, Func);
            j
        } else if c == b';' && sq > 0 {
            i + 1
        } else if matches!(c, b';' | b'{' | b'}') {
            (value, kw_key) = (false, false);
            if c == b'{' {
                depth += 1;
                if std::mem::take(&mut cfg_next) {
                    cfg_at = Some(depth);
                }
            } else if c == b'}' {
                if cfg_at.is_some_and(|d| depth <= d) {
                    cfg_at = None;
                }
                depth = depth.saturating_sub(1);
            } else {
                cfg_next = false;
            }
            i + 1
        } else if c == b'[' || c == b']' {
            sq = if c == b'[' {
                sq + 1
            } else {
                sq.saturating_sub(1)
            };
            i + 1
        } else if value {
            let mut j = i;
            while j < t.len() && !b";{}[]#\n".contains(&t[j]) && !t[j..].starts_with(b"${") {
                j += 1 + usize::from(
                    t[j] == b'\\' && j + 1 < t.len() && t[j + 1].is_ascii() && t[j + 1] != b'\n',
                );
            }
            let e = i + t[i..j].trim_ascii_end().len();
            let v = &text[i..e];
            let num = v.strip_prefix('-').unwrap_or(v);
            let class = if (!num.is_empty()
                && num.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && num.as_bytes()[0].is_ascii_digit())
                || ["true", "false", "null"]
                    .iter()
                    .any(|k| v.eq_ignore_ascii_case(k))
            {
                Num
            } else if kw_key {
                Type
            } else {
                Str
            };
            d2_push(&mut out, t, i, e, class);
            j
        } else if c == b':' {
            value = true;
            i + 1
        } else if matches!(c, b'-' | b'<' | b'>') {
            let j = i + rest
                .iter()
                .take_while(|&&b| matches!(b, b'-' | b'<' | b'>'))
                .count();
            if j - i >= 2 && t[i..j].contains(&b'-') {
                d2_push(&mut out, t, i, j, Type);
            }
            j
        } else if c == b'*' {
            let j = i + rest.iter().take_while(|&&b| b == b'*').count();
            d2_push(&mut out, t, i, j, Func);
            j
        } else if c == b'&' || rest.starts_with(b"!&") {
            let j = i + 1 + usize::from(c == b'!');
            d2_push(&mut out, t, i, j, Kw);
            j
        } else if word(c) {
            let mut j = i;
            while j < t.len()
                && (word(t[j]) || t[j] == b'-' && t.get(j + 1).copied().is_some_and(word))
            {
                j += 1;
            }
            let w = &text[i..j];
            let lower = w.to_ascii_lowercase();
            let kw = D2_KW.contains(&lower.as_str())
                || (cfg_at.is_some() || cfg_next) && D2_CONFIG_KW.contains(&lower.as_str());
            cfg_next |= lower == "d2-config";
            kw_key = kw && !D2_TEXT_KW.contains(&lower.as_str());
            if kw {
                d2_push(&mut out, t, i, j, Kw);
            } else if w == "_" {
                d2_push(&mut out, t, i, j, Func);
            } else if sq > 0 && w.bytes().all(|b| b.is_ascii_digit()) {
                d2_push(&mut out, t, i, j, Num);
            }
            j
        } else {
            i + 1
        };
        i = j;
    }
    (!out.is_empty()).then(|| out.into())
}

fn is_bundled(_lang: &str) -> bool {
    #[cfg(bundled_syntaxes)]
    {
        return BUNDLED_SYNTAXES.iter().any(|(t, _)| t.contains(&_lang));
    }
    #[allow(unreachable_code)]
    false
}

pub fn syntax_tokens(arg: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for t in arg
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
    {
        if t.contains(['/', '\\', '.']) {
            return Err(format!(
                "{t:?} is not a plain name (the fenced-block language)"
            ));
        }
        if !out.iter().any(|o| o == t) {
            out.push(t.to_string());
        }
    }
    if out.is_empty() {
        return Err("no token given".into());
    }
    Ok(out)
}

fn find_syntax<'a>(ss: &'a SyntaxSet, lang: &str) -> Option<&'a SyntaxReference> {
    if matches!(lang, "bash" | "sh" | "shell" | "zsh" | "console") {
        if let Some(s) = ss.find_syntax_by_name("Bourne Again Shell (bash)") {
            return Some(s);
        }
    }
    ss.find_syntax_by_token(lang).or_else(|| {
        ss.syntaxes()
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(lang))
    })
}

fn classes() -> Vec<(Scope, Option<CodeClass>)> {
    use CodeClass::*;
    [
        ("comment", Some(Comment)),
        ("string", Some(Str)),
        ("constant.numeric", Some(Num)),
        ("constant.language", Some(Kw)),
        ("keyword.operator", None),
        ("keyword", Some(Kw)),
        ("storage", Some(Kw)),
        ("entity.name.function", Some(Func)),
        ("support.function", Some(Func)),
        ("entity.name", Some(Type)),
        ("support.type", Some(Type)),
    ]
    .into_iter()
    .filter_map(|(name, class)| Some((Scope::new(name).ok()?, class)))
    .collect()
}

fn class_of(table: &[(Scope, Option<CodeClass>)], st: &ScopeStack) -> Option<CodeClass> {
    st.as_slice()
        .iter()
        .rev()
        .find_map(|sc| {
            table
                .iter()
                .find(|(p, _)| p.is_prefix_of(*sc))
                .map(|(_, c)| *c)
        })
        .flatten()
}

fn run(
    ss: &SyntaxSet,
    syn: &SyntaxReference,
    text: &str,
    budget: Duration,
) -> (Vec<CodeRun>, bool) {
    let table = classes();
    let (mut ps, mut stack) = (ParseState::new(syn), ScopeStack::new());
    let (start, mut out, mut base) = (Instant::now(), Vec::<CodeRun>::new(), 0usize);
    let push = |out: &mut Vec<CodeRun>, a: usize, b: usize, class: Option<CodeClass>| {
        let Some(class) = class.filter(|_| b > a) else {
            return;
        };
        match out.last_mut() {
            Some(l) if l.end as usize == a && l.class == class => l.end = b as u32,
            _ => out.push(CodeRun {
                start: a as u32,
                end: b as u32,
                class,
            }),
        }
    };
    for raw in text.split('\n') {
        if start.elapsed() >= budget {
            return (out, true);
        }
        if raw.len() > MAX_LINE {
            break;
        }
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let Ok(ops) = ps.parse_line(line, ss) else {
            break;
        };
        let (mut last, mut cls) = (0usize, class_of(&table, &stack));
        for (i, op) in ops {
            let i = i.min(line.len());
            push(&mut out, base + last, base + i, cls);
            last = last.max(i);
            if stack.apply(&op).is_err() {
                return (out, false);
            }
            cls = class_of(&table, &stack);
        }
        push(&mut out, base + last, base + line.len(), cls);
        base += raw.len() + 1;
    }
    (out, false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_syntax_dump_takes_several_tokens() {
        let t = super::syntax_tokens;
        assert_eq!(t("abap"), Ok(vec!["abap".to_string()]));
        assert_eq!(
            t("abap, ab  sap,abap"),
            Ok(["abap", "ab", "sap"].map(String::from).to_vec())
        );
        assert!(t(" , ").is_err());
        assert!(t("abap,x.y").is_err());
        assert!(t("a/b").is_err());
    }

    use super::*;
    use std::time::Duration;

    struct NoWake;
    impl Waker for NoWake {
        fn wake(&self) {}
    }

    fn hl(idle: Duration) -> SyntectHighlighter {
        SyntectHighlighter::with_idle(Arc::new(NoWake), idle)
    }

    fn wait(h: &SyntectHighlighter, lang: &str, text: &str) -> CodeHl {
        for _ in 0..400 {
            match h.get(lang, text) {
                CodeHl::Pending(_) => std::thread::sleep(Duration::from_millis(10)),
                r => return r,
            }
        }
        panic!("still pending");
    }

    fn runs(lang: &str, text: &str) -> Vec<CodeRun> {
        let mut s = Sets::default();
        s.highlight(lang, text, Duration::from_secs(5))
            .map(|r| r.to_vec())
            .unwrap_or_default()
    }

    fn spans<'a>(text: &'a str, r: &[CodeRun]) -> Vec<(CodeClass, &'a str)> {
        r.iter()
            .map(|r| (r.class, &text[r.start as usize..r.end as usize]))
            .collect()
    }

    #[test]
    fn rust_scopes_map_to_classes() {
        let t = "fn main() { let s = \"hi\"; // c\n    42 }";
        let sp = spans(t, &runs("rust", t));
        assert!(sp.contains(&(CodeClass::Kw, "fn")), "{sp:?}");
        assert!(sp.contains(&(CodeClass::Func, "main")), "{sp:?}");
        assert!(
            sp.contains(&(CodeClass::Str, "\"hi\"")),
            "quotes belong to the string: {sp:?}"
        );
        assert!(sp.contains(&(CodeClass::Comment, "// c")), "{sp:?}");
        assert!(sp.contains(&(CodeClass::Num, "42")), "{sp:?}");
    }

    #[test]
    #[cfg(bundled_syntaxes)]
    fn bundled_syntaxes_work_and_have_their_own_sets() {
        let b = "if [ -n \"$X\" ]; then echo hi # c\nfi";
        let sp = spans(b, &runs("bash", b));
        assert!(
            sp.contains(&(CodeClass::Kw, "if")) && sp.iter().any(|(c, _)| *c == CodeClass::Comment),
            "{sp:?}"
        );
        for (tokens, dump) in BUNDLED_SYNTAXES {
            let set = syntect::dumps::from_uncompressed_data(dump).expect("dump loads");
            assert!(
                find_syntax(&set, tokens[0]).is_some(),
                "{tokens:?}: grammar not found by its own token"
            );
            for t in *tokens {
                let sample = "x = \"s\"; // c\n# c\ny = 't';\n";
                assert!(!runs(t, sample).is_empty(), "{t}: no runs");
            }
        }
    }

    #[cfg(feature = "typst")]
    #[test]
    fn typst_fences_use_the_typst_highlighter() {
        let t = "= Head\n#let x = \"s\" // c\n/* a\nb */ 42";
        let sp = spans(t, &runs("typst", t));
        assert!(sp.contains(&(CodeClass::Kw, "#let")), "{sp:?}");
        assert!(sp.contains(&(CodeClass::Str, "\"s\"")), "{sp:?}");
        assert!(sp.contains(&(CodeClass::Comment, "// c")), "{sp:?}");
        assert!(sp.iter().all(|(_, s)| !s.contains('\n')), "{sp:?}");
        assert_eq!(runs("typ", t), runs("typst", t));
    }

    #[test]
    fn svg_and_xml_use_the_xml_grammar() {
        let t = "<svg width=\"10\"><!-- c --><rect/></svg>";
        for l in ["svg", "xml"] {
            let sp = spans(t, &runs(l, t));
            assert!(
                sp.iter().any(|(c, _)| *c == CodeClass::Comment),
                "{l}: {sp:?}"
            );
            assert!(sp.iter().any(|(c, _)| *c == CodeClass::Str), "{l}: {sp:?}");
            assert!(sp.contains(&(CodeClass::Type, "svg")), "{l}: {sp:?}");
        }
    }

    #[test]
    fn mermaid_is_tokenized() {
        let t = "%% note\r\nflowchart LR\n  A[\"Start\"] --> B{Ok?}\n  B -.-> C2 ==> D\nsequenceDiagram\n  Alice->>Bob: hi\npie\n  \"x\" : 42\n";
        let sp = spans(t, &runs("mermaid", t));
        for want in [
            (CodeClass::Comment, "%% note"),
            (CodeClass::Kw, "flowchart"),
            (CodeClass::Kw, "LR"),
            (CodeClass::Str, "\"Start\""),
            (CodeClass::Type, "-->"),
            (CodeClass::Type, "-.->"),
            (CodeClass::Type, "==>"),
            (CodeClass::Type, "->>"),
            (CodeClass::Kw, "sequenceDiagram"),
            (CodeClass::Kw, "pie"),
            (CodeClass::Num, "42"),
        ] {
            assert!(sp.contains(&want), "{want:?} in {sp:?}");
        }
        assert!(
            !sp.iter()
                .any(|(_, s)| ["A", "C2", "Alice", "hi", "2"].contains(s)),
            "{sp:?}"
        );
        assert!(sp.iter().all(|(_, s)| !s.contains(['\n', '\r'])), "{sp:?}");
        assert_eq!(runs("mmd", t), runs("mermaid", t));
    }

    #[test]
    fn d2_fences_match_case_insensitively() {
        let t = "x -> y: { shape: circle }\n";
        assert!(!runs("d2", t).is_empty());
        assert_eq!(runs("D2", t), runs("d2", t));
        assert_eq!(lang_token("D2 {title}"), "d2");
    }

    fn d2_has(t: &str, want: &[(CodeClass, &str)], plain: &[&str]) {
        let sp = spans(t, &runs("d2", t));
        for w in want {
            assert!(sp.contains(w), "{w:?} in {sp:?}");
        }
        assert!(!sp.iter().any(|(_, s)| plain.contains(s)), "{sp:?}");
        assert!(sp.iter().all(|(_, s)| !s.contains(['\n', '\r'])), "{sp:?}");
    }

    #[test]
    fn d2_is_tokenized() {
        let t = "# a comment\r\nx: \"Server\" { shape: cylinder }\nx -> y: hi # note\ny <-> z\nz.style.stroke-width: 3\nvars: { d2-config: { layout-engine: elk } }\nw.3d: true\na: ${name}\n";
        d2_has(
            t,
            &[
                (CodeClass::Comment, "# a comment"),
                (CodeClass::Str, "\"Server\""),
                (CodeClass::Kw, "shape"),
                (CodeClass::Type, "cylinder"),
                (CodeClass::Type, "->"),
                (CodeClass::Str, "hi"),
                (CodeClass::Comment, "# note"),
                (CodeClass::Type, "<->"),
                (CodeClass::Kw, "style"),
                (CodeClass::Kw, "stroke-width"),
                (CodeClass::Num, "3"),
                (CodeClass::Kw, "d2-config"),
                (CodeClass::Kw, "layout-engine"),
                (CodeClass::Type, "elk"),
                (CodeClass::Kw, "3d"),
                (CodeClass::Num, "true"),
                (CodeClass::Func, "${name}"),
            ],
            &["x", "y", "z", "w", "a"],
        );
        d2_has("vars: {}\n", &[(CodeClass::Kw, "vars")], &[]);
    }

    #[test]
    fn d2_connectors_and_key_positions() {
        let t = "a -- b\nc <- d\ne --> f\nmy-node -> label\n(a -> b)[0].style.animated: true\n";
        d2_has(
            t,
            &[
                (CodeClass::Type, "--"),
                (CodeClass::Type, "<-"),
                (CodeClass::Type, "-->"),
                (CodeClass::Kw, "label"),
                (CodeClass::Num, "0"),
                (CodeClass::Kw, "animated"),
            ],
            &["my-node", "my", "node", "a", "b"],
        );
    }

    #[test]
    fn d2_labels_after_colon() {
        let t = "x: Hello world; y: -1.5\nz: Label {\n  label: The text\n  tooltip: tip here\n}\nk: null\nURL.link: https://a.b/c?x=1\n";
        d2_has(
            t,
            &[
                (CodeClass::Str, "Hello world"),
                (CodeClass::Num, "-1.5"),
                (CodeClass::Str, "Label"),
                (CodeClass::Kw, "label"),
                (CodeClass::Str, "The text"),
                (CodeClass::Kw, "tooltip"),
                (CodeClass::Str, "tip here"),
                (CodeClass::Num, "null"),
                (CodeClass::Kw, "link"),
                (CodeClass::Str, "https://a.b/c?x=1"),
            ],
            &["y", "z", "k"],
        );
    }

    #[test]
    fn d2_strings_and_escapes() {
        let t = "a: \"say \\\"hi\\\"\" # c\nb: 'single # not comment'\nc: \"open\nd\n";
        d2_has(
            t,
            &[
                (CodeClass::Str, "\"say "),
                (CodeClass::Func, "\\\""),
                (CodeClass::Str, "hi"),
                (CodeClass::Comment, "# c"),
                (CodeClass::Str, "'single # not comment'"),
                (CodeClass::Str, "\"open"),
            ],
            &["d"],
        );
    }

    #[test]
    fn d2_block_strings_and_block_comments() {
        let t = "doc: |md\n  # Title\n  - a -> b\n|\ncode: |||ts\n  const x = a | b\n|||\n\"\"\"\nblock -> comment\n\"\"\"\nafter -> x\nbt: |`md a|b `|\n";
        d2_has(
            t,
            &[
                (CodeClass::Str, "|"),
                (CodeClass::Kw, "md"),
                (CodeClass::Str, "  # Title"),
                (CodeClass::Str, "  - a -> b"),
                (CodeClass::Kw, "ts"),
                (CodeClass::Str, "  const x = a | b"),
                (CodeClass::Str, "|||"),
                (CodeClass::Comment, "\"\"\""),
                (CodeClass::Comment, "block -> comment"),
                (CodeClass::Type, "->"),
                (CodeClass::Str, "|`"),
                (CodeClass::Str, " a|b `|"),
            ],
            &["after", "x"],
        );
        let sp = spans(t, &runs("d2", t));
        assert!(!sp.contains(&(CodeClass::Comment, "# Title")), "{sp:?}");
    }

    #[test]
    fn d2_globs_parents_vars_imports_and_filters() {
        let t = "*.style.fill: red\n**.shape: circle\na.b: { _.c -> d }\nx: ${v.name} and ${w}\n...@shared\nm: @models.d2\n...${base}\n*: { &shape: circle; !&label: x }\nlayers: { one: { steps: { s: {} } } }\nscenarios: {}\n";
        d2_has(
            t,
            &[
                (CodeClass::Func, "*"),
                (CodeClass::Func, "**"),
                (CodeClass::Type, "red"),
                (CodeClass::Func, "_"),
                (CodeClass::Func, "${v.name}"),
                (CodeClass::Str, "and"),
                (CodeClass::Func, "${w}"),
                (CodeClass::Func, "...@shared"),
                (CodeClass::Func, "@models.d2"),
                (CodeClass::Func, "...${base}"),
                (CodeClass::Kw, "&"),
                (CodeClass::Kw, "!&"),
                (CodeClass::Kw, "layers"),
                (CodeClass::Kw, "steps"),
                (CodeClass::Kw, "scenarios"),
            ],
            &["a", "b", "c", "d", "one", "s"],
        );
    }

    #[test]
    fn d2_keywords_are_case_insensitive_and_brackets_hold_values() {
        let t = "A.SHAPE: Circle\nx.class: [one; two]\nx.style.font-color: \"#f00\"\n";
        d2_has(
            t,
            &[
                (CodeClass::Kw, "SHAPE"),
                (CodeClass::Type, "Circle"),
                (CodeClass::Kw, "class"),
                (CodeClass::Type, "one"),
                (CodeClass::Type, "two"),
                (CodeClass::Str, "\"#f00\""),
            ],
            &["A", "x"],
        );
    }

    #[test]
    fn d2_config_keys_are_keywords_only_under_d2_config() {
        let t = "data -> center\nvars: {\n  d2-config: {\n    sketch: true\n    theme-id: 4\n  }\n  center: x\n}\nvars.d2-config.pad: 8\n";
        d2_has(
            t,
            &[
                (CodeClass::Kw, "d2-config"),
                (CodeClass::Kw, "sketch"),
                (CodeClass::Kw, "theme-id"),
                (CodeClass::Kw, "pad"),
                (CodeClass::Num, "8"),
            ],
            &["data", "center"],
        );
    }

    #[test]
    fn d2_a_trailing_backslash_ends_with_its_line() {
        let t = "a: x\\\nb: y\n";
        d2_has(t, &[(CodeClass::Str, "x\\"), (CodeClass::Str, "y")], &["b"]);
    }

    #[test]
    fn d2_runs_survive_random_input() {
        const ALPHABET: &[&str] = &[
            "a",
            "1",
            " ",
            "\n",
            "\r\n",
            "\\",
            "\"",
            "'",
            "|",
            "`",
            "#",
            "$",
            "{",
            "}",
            "[",
            "]",
            ":",
            ";",
            "-",
            "<",
            ">",
            "*",
            "&",
            "!",
            "@",
            ".",
            "_",
            "é",
            "→",
            "😀",
            "\"\"\"",
            "${",
            "...",
            "md",
            "shape",
            "d2-config",
            "\t",
        ];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize
        };
        for _ in 0..2000 {
            let n = next() % 80;
            let t: String = (0..n).map(|_| ALPHABET[next() % ALPHABET.len()]).collect();
            let runs = d2_runs(&t).map(|r| r.to_vec()).unwrap_or_default();
            let mut end = 0;
            for r in &runs {
                let (a, b) = (r.start as usize, r.end as usize);
                assert!(a >= end && a < b && b <= t.len(), "{t:?}: {runs:?}");
                assert!(
                    t.is_char_boundary(a) && t.is_char_boundary(b),
                    "{t:?}: {r:?}"
                );
                assert!(!t[a..b].contains(['\n', '\r']), "{t:?}: {r:?}");
                end = b;
            }
        }
    }

    #[cfg(feature = "d2")]
    #[test]
    fn d2_keywords_match_the_parser() {
        use d2_rs_core::ast::keywords as k;
        for kw in k::SIMPLE_RESERVED_KEYWORDS
            .iter()
            .chain(k::RESERVED_KEYWORD_HOLDERS)
            .chain(k::COMPOSITE_RESERVED_KEYWORDS)
            .chain(k::STYLE_KEYWORDS)
            .chain(k::BOARD_KEYWORDS)
        {
            assert!(D2_KW.contains(kw), "{kw}");
            assert!(!D2_CONFIG_KW.contains(kw), "{kw}");
        }
    }

    #[test]
    #[ignore]
    fn d2_measure() {
        let unit = "# c\nserver: \"Web\" { shape: cylinder; style.fill: \"#eef\" }\nserver -> db: query { style.animated: true }\ndoc: |md\n  # T\n|\nx.label: Some text ${v}\n";
        let t = unit.repeat(2000 / unit.lines().count());
        let t0 = Instant::now();
        let n = d2_runs(&t).map_or(0, |r| r.len());
        println!(
            "d2 {} lines: {:?}, {n} runs",
            t.lines().count(),
            t0.elapsed()
        );
    }

    #[test]
    fn mermaid_labels_stay_plain() {
        let t = "flowchart TD\n  A[graph end] --> B(loop \"x\") --> C{note}\n";
        let sp = spans(t, &runs("mermaid", t));
        assert!(sp.contains(&(CodeClass::Kw, "flowchart")), "{sp:?}");
        assert!(sp.contains(&(CodeClass::Str, "\"x\"")), "{sp:?}");
        for w in ["graph", "end", "loop", "note"] {
            assert!(
                !sp.contains(&(CodeClass::Kw, w)),
                "{w} inside a label: {sp:?}"
            );
        }
    }

    #[test]
    fn aliases_resolve() {
        let core = two_face::syntax::extra_no_newlines();
        for l in [
            "rust", "rs", "bash", "sh", "shell", "zsh", "py", "python", "js", "json", "toml",
            "yaml", "sql", "c", "cpp", "html", "css",
        ] {
            assert!(find_syntax(&core, l).is_some(), "{l}");
        }
        assert!(find_syntax(&core, "nonsense").is_none());
    }

    #[test]
    fn runs_tile_the_text_and_never_cross_a_newline() {
        let t =
            "fn a() {\n    let s = \"multi\nline\";\n    /* block\n comment */\n}\r\nlet é = 'x';";
        let r = runs("rust", t);
        assert!(!r.is_empty());
        let mut end = 0;
        for x in &r {
            assert!(
                x.start < x.end && x.start as usize >= end,
                "sorted and disjoint: {r:?}"
            );
            assert!(t.is_char_boundary(x.start as usize) && t.is_char_boundary(x.end as usize));
            assert!(
                !t[x.start as usize..x.end as usize].contains(['\n', '\r']),
                "{x:?}"
            );
            end = x.end as usize;
        }
        assert!(spans(t, &r).contains(&(CodeClass::Str, "line\"")));
    }

    #[test]
    fn budget_stops_the_parse_and_leaves_the_rest_plain() {
        let t = "let a = 1;\n".repeat(50);
        let mut s = Sets::default();
        assert!(s.highlight("rust", &t, Duration::ZERO).is_none());
        let ss = two_face::syntax::extra_no_newlines();
        let (full, cut) = run(
            &ss,
            find_syntax(&ss, "rust").unwrap(),
            &t,
            Duration::from_secs(5),
        );
        assert!(!cut);
        assert!(full.len() >= 50);
    }

    #[test]
    fn unknown_language_is_plain_and_asked_once() {
        let h = hl(IDLE);
        assert!(
            matches!(h.get("", "x"), CodeHl::Plain),
            "no language: no job"
        );
        assert!(matches!(wait(&h, "no-such-lang", "x = 1"), CodeHl::Plain));
        assert!(matches!(h.get("no-such-lang", "x = 1"), CodeHl::Plain));
        assert_eq!(h.inner.lock().cache.len(), 1);
    }

    #[test]
    fn too_big_blocks_stay_plain_without_a_job() {
        let h = hl(IDLE);
        assert!(matches!(
            h.get("rust", &"a\n".repeat(MAX_LINES + 1)),
            CodeHl::Plain
        ));
        assert!(matches!(
            h.get("rust", &"a".repeat(MAX_BYTES + 1)),
            CodeHl::Plain
        ));
        assert!(h.inner.lock().tx.is_none() && h.inner.lock().cache.is_empty());
    }

    #[test]
    fn worker_exits_when_idle_and_comes_back_on_demand() {
        let h = hl(Duration::from_millis(60));
        assert!(matches!(wait(&h, "rust", "fn a() {}"), CodeHl::Runs(_)));
        for _ in 0..200 {
            if h.inner.lock().tx.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(h.inner.lock().tx.is_none(), "worker left");
        assert!(matches!(h.get("rust", "fn a() {}"), CodeHl::Runs(_)));
        assert!(matches!(wait(&h, "rust", "fn b() {}"), CodeHl::Runs(_)));
    }

    #[test]
    fn a_panic_leaves_the_block_plain_and_nothing_busy() {
        let h = hl(IDLE);
        assert!(matches!(
            wait(&h, "rust", "fn a() {} // PANIC_NOW"),
            CodeHl::Plain
        ));
        assert!(
            matches!(wait(&h, "rust", "fn b() {}"), CodeHl::Runs(_)),
            "worker still serves"
        );
        assert!(
            !h.inner
                .lock()
                .cache
                .values()
                .any(|(s, _)| matches!(s, Slot::Busy))
        );
    }

    #[test]
    fn long_lines_end_the_coloured_part() {
        let t = format!(
            "let a = 1;\nlet s = \"{}\";\nlet b = 2;",
            "x".repeat(MAX_LINE + 1)
        );
        let r = runs("rust", &t);
        assert!(
            !r.is_empty() && r.iter().all(|x| (x.end as usize) <= "let a = 1;\n".len()),
            "{r:?}"
        );
    }

    #[test]
    fn an_edit_shows_the_old_colours_until_the_new_ones_arrive() {
        let h = hl(IDLE);
        let old = "fn main() {\n    let s = \"hi\";\n}\n";
        assert!(matches!(wait(&h, "rust", old), CodeHl::Runs(_)));
        let new = "fn main() {\n    let s = \"hiy\";\n}\n";
        if let CodeHl::Pending(Some(r)) = h.get("rust", new) {
            for x in r.iter() {
                assert!(
                    new.is_char_boundary(x.start as usize)
                        && new.is_char_boundary(x.end as usize)
                        && (x.end as usize) <= new.len()
                );
            }
            assert!(spans(new, &r).contains(&(CodeClass::Kw, "fn")));
        }
        let other = "struct Completely { different: u8 }\n".repeat(3);
        assert!(h.inner.lock().base_runs("rust", &other).is_none());
        let base = h.inner.lock().base_runs("rust", new).expect("base");
        assert!(spans(new, &base).contains(&(CodeClass::Kw, "fn")));
        let top = format!("// x\n{old}");
        let base = h.inner.lock().base_runs("rust", &top).expect("base");
        assert!(
            spans(&top, &base).contains(&(CodeClass::Str, "\"hi\"")),
            "{:?}",
            spans(&top, &base)
        );
    }

    #[test]
    fn the_cache_evicts_the_least_recently_used_by_weight() {
        let h = hl(IDLE);
        let run = |n: usize| {
            Slot::Runs(
                vec![
                    CodeRun {
                        start: 0,
                        end: 1,
                        class: CodeClass::Kw,
                    };
                    n
                ]
                .into(),
            )
        };
        {
            let mut g = h.inner.lock();
            for k in 0..4u64 {
                g.tick += 1;
                g.put(k, run(MAX_WEIGHT / 4));
            }
            g.tick += 1;
            g.put(9, Slot::Busy);
            g.cache.get_mut(&0).expect("0").1 = g.tick + 1;
            g.tick += 2;
            assert!(g.weight >= MAX_WEIGHT);
        }
        let _ = wait(&h, "rust", "fn a() {}");
        let g = h.inner.lock();
        assert!(g.weight < MAX_WEIGHT, "{}", g.weight);
        assert!(
            g.cache.contains_key(&0) && g.cache.contains_key(&9),
            "recently used and busy entries stay"
        );
        assert!(!g.cache.contains_key(&1) && !g.cache.contains_key(&2));
        assert_eq!(
            g.weight,
            g.cache.values().map(|(s, _)| weight(s)).sum::<usize>()
        );
    }

    fn rss_mb() -> f64 {
        let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        s.lines()
            .find(|l| l.starts_with("VmRSS"))
            .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
            .unwrap_or(0.0)
            / 1024.0
    }

    #[test]
    #[ignore]
    fn measure() {
        let rss0 = rss_mb();
        let t = Instant::now();
        let _ = two_face::syntax::extra_no_newlines();
        println!(
            "set load {:?}, rss {:.1} -> {:.1} MB",
            t.elapsed(),
            rss0,
            rss_mb()
        );
        #[cfg_attr(not(bundled_syntaxes), allow(unused_mut))]
        let mut samples: Vec<(&str, String)> = [("rust", "sample.rs"), ("bash", "sample.sh")]
            .iter()
            .map(|(a, b)| (*a, b.to_string()))
            .collect();
        #[cfg(bundled_syntaxes)]
        for (t, _) in BUNDLED_SYNTAXES {
            samples.push((t[0], format!("sample.{}", t[0])));
        }
        let mut sets = Sets::default();
        for (lang, f) in samples {
            let full = std::fs::read_to_string(
                std::path::Path::new(&std::env::var("SAMPLES").expect("SAMPLES dir")).join(f),
            )
            .expect("sample");
            let small: String = full.lines().take(25).collect::<Vec<_>>().join("\n");
            let t = Instant::now();
            sets.highlight(lang, &small, BUDGET);
            let first = t.elapsed();
            let t = Instant::now();
            sets.highlight(lang, &small, BUDGET);
            let warm = t.elapsed();
            let big: String = full.lines().take(1000).collect::<Vec<_>>().join("\n");
            let t = Instant::now();
            sets.highlight(lang, &big, BUDGET);
            println!(
                "{lang}: first 25 lines {first:?}, warm {warm:?}, 1000 lines {:?}, rss {:.1} MB",
                t.elapsed(),
                rss_mb()
            );
        }
        drop(sets);
        println!("after drop rss {:.1} MB", rss_mb());
        let h = hl(IDLE);
        let _ = wait(&h, "rust", "fn a() {}");
        let t = Instant::now();
        for _ in 0..1000 {
            let _ = h.get("rust", "fn a() {}");
        }
        println!("cache hit get: {:?}", t.elapsed() / 1000);
    }

    #[test]
    fn edits_queued_behind_a_running_job_are_skipped() {
        let h = hl(Duration::from_secs(5));
        let texts: Vec<String> = (0..8)
            .map(|i| {
                format!("fn main() {{\n    let a = 1;\n    let b = 2;\n    let c{i} = 3;\n}}\n")
            })
            .collect();
        for t in &texts {
            h.get("rust", t);
        }
        assert!(matches!(wait(&h, "rust", &texts[7]), CodeHl::Runs(_)));
        assert!(h.epoch() < 8, "epoch {}", h.epoch());
    }
}

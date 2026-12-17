use crate::html::{decode_entities, parse_tag};

type Open = (String, Vec<(String, String)>, Vec<Node>);

enum Node {
    Text(String),
    El {
        name: String,
        attrs: Vec<(String, String)>,
        kids: Vec<Node>,
    },
}

const MAX_DEPTH: usize = 256;
const TAG_SCAN: usize = 4096;

const VOID: &[&str] = &[
    "br", "hr", "img", "meta", "link", "input", "col", "wbr", "source", "area", "base",
];
const SKIP: &[&str] = &[
    "head", "script", "style", "title", "template", "noscript", "svg", "button", "select",
];
const BLOCK: &[&str] = &[
    "p",
    "div",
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
    "pre",
    "blockquote",
    "hr",
    "section",
    "article",
    "main",
    "header",
    "footer",
    "figure",
    "body",
    "html",
    "dl",
    "dt",
    "dd",
    "nav",
    "aside",
    "details",
    "summary",
    "figcaption",
    "address",
    "center",
];

fn fragment(html: &str) -> &str {
    if let (Some(a), Some(b)) = (
        html.find("<!--StartFragment-->"),
        html.find("<!--EndFragment-->"),
    ) {
        if a < b {
            return &html[a + "<!--StartFragment-->".len()..b];
        }
    }
    match html.find('<') {
        Some(i) if html.starts_with("Version:") => &html[i..],
        _ => html,
    }
}

fn closes(open: &str, new: &str) -> bool {
    match new {
        "li" => open == "li",
        "dt" | "dd" => matches!(open, "dt" | "dd"),
        "tr" => matches!(open, "tr" | "td" | "th"),
        "td" | "th" => matches!(open, "td" | "th"),
        "thead" | "tbody" | "tfoot" => {
            matches!(open, "thead" | "tbody" | "tfoot" | "tr" | "td" | "th")
        }
        _ => open == "p" && BLOCK.contains(&new),
    }
}

fn parse(html: &str) -> Vec<Node> {
    let mut stack: Vec<Open> = vec![(String::new(), Vec::new(), Vec::new())];
    let mut rest = html;
    let mut skip: Option<String> = None;
    let mut next_gt = html.find('>');
    fn close(stack: &mut Vec<Open>) {
        if stack.len() > 1 {
            if let Some((name, attrs, kids)) = stack.pop() {
                if let Some(top) = stack.last_mut() {
                    top.2.push(Node::El { name, attrs, kids });
                }
            }
        }
    }
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            if skip.is_none() {
                text(&mut stack, rest);
            }
            break;
        };
        if lt > 0 && skip.is_none() {
            text(&mut stack, &rest[..lt]);
        }
        rest = &rest[lt..];
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |e| &rest[e + 3..]);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map_or("", |e| &rest[e + 1..]);
            continue;
        }
        let at = html.len() - rest.len();
        if next_gt.is_some_and(|g| g < at) {
            next_gt = rest.find('>').map(|g| at + g);
        }
        let Some(gt) = next_gt.map(|g| g - at) else {
            if skip.is_none() {
                text(&mut stack, rest);
            }
            break;
        };
        let Some((tag, n)) = (gt < TAG_SCAN).then(|| parse_tag(&rest[..=gt])).flatten() else {
            if skip.is_none() {
                text(&mut stack, "<");
            }
            rest = &rest[1..];
            continue;
        };
        rest = &rest[n..];
        let name = tag.name.rsplit(':').next().unwrap_or("").to_string();
        if let Some(s) = &skip {
            if tag.closing && *s == name {
                skip = None;
            }
            continue;
        }
        if tag.name.contains(':') {
            continue;
        }
        if SKIP.contains(&name.as_str()) {
            if !tag.closing {
                skip = Some(name);
            }
            continue;
        }
        if tag.closing {
            if let Some(i) = stack.iter().rposition(|e| e.0 == name).filter(|&i| i > 0) {
                while stack.len() > i {
                    close(&mut stack);
                }
            }
            continue;
        }
        while stack.len() > 1
            && stack
                .last()
                .is_some_and(|e| closes(&e.0, &name) && !crosses(&stack, &name))
        {
            close(&mut stack);
        }
        if VOID.contains(&name.as_str()) {
            if let Some(top) = stack.last_mut() {
                top.2.push(Node::El {
                    name,
                    attrs: tag.attrs,
                    kids: Vec::new(),
                });
            }
        } else if stack.len() <= MAX_DEPTH {
            stack.push((name, tag.attrs, Vec::new()));
        }
    }
    while stack.len() > 1 {
        close(&mut stack);
    }
    stack.pop().map(|e| e.2).unwrap_or_default()
}

fn crosses(stack: &[Open], new: &str) -> bool {
    let scope: &[&str] = match new {
        "li" => &["ul", "ol"],
        "td" | "th" | "tr" | "thead" | "tbody" | "tfoot" => &["table"],
        "dt" | "dd" => &["dl"],
        _ => &[],
    };
    stack.last().is_some_and(|e| scope.contains(&e.0.as_str()))
}

fn text(stack: &mut [Open], s: &str) {
    if let Some(top) = stack.last_mut() {
        top.2
            .push(Node::Text(decode_entities(s).replace('\u{a0}', " ")));
    }
}

fn attr<'a>(attrs: &'a [(String, String)], k: &str) -> Option<&'a str> {
    attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str())
}

fn is_block(n: &Node) -> bool {
    matches!(n, Node::El { name, .. } if BLOCK.contains(&name.as_str()))
}

fn collapse(s: &str) -> String {
    if !s.is_empty() && s.trim().is_empty() {
        return " ".into();
    }
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            space = true;
        } else {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
    }
    if space && !out.is_empty() {
        out.push(' ');
    }
    if s.starts_with(char::is_whitespace) && !out.is_empty() {
        out.insert(0, ' ');
    }
    out
}

fn wrap(inner: String, mark: &str) -> String {
    let t = inner.trim();
    if t.is_empty() {
        return inner;
    }
    let lead = if inner.starts_with(' ') { " " } else { "" };
    let trail = if inner.ends_with(' ') { " " } else { "" };
    format!("{lead}{mark}{t}{mark}{trail}")
}

fn style_has(attrs: &[(String, String)], key: &str, vals: &[&str]) -> bool {
    attr(attrs, "style").is_some_and(|s| {
        s.split(';').any(|d| {
            d.split_once(':').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case(key)
                    && vals.contains(&v.trim().to_ascii_lowercase().as_str())
            })
        })
    })
}

fn inline(nodes: &[Node], out: &mut String) {
    for n in nodes {
        match n {
            Node::Text(t) => escape(&collapse(t), out),
            Node::El { name, attrs, kids } => {
                let inner = || {
                    let mut s = String::new();
                    inline(kids, &mut s);
                    s
                };
                if style_has(attrs, "mso-list", &["ignore"]) {
                    continue;
                }
                let bold_off = style_has(attrs, "font-weight", &["normal", "400"]);
                match name.as_str() {
                    "br" => out.push('\n'),
                    "img" => {
                        if let Some(src) =
                            attr(attrs, "src").filter(|s| !s.is_empty() && !s.starts_with("data:"))
                        {
                            let alt = attr(attrs, "alt").unwrap_or("");
                            out.push_str(&format!("![{alt}]({})", target(src)));
                        }
                    }
                    "b" | "strong" if !bold_off => out.push_str(&wrap(inner(), "**")),
                    "i" | "em" | "cite" => out.push_str(&wrap(inner(), "*")),
                    "s" | "del" | "strike" => out.push_str(&wrap(inner(), "~~")),
                    "code" | "kbd" | "samp" | "tt" => {
                        let mut s = String::new();
                        raw(kids, &mut s);
                        let s = s.replace('\n', " ");
                        let ticks = if s.contains('`') { "``" } else { "`" };
                        if !s.trim().is_empty() {
                            out.push_str(&format!("{ticks}{s}{ticks}"));
                        }
                    }
                    "a" => {
                        let t = inner();
                        match attr(attrs, "href").map(str::trim).filter(|h| {
                            !h.is_empty()
                                && !h.starts_with('#')
                                && !h
                                    .get(..11)
                                    .is_some_and(|p| p.eq_ignore_ascii_case("javascript:"))
                        }) {
                            Some(h) if !t.trim().is_empty() => {
                                let lead = if t.starts_with(' ') { " " } else { "" };
                                let trail = if t.ends_with(' ') { " " } else { "" };
                                out.push_str(&format!(
                                    "{lead}[{}]({}){trail}",
                                    t.trim(),
                                    target(h)
                                ));
                            }
                            _ => out.push_str(&t),
                        }
                    }
                    _ => {
                        let s = inner();
                        let bold = style_has(
                            attrs,
                            "font-weight",
                            &["bold", "bolder", "600", "700", "800", "900"],
                        );
                        let italic = style_has(attrs, "font-style", &["italic"]);
                        let s = if bold { wrap(s, "**") } else { s };
                        out.push_str(&if italic { wrap(s, "*") } else { s });
                    }
                }
            }
        }
    }
}

fn escape(s: &str, out: &mut String) {
    let mut prev = None;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let special = match c {
            '\\' | '*' | '`' | '[' | ']' | '<' | '$' | '~' => true,
            '_' => !(word(prev) && word(it.peek().copied())),
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
        prev = Some(c);
    }
}

fn escape_line_start(l: &str) -> String {
    let digits = l.len() - l.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let after = |i: usize| l[i..].chars().next();
    let marker = match l.chars().next() {
        Some('#') => {
            let hashes = l.len() - l.trim_start_matches('#').len();
            matches!(after(hashes), None | Some(' ' | '\t')).then_some(0)
        }
        Some('>') => Some(0),
        Some('-' | '+' | '=') => (matches!(after(1), None | Some(' '))
            || l.chars().all(|c| matches!(c, '-' | '=' | ' ')))
        .then_some(0),
        _ if digits > 0 && digits <= 9 => (matches!(after(digits), Some('.' | ')'))
            && matches!(l[digits + 1..].chars().next(), None | Some(' ')))
        .then_some(digits),
        _ => None,
    };
    match marker {
        Some(i) => format!("{}\\{}", &l[..i], &l[i..]),
        None => l.to_string(),
    }
}

fn target(url: &str) -> String {
    if url.contains([' ', '(', ')']) {
        format!("<{}>", url.replace(['<', '>'], ""))
    } else {
        url.to_string()
    }
}

fn raw(nodes: &[Node], out: &mut String) {
    for n in nodes {
        match n {
            Node::Text(t) => out.push_str(t),
            Node::El { name, kids, .. } if name == "br" => {
                out.push('\n');
                raw(kids, out);
            }
            Node::El { kids, .. } => raw(kids, out),
        }
    }
}

fn line(s: &str) -> String {
    s.split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(escape_line_start)
        .collect::<Vec<_>>()
        .join("\n")
}

fn blocks(nodes: &[Node], out: &mut Vec<String>) {
    let mut para = String::new();
    let flush = |para: &mut String, out: &mut Vec<String>| {
        let p = line(para);
        if !p.is_empty() {
            out.push(p);
        }
        para.clear();
    };
    let mut mso: (Vec<(usize, usize)>, usize) = (Vec::new(), usize::MAX);
    for n in nodes {
        if !is_block(n) {
            inline(std::slice::from_ref(n), &mut para);
            continue;
        }
        flush(&mut para, out);
        let Node::El { name, attrs, kids } = n else {
            continue;
        };
        if matches!(name.as_str(), "p" | "div")
            && let Some(level) = mso_level(attrs)
        {
            mso_item(level, kids, &mut mso, out);
            continue;
        }
        match name.as_str() {
            h if h.len() == 2 && h.starts_with('h') && h.as_bytes()[1].is_ascii_digit() => {
                let level = (h.as_bytes()[1] - b'0') as usize;
                let mut s = String::new();
                inline(kids, &mut s);
                let s = s.replace('\n', " ");
                if !s.trim().is_empty() {
                    out.push(format!("{} {}", "#".repeat(level.clamp(1, 6)), s.trim()));
                }
            }
            "hr" => out.push("---".into()),
            "pre" => {
                let mut s = String::new();
                raw(kids, &mut s);
                let lang = code_lang(attrs, kids);
                let fence = if s.contains("```") { "````" } else { "```" };
                out.push(format!("{fence}{lang}\n{}\n{fence}", s.trim_matches('\n')));
            }
            "ul" | "ol" => out.push(list(name == "ol", attrs, kids)),
            "blockquote" => {
                let mut inner = Vec::new();
                blocks(kids, &mut inner);
                let q = inner.join("\n\n");
                if !q.is_empty() {
                    out.push(
                        q.lines()
                            .map(|l| {
                                if l.is_empty() {
                                    ">".to_string()
                                } else {
                                    format!("> {l}")
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            }
            "table" => {
                if let Some(t) = table(kids) {
                    out.push(t);
                }
            }
            _ => blocks(kids, out),
        }
    }
    flush(&mut para, out);
}

fn mso_level(attrs: &[(String, String)]) -> Option<usize> {
    attr(attrs, "style")?.split(';').find_map(|d| {
        let (k, v) = d.split_once(':')?;
        k.trim().eq_ignore_ascii_case("mso-list").then_some(())?;
        v.split_whitespace()
            .find_map(|w| w.strip_prefix("level")?.parse::<usize>().ok())
            .map(|l| l.clamp(1, 9))
    })
}

fn ignored(nodes: &[Node], out: &mut String) {
    for n in nodes {
        if let Node::El { attrs, kids, .. } = n {
            if style_has(attrs, "mso-list", &["ignore"]) {
                raw(kids, out);
            } else {
                ignored(kids, out);
            }
        }
    }
}

fn mso_item(
    level: usize,
    kids: &[Node],
    (stack, at): &mut (Vec<(usize, usize)>, usize),
    out: &mut Vec<String>,
) {
    let cont = *at == out.len();
    if !cont {
        stack.clear();
    }
    let level = level.min(stack.len() + 1);
    stack.truncate(level);
    stack.resize(level, (0, 0));
    let mut mark = String::new();
    ignored(kids, &mut mark);
    let mark = mark.trim();
    let pad: usize = stack[..level - 1].iter().map(|s| s.1).sum();
    let top = &mut stack[level - 1];
    let ordered = mark.ends_with(['.', ')']);
    if ordered != (top.1 > 2) {
        top.0 = 0;
    }
    top.0 += 1;
    let marker = if ordered {
        format!("{}. ", top.0)
    } else {
        "- ".to_string()
    };
    top.1 = marker.len();
    let mut s = String::new();
    inline(kids, &mut s);
    let item = format!("{}{marker}{}", " ".repeat(pad), line(&s).replace('\n', " "));
    match out.last_mut().filter(|_| cont) {
        Some(last) => {
            last.push('\n');
            last.push_str(&item);
        }
        None => {
            out.push(item);
            *at = out.len();
        }
    }
}

const BULLETS: [(&str, usize); 3] = [("•●·‣⁃–", 0), ("◦○", 1), ("▪■▫□", 2)];

fn bullet(l: &str) -> Option<(usize, usize, &str)> {
    let body = l.trim_start_matches([' ', '\t']);
    let indent = l[..l.len() - body.len()]
        .chars()
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    let mut it = body.chars();
    let c = it.next()?;
    let rest = it.as_str();
    let word = match c {
        'o' => Some(1),
        '§' => Some(2),
        _ => None,
    };
    match rest.chars().next()? {
        '\t' => {}
        ' ' if word.is_none() => {}
        _ => return None,
    }
    let rank = word.or_else(|| BULLETS.iter().find(|b| b.0.contains(c)).map(|b| b.1))?;
    Some((indent, rank, rest.trim_start()))
}

pub fn plain_bullets(text: &str) -> Option<String> {
    let lines: Vec<_> = text.split('\n').map(|l| (l, bullet(l))).collect();
    let found: Vec<_> = lines.iter().filter_map(|l| l.1).collect();
    let loose = lines
        .iter()
        .any(|(l, b)| b.is_some() && l.trim_start().starts_with(['–', '·']));
    let all = lines
        .iter()
        .all(|(l, b)| b.is_some() || l.trim().is_empty());
    if found.len() < 2 || (loose && !all) {
        return None;
    }
    let first = found.first()?;
    let by_indent = found.iter().any(|b| b.0 != first.0);
    let key = |b: &(usize, usize, &str)| if by_indent { b.0 } else { b.1 };
    let mut keys: Vec<usize> = found.iter().map(key).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut prev: Option<usize> = None;
    let out: Vec<String> = lines
        .iter()
        .map(|(l, b)| match b {
            Some(b) => {
                let rank = keys.iter().position(|&k| k == key(b)).unwrap_or(0);
                let level = rank.min(prev.map_or(0, |p| p + 1));
                prev = Some(level);
                format!("{}- {}", "  ".repeat(level), b.2)
            }
            None => l.to_string(),
        })
        .collect();
    Some(out.join("\n"))
}

fn code_lang(attrs: &[(String, String)], kids: &[Node]) -> String {
    let class = |a: &[(String, String)]| {
        attr(a, "class").and_then(|c| {
            c.split_whitespace()
                .find_map(|w| {
                    w.strip_prefix("language-")
                        .or_else(|| w.strip_prefix("lang-"))
                })
                .map(str::to_string)
        })
    };
    class(attrs)
        .or_else(|| {
            kids.iter().find_map(|k| match k {
                Node::El { name, attrs, .. } if name == "code" => class(attrs),
                _ => None,
            })
        })
        .unwrap_or_default()
}

fn list(ordered: bool, attrs: &[(String, String)], kids: &[Node]) -> String {
    let mut n: usize = attr(attrs, "start")
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(1);
    let mut items: Vec<String> = Vec::new();
    for k in kids {
        let Node::El { name, kids, .. } = k else {
            continue;
        };
        if name != "li" {
            if let (true, Some(last)) = (matches!(name.as_str(), "ul" | "ol"), items.last_mut()) {
                let nested = list(name == "ol", &[], kids);
                last.push('\n');
                last.push_str(&indent(&nested, "  "));
            }
            continue;
        }
        let marker = if ordered {
            let m = format!("{n}. ");
            n += 1;
            m
        } else {
            "- ".to_string()
        };
        let mut inner = Vec::new();
        blocks(kids, &mut inner);
        let body = inner.join("\n");
        let pad = " ".repeat(marker.len());
        let body = indent(&body, &pad);
        items.push(format!("{marker}{}", body.trim_start()));
    }
    items.join("\n")
}

fn indent(s: &str, pad: &str) -> String {
    s.lines()
        .map(|l| {
            if l.is_empty() {
                String::new()
            } else {
                format!("{pad}{l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn table(kids: &[Node]) -> Option<String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    fn walk(nodes: &[Node], rows: &mut Vec<Vec<String>>, carry: &mut Vec<usize>) {
        for n in nodes {
            let Node::El { name, kids, .. } = n else {
                continue;
            };
            match name.as_str() {
                "tr" => {
                    let mut cells = Vec::new();
                    let fill = |cells: &mut Vec<String>, carry: &mut Vec<usize>| {
                        while carry.get(cells.len()).is_some_and(|&c| c > 0) {
                            carry[cells.len()] -= 1;
                            cells.push(String::new());
                        }
                    };
                    for c in kids {
                        let Node::El { name, attrs, kids } = c else {
                            continue;
                        };
                        if name != "td" && name != "th" {
                            continue;
                        }
                        fill(&mut cells, carry);
                        let span = |k: &str, max: usize| {
                            attr(attrs, k)
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .map_or(1, |v| v.clamp(1, max))
                        };
                        let (cols, down) = (span("colspan", 64), span("rowspan", 1000));
                        let mut parts = Vec::new();
                        blocks(kids, &mut parts);
                        let at = cells.len();
                        cells.push(
                            parts
                                .join("\n")
                                .lines()
                                .map(str::trim)
                                .filter(|l| !l.is_empty())
                                .collect::<Vec<_>>()
                                .join("<br>")
                                .replace('|', "\\|"),
                        );
                        cells.resize(at + cols, String::new());
                        if carry.len() < at + cols {
                            carry.resize(at + cols, 0);
                        }
                        for c in &mut carry[at..at + cols] {
                            *c = down - 1;
                        }
                    }
                    if !cells.is_empty() {
                        while carry[cells.len()..].iter().any(|&c| c > 0) {
                            let k = cells.len();
                            carry[k] = carry[k].saturating_sub(1);
                            cells.push(String::new());
                        }
                        rows.push(cells);
                    }
                }
                "table" => {}
                _ => walk(kids, rows, carry),
            }
        }
    }
    walk(kids, &mut rows, &mut Vec::new());
    let n = rows.iter().map(Vec::len).max()?;
    let row = |r: &[String]| {
        let mut s = String::from("|");
        for k in 0..n {
            s.push(' ');
            s.push_str(r.get(k).map_or("", String::as_str));
            s.push_str(" |");
        }
        s
    };
    let mut out = vec![row(&rows[0]), format!("|{}", " --- |".repeat(n))];
    out.extend(rows[1..].iter().map(|r| row(r)));
    Some(out.join("\n"))
}

const RICH: &[&str] = &[
    "table",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "a",
    "b",
    "strong",
    "i",
    "em",
    "blockquote",
    "img",
    "del",
    "s",
    "strike",
    "hr",
];

fn rich(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::El { name, attrs, kids } => {
            RICH.contains(&name.as_str())
                && !(name == "b" && style_has(attrs, "font-weight", &["normal", "400"]))
                || style_has(
                    attrs,
                    "font-weight",
                    &["bold", "bolder", "600", "700", "800", "900"],
                )
                || style_has(attrs, "font-style", &["italic"])
                || mso_level(attrs).is_some()
                || rich(kids)
        }
        Node::Text(_) => false,
    })
}

fn letters(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn html_matches_text(html: &str, plain: &str) -> bool {
    let mut seen = String::new();
    raw(&parse(fragment(html)), &mut seen);
    let (a, b) = (letters(&seen), letters(plain));
    !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
}

fn map_images(nodes: &mut [Node], f: &mut dyn FnMut(&str) -> Option<String>) {
    for n in nodes {
        if let Node::El { name, attrs, kids } = n {
            if name == "img"
                && let Some(src) = attrs.iter_mut().find(|a| a.0 == "src")
                && let Some(to) = f(&src.1)
            {
                src.1 = to;
            }
            map_images(kids, f);
        }
    }
}

pub fn html_to_markdown(html: &str) -> Option<String> {
    html_to_markdown_with(html, &mut |_| None)
}

pub fn html_to_markdown_with(
    html: &str,
    images: &mut dyn FnMut(&str) -> Option<String>,
) -> Option<String> {
    let mut nodes = parse(fragment(html));
    map_images(&mut nodes, images);
    if !rich(&nodes) {
        return None;
    }
    let mut out = Vec::new();
    blocks(&nodes, &mut out);
    let md = out.join("\n\n");
    (!md.trim().is_empty()).then_some(md)
}

pub fn html_file_to_markdown(html: &str) -> String {
    let mut out = Vec::new();
    blocks(&parse(html), &mut out);
    out.join("\n\n")
}

#[cfg(test)]
mod tests {
    fn md(html: &str) -> String {
        super::html_to_markdown(html).unwrap_or_default()
    }

    #[test]
    fn a_whole_file_converts_without_rich_tags() {
        let f = super::html_file_to_markdown;
        assert_eq!(f("<p>Hello</p><p>World</p>"), "Hello\n\nWorld");
        assert_eq!(f("<div>one</div><div>two</div>"), "one\n\ntwo");
        assert_eq!(
            f("<html><head><script>x()</script></head><body><pre>a < b\n  c</pre></body></html>"),
            "```\na < b\n  c\n```"
        );
        assert_eq!(f("<p>Version: 2</p>"), "Version: 2");
    }

    #[test]
    fn headings_paragraphs_and_inline_styles() {
        assert_eq!(
            md(
                "<h1>Title</h1><p>Some <b>bold</b>, <em>it</em> and <a href=\"https://x.org\">a link</a>.</p><h3>Sub</h3>"
            ),
            "# Title\n\nSome **bold**, *it* and [a link](https://x.org).\n\n### Sub"
        );
        assert_eq!(md("<p><b>plain</b> &amp; simple</p>"), "**plain** & simple");
        assert_eq!(md("<p><i>a</i><br>b</p>"), "*a*\nb");
        assert_eq!(
            md("<p><code>x = 1</code> and <s>gone</s></p>"),
            "`x = 1` and ~~gone~~"
        );
    }

    #[test]
    fn a_table_becomes_a_gfm_table() {
        let html = "<table><thead><tr><th>Name</th><th>Qty</th></tr></thead>\
                    <tbody><tr><td>apple</td><td>3</td></tr><tr><td>a|b</td><td><b>9</b></td></tr></tbody></table>";
        assert_eq!(
            md(html),
            "| Name | Qty |\n| --- | --- |\n| apple | 3 |\n| a\\|b | **9** |"
        );
        assert_eq!(
            md("<table><tr><td>a<td>b<tr><td>c</table>"),
            "| a | b |\n| --- | --- |\n| c |  |",
            "implied end tags"
        );
    }

    #[test]
    fn spanned_cells_keep_their_columns() {
        assert_eq!(
            md(
                "<table><tr><th colspan=\"2\">AB</th><th>C</th></tr><tr><td>1</td><td>2</td><td>3</td></tr></table>"
            ),
            "| AB |  | C |\n| --- | --- | --- |\n| 1 | 2 | 3 |"
        );
        assert_eq!(
            md(
                "<table><tr><th>A</th><th>B</th></tr><tr><td rowspan=\"2\">x</td><td>1</td></tr><tr><td>2</td></tr></table>"
            ),
            "| A | B |\n| --- | --- |\n| x | 1 |\n|  | 2 |"
        );
    }

    #[test]
    fn copied_text_that_looks_like_markdown_stays_text() {
        assert_eq!(
            md(
                "<p><b>Note</b>: a*b*c, _x_, `y`, [z](w), <span>&lt;tag&gt;</span>, $5 and back\\slash</p>"
            ),
            "**Note**: a\\*b\\*c, \\_x\\_, \\`y\\`, \\[z\\](w), \\<tag>, \\$5 and back\\\\slash"
        );
        assert_eq!(
            md(
                "<p><b>x</b></p><p># not a heading</p><p>1. not a list</p><p>- nor this</p><p>&gt; quote</p>"
            ),
            "**x**\n\n\\# not a heading\n\n1\\. not a list\n\n\\- nor this\n\n\\> quote"
        );
        assert_eq!(md("<p><b>snake_case</b> stays</p>"), "**snake_case** stays");
        assert_eq!(
            md("<p><b>x</b></p><p>#project and ## two</p><p>##</p>"),
            "**x**\n\n#project and ## two\n\n\\##"
        );
    }

    #[test]
    fn lists_nest_and_number() {
        assert_eq!(
            md(
                "<ul><li>one</li><li>two<ul><li>inner</li></ul></li></ul><ol start=\"3\"><li>c<li>d</ol>"
            ),
            "- one\n- two\n  - inner\n\n3. c\n4. d"
        );
    }

    #[test]
    fn office_and_browser_clipboard_wrappers_are_ignored() {
        let win = "Version:0.9\r\nStartHTML:0000000105\r\nEndHTML:0000000199\r\n<html><body>\
                   <!--StartFragment--><h2>Hi</h2><!--EndFragment--></body></html>";
        assert_eq!(md(win), "## Hi");
        let word = "<html xmlns:o=\"urn\"><head><style>p {color:red}</style></head><body>\
                    <p class=MsoNormal><b>Text</b><o:p></o:p></p><!--[if gte mso 9]><x/><![endif]--></body></html>";
        assert_eq!(md(word), "**Text**");
        let gdocs = "<meta charset=\"utf-8\"><b style=\"font-weight:normal;\" id=\"docs-internal-guid-1\">\
                     <p><span style=\"font-weight:700\">Bold</span><span> rest</span></p></b>";
        assert_eq!(md(gdocs), "**Bold** rest");
    }

    #[test]
    fn html_without_structure_is_left_to_the_plain_text() {
        let vscode = "<div style=\"white-space: pre;\"><div><span style=\"color: #569cd6;\">fn</span><span> main() {}</span></div><div><span>    x</span></div></div>";
        assert_eq!(super::html_to_markdown(vscode), None);
        assert_eq!(super::html_to_markdown("<p>just text</p><br>"), None);
        assert_eq!(super::html_to_markdown("<pre>code\n  indented</pre>"), None);
    }

    #[test]
    fn code_blocks_quotes_and_rules() {
        assert_eq!(
            md(
                "<h4>Code</h4><pre><code class=\"language-rust\">fn main() {\n    let a = 1 &lt; 2;\n}</code></pre>"
            ),
            "#### Code\n\n```rust\nfn main() {\n    let a = 1 < 2;\n}\n```"
        );
        assert_eq!(
            md("<blockquote><p>q</p><p>r</p></blockquote><hr>"),
            "> q\n>\n> r\n\n---"
        );
    }

    #[test]
    fn deep_nesting_and_broken_tags_stay_bounded() {
        for html in [
            "<b>".repeat(100_000),
            "<div>".repeat(100_000),
            "<a x".repeat(100_000),
            format!("{}>", "<a x".repeat(20_000)),
        ] {
            let fast = (0..5).any(|_| {
                let t = std::time::Instant::now();
                let _ = super::html_to_markdown(&format!("<b>x</b>{html}"));
                let _ = super::html_matches_text(&html, "x");
                t.elapsed() < std::time::Duration::from_secs(2)
            });
            assert!(fast, "{:?} took over 2 s in every attempt", &html[..8]);
        }
    }

    #[test]
    fn link_targets_are_filtered_and_wrapped() {
        assert_eq!(
            md("<a href=\" JavaScript:alert(1)\">x</a> <b>y</b>"),
            "x **y**"
        );
        assert_eq!(
            md("<a href=\"https://x.org/a b(c)\">x</a> <img src=\"my pic.png\" alt=\"p\">"),
            "[x](<https://x.org/a b(c)>) ![p](<my pic.png>)"
        );
    }

    #[test]
    fn word_list_paragraphs_become_nested_lists() {
        let p = |lvl: u8, mark: &str, t: &str| {
            format!(
                "<p class=MsoListParagraphCxSpMiddle style='margin-left:36.0pt;mso-list:l0 level{lvl} lfo1'>\
                 <![if !supportLists]><span style='font-family:Symbol'><span style='mso-list:Ignore'>{mark}\
                 <span style='font:7.0pt \"Times New Roman\"'>&nbsp;&nbsp; </span></span></span><![endif]>{t}</p>"
            )
        };
        let html = format!(
            "<p class=MsoNormal>Intro</p>{}{}{}{}<p class=MsoNormal>After</p>",
            p(1, "·", "One"),
            p(2, "o", "Inner"),
            p(1, "·", "Two"),
            p(1, "1.", "<b>Num</b>"),
        );
        assert_eq!(
            md(&html),
            "Intro\n\n- One\n  - Inner\n- Two\n1. **Num**\n\nAfter"
        );
        let ol = format!("{}{}{}", p(1, "1.", "a"), p(2, "a)", "x"), p(1, "2.", "b"));
        assert_eq!(md(&ol), "1. a\n   1. x\n2. b");
    }

    #[test]
    fn plain_text_bullets_become_list_items() {
        use super::plain_bullets as pb;
        assert_eq!(
            pb("Intro\n• one\n• two\n◦ inner\n▪ deep\n• three").as_deref(),
            Some("Intro\n- one\n- two\n  - inner\n    - deep\n- three")
        );
        assert_eq!(
            pb("·\tWord one\no\tWord inner\n§\tWord deep").as_deref(),
            Some("- Word one\n  - Word inner\n    - Word deep")
        );
        assert_eq!(
            pb("– a\n    – b\n        – c\n– d").as_deref(),
            Some("- a\n  - b\n    - c\n- d")
        );
        assert_eq!(pb("▪ only\n▪ flat").as_deref(), Some("- only\n- flat"));
        assert_eq!(pb("no bullets\n- already markdown\nso – what"), None);
        assert_eq!(pb("•no space"), None);
        assert_eq!(pb("• single"), None);
        assert_eq!(pb("– Mark Twain"), None);
        assert_eq!(pb("– so what"), None);
        assert_eq!(pb("A fine quote.\n– Mark Twain\n– so what"), None);
        assert_eq!(pb("– a\n\n· b").as_deref(), Some("- a\n\n- b"));
    }

    #[test]
    fn word_numbered_headings_stay_headings() {
        let html = "<h1 style='mso-list:l0 level1 lfo1'><![if !supportLists]><span style='mso-list:Ignore'>1.\
                    <span>&nbsp;</span></span><![endif]>Intro</h1><p>Body</p>";
        assert_eq!(md(html), "# Intro\n\nBody");
    }

    #[test]
    fn image_sources_can_be_rewritten() {
        let html = "<p>See <img src=\"data:image/png;base64,AAAA\" alt=\"a\"> and \
                    <img src=\"https://x.org/r.png\"> and <img src=\"file:///tmp/c.png\"></p>";
        let out = super::html_to_markdown_with(html, &mut |src| {
            src.starts_with("data:")
                .then(|| "assets/Pasted image 1.png".to_string())
        });
        assert_eq!(
            out.as_deref(),
            Some(
                "See ![a](<assets/Pasted image 1.png>) and ![](https://x.org/r.png) and ![](file:///tmp/c.png)"
            )
        );
        assert_eq!(
            md("<p>x <img src=\"data:image/png;base64,AAAA\"></p>"),
            "x",
            "without a mapper data images are dropped"
        );
    }

    #[test]
    fn the_visible_text_must_match_the_plain_paste() {
        let html =
            "<h2>Title</h2><ul><li>one</li></ul><table><tr><td>a</td><td>b</td></tr></table>";
        assert!(super::html_matches_text(html, "Title\n\n• one\na\tb\n"));
        assert!(super::html_matches_text(html, "Title one a b"));
        assert!(!super::html_matches_text(html, "something copied later"));
        assert!(!super::html_matches_text("<b>x</b>", ""));
    }
}

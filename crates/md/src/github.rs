use crate::highlight::{HlSpan, Tok, highlight};
use std::ops::Range;

pub struct GithubHooks<'a> {
    pub math: &'a dyn Fn(&str) -> Option<String>,
    pub link: &'a dyn Fn(&str) -> Option<String>,
}

#[derive(Debug, Default)]
pub struct GithubEdits {
    pub edits: Vec<(Range<usize>, String)>,
    pub failed: Vec<String>,
}

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif"];

pub fn heading_anchor(h: &str) -> String {
    h.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

fn url(path: &str) -> String {
    path.replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('<', "%3C")
        .replace('>', "%3E")
        .replace('(', "%28")
        .replace(')', "%29")
}

fn wiki(inner: &str, embed: bool, h: &GithubHooks) -> String {
    let split = inner.split_once("\\|").or_else(|| inner.split_once('|'));
    let (target, alias) = match split {
        Some((t, a)) => (t.trim(), Some(a.trim())),
        None => (inner.trim(), None),
    };
    let (file, heading) = match target.split_once('#') {
        Some((f, hd)) => (f.trim(), Some(hd.trim()).filter(|h| !h.starts_with('^'))),
        None => (target, None),
    };
    let ext = std::path::Path::new(file)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let image = ext.as_deref().is_some_and(|e| IMAGE_EXTS.contains(&e));
    let path = if file.is_empty() {
        String::new()
    } else {
        (h.link)(file).unwrap_or_else(|| {
            if ext.is_some() {
                file.to_string()
            } else {
                format!("{file}.md")
            }
        })
    };
    let anchor = heading
        .map(|hd| format!("#{}", heading_anchor(hd)))
        .unwrap_or_default();
    let dest = format!("{}{anchor}", url(&path));
    if embed && image {
        let alt = alias.filter(|a| !a.chars().all(|c| c.is_ascii_digit() || c == 'x'));
        return format!("![{}]({dest})", alt.unwrap_or(""));
    }
    let text = alias
        .map(str::to_string)
        .or_else(|| heading.filter(|_| file.is_empty()).map(str::to_string))
        .unwrap_or_else(|| match heading {
            Some(hd) => format!("{file} > {hd}"),
            None => file.to_string(),
        });
    format!("[{}]({dest})", text.replace('[', "\\[").replace(']', "\\]"))
}

fn math(span: &str, h: &GithubHooks, failed: &mut Vec<String>) -> Option<String> {
    let block = span.starts_with("$$");
    let d = if block { "$$" } else { "$" };
    let trail = &span[span.trim_end().len()..];
    let body = span.trim_end().strip_prefix(d)?.strip_suffix(d)?;
    match (h.math)(body.trim()) {
        Some(tex) if tex.trim() == body.trim() => None,
        Some(tex) => Some(if block {
            format!("$$\n{}\n$${trail}", tex.trim())
        } else {
            format!("${}${trail}", tex.trim())
        }),
        None => {
            failed.push(body.trim().to_string());
            None
        }
    }
}

pub fn github_edits(text: &str, h: &GithubHooks) -> GithubEdits {
    let mut spans: Vec<HlSpan> = Vec::new();
    highlight(text, &mut spans);
    let mut out = GithubEdits::default();
    for (k, s) in spans.iter().enumerate() {
        let src = &text[s.range.clone()];
        let edit = match s.tok {
            Tok::Math => math(src, h, &mut out.failed).map(|m| (s.range.clone(), m)),
            Tok::WikiLink => src
                .strip_prefix("[[")
                .and_then(|x| x.strip_suffix("]]"))
                .map(|inner| (s.range.clone(), wiki(inner, false, h))),
            Tok::Image => src
                .strip_prefix("![[")
                .and_then(|x| x.strip_suffix("]]"))
                .map(|inner| (s.range.clone(), wiki(inner, true, h))),
            Tok::Highlight => {
                let mark = |i: Option<usize>| {
                    i.and_then(|i| spans.get(i))
                        .filter(|m| m.tok == Tok::MarkupPunct && &text[m.range.clone()] == "==")
                        .map(|m| m.range.clone())
                };
                match (mark(k.checked_sub(1)), mark(Some(k + 1))) {
                    (Some(a), Some(b)) if a.end == s.range.start && b.start == s.range.end => {
                        Some((a.start..b.end, format!("<mark>{src}</mark>")))
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        out.edits.extend(edit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> (String, Vec<String>) {
        let h = GithubHooks {
            math: &|m| match m {
                "bad" => None,
                m if m.starts_with('\\') => Some(m.to_string()),
                m => Some(format!("\\{m}")),
            },
            link: &|t| (t == "Note").then(|| "sub/Note.md".to_string()),
        };
        let e = github_edits(text, &h);
        let mut s = text.to_string();
        for (r, t) in e.edits.iter().rev() {
            s.replace_range(r.clone(), t);
        }
        (s, e.failed)
    }

    #[test]
    fn wiki_links_and_embeds_become_markdown_links() {
        assert_eq!(
            run("See [[Note]], [[Note|the note]], [[Note#My Part]] and [[Gone]].").0,
            "See [Note](sub/Note.md), [the note](sub/Note.md), [Note > My Part](sub/Note.md#my-part) and [Gone](Gone.md)."
        );
        assert_eq!(
            run("![[my pic.png]] ![[a.png|300]] ![[Note]] [[#Top]]").0,
            "![](my%20pic.png) ![](a.png) [Note](sub/Note.md) [Top](#top)"
        );
        assert_eq!(
            run("| [[Note\\|alias]] | [[Note#^b1]] | [[a <b>]] |").0,
            "| [alias](sub/Note.md) | [Note](sub/Note.md) | [a <b>](a%20%3Cb%3E.md) |"
        );
        assert_eq!(url("C#/a (1).md"), "C%23/a%20%281%29.md");
    }

    #[test]
    fn math_is_converted_and_unconvertible_formulas_are_listed() {
        let (s, failed) = run("A $alpha$ b $\\beta$ c $bad$.\n\n$$\nsum\n$$\n");
        assert_eq!(s, "A $\\alpha$ b $\\beta$ c $bad$.\n\n$$\n\\sum\n$$\n");
        assert_eq!(failed, ["bad"]);
    }

    #[test]
    fn highlights_become_mark_tags_and_code_is_left_alone() {
        assert_eq!(
            run("==hi== and `==no== [[Note]] $x$`\n\n```\n[[Note]]\n```\n> [!note]\n> kept\n").0,
            "<mark>hi</mark> and `==no== [[Note]] $x$`\n\n```\n[[Note]]\n```\n> [!note]\n> kept\n"
        );
    }

    #[test]
    fn d2_blocks_stay_code() {
        let t = "```d2\nx: \"$a$ [[Note]] ==x==\" -> y\n```\n";
        assert_eq!(run(t).0, t);
    }
}

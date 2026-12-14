use iron_sheets_md::*;

const URL: &str = "https://wikimedia.org/api/rest_v1/media/math/render/svg/47136aad860d145f75f3eed3022df827cee94d7a";

fn cases() -> Vec<String> {
    vec![
        format!("| ![]({URL}) |"),
        format!("|![]({URL})|"),
        format!("| a | b |\n|---|---|\n| ![]({URL}) | x |\n"),
        format!("| h |\n|---|\n| ![]({URL}) |\n"),
        format!("text\n\n| ![]({URL}) |\n"),
    ]
}

#[test]
fn pipe_wrapped_image_never_panics_while_typing() {
    for full in cases() {
        let mut inc = IncrementalHighlighter::new();
        let mut out = Vec::new();
        for (i, _) in full.char_indices().chain([(full.len(), ' ')]) {
            let t = &full[..i];
            let _ = parse(t);
            highlight(t, &mut out);
            inc.update(t);
            let _ = live::scan(&inc);
            let _ = live::blocks(&inc);
            if let Some(tb) = table::parse(t, 0..t.len()) {
                for at in 0..=t.len() {
                    let _ = table::cell_at(&tb, at);
                }
            }
            inc.for_each_line(|r, toks| {
                let mut m = Vec::new();
                live::marks(&t[r], toks, &mut m);
            });
        }
    }
}

#[test]
fn wikipedia_math_table_html_converts() {
    let img = format!(
        r#"<img src="{URL}" class="mwe-math-fallback-image-inline" aria-hidden="true" style="vertical-align: -0.338ex; width:1.33ex; height:2.176ex;" alt="{{\displaystyle x}}">"#
    );
    let math = r#"<span class="mwe-math-element"><span class="mwe-math-mathml-inline mwe-math-mathml-a11y" style="display: none;"><math xmlns="http://www.w3.org/1998/Math/MathML" alttext="{\displaystyle x}"><semantics><mrow class="MJX-TeXAtom-ORD"><mstyle displaystyle="true" scriptlevel="0"><mi>x</mi></mstyle></mrow><annotation encoding="application/x-tex">{\displaystyle x}</annotation></semantics></math></span>"#;
    for html in [
        format!("<table><tr><td>{img}</td></tr></table>"),
        format!(
            "<table><tr><th>a</th><th>b</th></tr><tr><td>{math}{img}</span></td><td>x</td></tr></table>"
        ),
        format!("<p>|{img}|</p>"),
        format!("<table><tbody><tr><td>{img}</td><td>|</td></tr></tbody></table>"),
    ] {
        let md = html_to_markdown(&html);
        eprintln!("{md:?}");
        if let Some(md) = md {
            let _ = parse(&md);
            let mut inc = IncrementalHighlighter::new();
            inc.update(&md);
            let _ = live::scan(&inc);
        }
    }
}

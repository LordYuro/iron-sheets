use crate::common::*;
use iron_sheets_md::*;

fn texts(d: &Document) -> Vec<String> {
    d.blocks
        .iter()
        .map(|b| inlines_of(b).map_or_else(String::new, |i| i.text.clone()))
        .collect()
}

fn details(b: &Block) -> Option<(Option<&str>, Option<bool>, bool)> {
    b.containers.iter().find_map(|c| match &c.kind {
        ContainerKind::Alert {
            kind: AlertKind::Details,
            title,
            folded,
        } => Some((title.as_deref(), *folded, c.first)),
        _ => None,
    })
}

#[test]
fn details_fold_their_content_under_the_summary() {
    let d = parse_checked(
        "<details>\n<summary>Click *me*</summary>\n\nhidden **one**\n\n- item\n\n</details>\n\nafter\n",
    );
    assert_eq!(texts(&d), ["hidden one", "item", "after"], "{d:#?}");
    assert_eq!(
        details(&d.blocks[0]),
        Some((Some("Click *me*"), Some(true), true))
    );
    assert_eq!(details(&d.blocks[1]).map(|x| x.2), Some(false));
    assert_eq!(details(&d.blocks[2]), None);
    let d = parse_checked("<details open><summary>S</summary>\nInner text\n</details>\n");
    assert_eq!(texts(&d), ["Inner text"]);
    assert_eq!(details(&d.blocks[0]), Some((Some("S"), Some(false), true)));
    let d = parse_checked("<details>\n<summary>S</summary>\n</details>\n\nnext\n");
    assert_eq!(texts(&d), ["", "next"], "an empty details keeps its title");
    assert_eq!(details(&d.blocks[0]), Some((Some("S"), Some(true), true)));
    assert_eq!(details(&d.blocks[1]), None);
    let d = parse_checked("- a\n\n  <details>\n\n  inside\n\n- b\n");
    assert_eq!(texts(&d), ["a", "inside", "b"]);
    assert!(details(&d.blocks[1]).is_some());
    assert_eq!(details(&d.blocks[2]), None, "a list item end closes it");
}

fn items(d: &Document) -> Vec<Vec<Option<u32>>> {
    d.blocks
        .iter()
        .map(|b| {
            b.containers
                .iter()
                .filter_map(|c| match c.kind {
                    ContainerKind::ListItem { ordered, .. } => Some(ordered),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

#[test]
fn html_lists_become_list_items() {
    let d = parse_checked("<ul>\n<li>one</li>\n<li>two <b>b</b></li>\n</ul>\n\nafter\n");
    assert_eq!(texts(&d), ["one", "two b", "after"]);
    assert_eq!(items(&d), [vec![None], vec![None], vec![]]);
    assert_eq!(d.blocks[1].spacing, Spacing::Tight);
    let d = parse_checked("<ol start=\"3\">\n<li>a\n<li>b\n<ul><li>x</li></ul>\n</li>\n</ol>\n");
    assert_eq!(texts(&d), ["a", "b", "x"]);
    assert_eq!(
        items(&d),
        [vec![Some(3)], vec![Some(4)], vec![Some(4), None]]
    );
    let d = parse_checked("<ul><li>a</li><li>b</li></ul>\n");
    assert_eq!(texts(&d), ["a", "b"]);
}

#[test]
fn html_tables_become_tables() {
    let d = parse_checked(
        "<table>\n<thead><tr><th>A</th><th align=\"right\">B</th></tr></thead>\n<tbody>\n<tr><td>1</td><td><i>2</i></td><td>3</td></tr>\n</tbody>\n</table>\n",
    );
    match &d.blocks[0].kind {
        BlockKind::Table {
            aligns,
            header,
            rows,
            ..
        } => {
            assert_eq!(aligns, &[Align::None, Align::Right, Align::None]);
            let t = |v: &[Inlines]| v.iter().map(|i| i.text.clone()).collect::<Vec<_>>();
            assert_eq!(t(header), ["A", "B", ""]);
            assert_eq!(t(&rows[0]), ["1", "2", "3"]);
        }
        k => panic!("{k:?}"),
    }
    assert_eq!(d.blocks[0].lines, 0..6);
    let d = parse_checked("<table><tr><td>x</td></tr>\n");
    assert!(
        matches!(d.blocks[0].kind, BlockKind::Html { .. }),
        "unclosed table keeps the fallback"
    );
}

#[test]
fn align_attributes_align_blocks() {
    let d = parse_checked(
        "<p align=\"center\">\n  <img src=\"logo.png\">\n</p>\n\n<h1 align=right>T</h1>\n\n<div align=\"center\">\n\n**md** inside\n\n</div>\n\nplain\n\n<center>c</center>\n",
    );
    let a: Vec<Align> = d.blocks.iter().map(|b| b.align).collect();
    assert_eq!(
        a,
        [
            Align::Center,
            Align::Right,
            Align::Center,
            Align::None,
            Align::Center
        ],
        "{d:#?}"
    );
    assert!(matches!(d.blocks[0].kind, BlockKind::Image { .. }));
    assert_ne!(
        d.blocks[2].hash,
        parse_checked("**md** inside\n").blocks[0].hash
    );
}

#[test]
fn inline_html_colour_small_abbr_and_q() {
    let d = parse_checked(
        "a <span style=\"color:red\">red <b>bold</b></span> <font color=\"#00f\">blue</font> <small>tiny</small> <abbr title=\"HyperText\">HTML</abbr> <q>quoted</q>\n",
    );
    let i = para(&d, 0);
    assert_eq!(i.text, "a red bold blue tiny HTML \u{201C}quoted\u{201D}");
    let col = |w: &str| {
        let at = i.text.find(w).expect(w) as u32;
        i.spans
            .iter()
            .find(|s| s.range.contains(&at))
            .expect("span")
    };
    assert_eq!(col("red").color, Some([255, 0, 0]));
    assert_eq!(col("bold").color, Some([255, 0, 0]));
    assert!(col("bold").style.contains(Style::BOLD));
    assert_eq!(col("blue").color, Some([0, 0, 255]));
    assert_eq!(col("a").color, None);
    assert!(col("tiny").style.contains(Style::SMALL));
    let l = col("HTML").link.expect("abbr link");
    assert_eq!(i.links[l as usize].target, LinkTarget::Abbr);
    assert_eq!(i.links[l as usize].title.as_deref(), Some("HyperText"));
    assert_eq!(col("quoted").link, None);
}

#[test]
fn html_state_stays_inside_its_markdown_container() {
    let d = parse_checked("- a\n\n  <div align=\"center\">\n\n  inside\n\n- b\n\nafter\n");
    let a: Vec<Align> = d.blocks.iter().map(|b| b.align).collect();
    assert_eq!(
        a,
        [Align::None, Align::Center, Align::None, Align::None],
        "{d:#?}"
    );
    let d = parse_checked(
        "<div align=\"center\">\n<details><summary>O</summary>\n\n- a\n\n  <details>\n\n  x\n\n- b\n\n</details>\n</div>\n\nend\n",
    );
    assert_eq!(texts(&d), ["a", "x", "b", "end"], "{d:#?}");
    assert_eq!(d.blocks[2].align, Align::Center);
    assert!(
        details(&d.blocks[2]).is_some(),
        "b stays in the outer details"
    );
    assert_eq!(details(&d.blocks[3]), None);
    assert_eq!(d.blocks[3].align, Align::None);
}

#[test]
fn a_close_inside_a_list_item_cannot_close_an_outer_details() {
    let d = parse_checked("<details>\n\n- a\n  </details>\n\nb\n\n</details>\n\nc\n");
    assert_eq!(texts(&d), ["a", "b", "c"], "{d:#?}");
    assert!(details(&d.blocks[1]).is_some(), "{d:#?}");
    assert_eq!(details(&d.blocks[2]), None);
}

#[test]
fn an_unclosed_details_at_the_end_shows_its_summary() {
    let d = parse_checked("text\n\n<details>\n<summary>S</summary>\n");
    assert_eq!(texts(&d), ["text", ""]);
    assert_eq!(details(&d.blocks[1]), Some((Some("S"), Some(true), true)));
}

#[test]
fn html_ordered_lists_size_numbers_by_their_last_item() {
    let mut t = String::from("<ol start=\"8\">\n");
    for i in 0..4 {
        t.push_str(&format!("<li>i{i}</li>\n"));
    }
    t.push_str("</ol>\n");
    let d = parse_checked(&t);
    let digits: Vec<u8> = d
        .blocks
        .iter()
        .map(|b| match b.containers[0].kind {
            ContainerKind::ListItem { digits, .. } => digits,
            _ => 0,
        })
        .collect();
    assert_eq!(digits, [2, 2, 2, 2]);
}

#[test]
fn a_huge_aligned_paragraph_keeps_its_alignment_in_every_chunk() {
    let mut t = String::from("<div align=\"center\">\n\n");
    for i in 0..3000 {
        t.push_str(&format!("line {i} with some words\n"));
    }
    t.push_str("\n</div>\n");
    let d = parse_checked(&t);
    assert!(d.blocks.len() > 1);
    assert!(d.blocks.iter().all(|b| b.align == Align::Center));
}

#[test]
fn html_items_on_one_line_are_not_chunks_of_one_paragraph() {
    let d = parse_checked("<ul><li>One</li><li>Two</li></ul>\n");
    assert_eq!(texts(&d), ["One", "Two"]);
    assert!(!d.blocks[1].continues_line_of(&d.blocks[0]));
}

#[test]
fn an_abbr_inside_a_link_keeps_the_link() {
    let d = parse_checked("<a href=\"https://x.org\">see <abbr title=\"t\">X</abbr></a>\n");
    let i = para(&d, 0);
    let at = i.text.find('X').expect("X") as u32;
    let s = i
        .spans
        .iter()
        .find(|s| s.range.contains(&at))
        .expect("span");
    let l = s.link.expect("link");
    assert_eq!(
        i.links[l as usize].target,
        LinkTarget::Url("https://x.org".into())
    );
}

#[test]
fn a_stray_abbr_close_keeps_the_enclosing_link() {
    let d = parse_checked("<a href=\"https://x.org\">see </abbr>X</a>\n");
    let i = para(&d, 0);
    let at = i.text.find('X').expect("X") as u32;
    let s = i
        .spans
        .iter()
        .find(|s| s.range.contains(&at))
        .expect("span");
    assert!(s.link.is_some());
}

#[test]
fn deeply_nested_unclosed_html_items_cost_linear_memory() {
    let n = 4000;
    let d = parse_checked(&"<ol><li>x".repeat(n));
    let chains: usize = d.blocks.iter().map(|b| b.containers.len()).sum();
    assert!(d.blocks.len() >= n, "{}", d.blocks.len());
    assert!(
        d.blocks.iter().all(|b| b.containers.len() <= 32),
        "{chains} containers for {n} items"
    );
    let d = parse_checked("<ul><li>a<ul><li>b</li></ul></li></ul>\n\nafter\n");
    assert_eq!(items(&d), [vec![None], vec![None, None], vec![]]);
}

fn table_of(b: &Block) -> (Vec<String>, Vec<Vec<String>>, Vec<CellSpan>) {
    let t = |v: &[Inlines]| v.iter().map(|i| i.text.clone()).collect::<Vec<_>>();
    match &b.kind {
        BlockKind::Table {
            header,
            rows,
            spans,
            ..
        } => (
            t(header),
            rows.iter().map(|r| t(r)).collect(),
            spans.clone(),
        ),
        k => panic!("{k:?}"),
    }
}

#[test]
fn html_tables_read_spans_caption_and_header_cells() {
    let d = parse_checked(
        "<table>\n<caption>Cap</caption>\n<tr><th colspan=\"2\">AB</th><th>C</th></tr>\n<tr><td rowspan=\"2\">x</td><td>1</td><td>2</td></tr>\n<tr><td>3</td><td>4</td></tr>\n</table>\n",
    );
    assert_eq!(texts(&d)[0], "Cap");
    assert_eq!(d.blocks[0].align, Align::Center);
    let (h, rows, spans) = table_of(&d.blocks[1]);
    assert_eq!(h, ["AB", "", "C"]);
    assert_eq!(rows, [vec!["x", "1", "2"], vec!["", "3", "4"]]);
    assert_eq!(
        spans,
        [
            CellSpan {
                row: 0,
                col: 0,
                rows: 1,
                cols: 2
            },
            CellSpan {
                row: 1,
                col: 0,
                rows: 2,
                cols: 1
            }
        ]
    );
    let d = parse_checked(
        "<table>\n<tr><td>a</td><td>b</td></tr>\n<tr><td>c</td><td>d</td></tr>\n</table>\n",
    );
    let (h, rows, _) = table_of(&d.blocks[0]);
    assert!(h.is_empty(), "a table of td rows has no header: {h:?}");
    assert_eq!(rows.len(), 2);
    let d = parse_checked(
        "<table>\n<tr><th>K</th><td>v</td></tr>\n<tr><th>L</th><td>w</td></tr>\n</table>\n",
    );
    let (h, rows, _) = table_of(&d.blocks[0]);
    assert!(h.is_empty());
    match &d.blocks[0].kind {
        BlockKind::Table { rows: r, .. } => {
            assert!(
                r[0][0].spans.iter().all(|s| s.style.contains(Style::BOLD)),
                "a row header cell is bold"
            );
            assert!(!r[0][1].spans.iter().any(|s| s.style.contains(Style::BOLD)));
        }
        _ => unreachable!(),
    }
    assert_eq!(rows[1], ["L", "w"]);
    let d = parse_checked(
        "<table><thead><tr><td>h</td></tr></thead><tbody><tr><td>b</td></tr></tbody></table>\n",
    );
    let (h, rows, _) = table_of(&d.blocks[0]);
    assert_eq!(
        (h, rows),
        (vec!["h".to_owned()], vec![vec!["b".to_owned()]])
    );
}

#[test]
fn html_items_on_one_line_carry_their_source_column() {
    let d = parse_checked("<ul><li>One</li><li>Two</li></ul>\n");
    assert_eq!((d.blocks[0].col, d.blocks[1].col), (0, 20));
    let d = parse_checked("- x\n\n  <ul><li>a</li><li>b</li></ul>\n");
    assert_eq!(d.blocks[2].col, 20, "{d:#?}");
}

#[test]
fn a_table_that_would_make_a_huge_grid_keeps_the_raw_html() {
    let row = format!("<tr>{}</tr>\n", "<td colspan=\"64\">x</td>".repeat(100));
    let d = parse_checked(&format!("<table>\n{}</table>\n", row.repeat(5)));
    assert!(
        matches!(d.blocks[0].kind, BlockKind::Html { .. }),
        "{:?}",
        d.blocks.first().map(|b| match &b.kind {
            BlockKind::Table { rows, .. } => rows.first().map_or(0, Vec::len),
            _ => 0,
        })
    );
    let d = parse_checked("<table><caption>Only</caption></table>\n");
    assert!(
        matches!(d.blocks[0].kind, BlockKind::Html { .. }),
        "a caption alone stays visible"
    );
}

#[test]
fn rowspans_are_clamped_to_the_rows_left_and_to_one_in_the_header() {
    let d = parse_checked(
        "<table><tr><td rowspan=\"1000\">x</td><td>1</td></tr><tr><td>2</td></tr></table>\n",
    );
    let (_, _, spans) = table_of(&d.blocks[0]);
    assert_eq!(
        spans,
        [CellSpan {
            row: 1,
            col: 0,
            rows: 2,
            cols: 1
        }]
    );
    let d = parse_checked(
        "<table><tr><th rowspan=\"3\">H</th><th>I</th></tr><tr><td>a</td></tr></table>\n",
    );
    let (h, _, spans) = table_of(&d.blocks[0]);
    assert_eq!(h, ["H", "I"]);
    assert!(spans.is_empty(), "{spans:?}");
}

#[test]
fn a_colspan_stops_before_a_column_covered_by_a_rowspan() {
    let d = parse_checked(
        "<table><tr><td>a</td><td rowspan=\"3\">b</td></tr><tr><td colspan=\"2\">c</td></tr><tr><td>d</td><td>e</td></tr></table>\n",
    );
    let (_, rows, spans) = table_of(&d.blocks[0]);
    assert_eq!(
        spans,
        [CellSpan {
            row: 1,
            col: 1,
            rows: 3,
            cols: 1
        }]
    );
    assert_eq!(rows[1][0], "c");
    assert!(rows[1][1].is_empty() && rows[2][1].is_empty(), "{rows:?}");
}

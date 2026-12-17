use super::mermaid::{DiagramText, Edge, Fail, Job, Label, Link, Rendered, fail};
use super::svgfonts::fonts;
use egui::ColorImage;
use resvg::tiny_skia::{Pixmap, Transform};
use std::sync::atomic::{AtomicIsize, AtomicU8, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PIXELS: f32 = 8.0 * 1024.0 * 1024.0;
const ZOOM_SIDE: f32 = crate::tiles::ZOOM_SIDE as f32;
const ZOOM_PIXELS: f32 = crate::tiles::ZOOM_PIXELS;
const MAX_LABELS: usize = 600;
const STACK: usize = 16 << 20;
const MAX_STUCK: isize = 2;
const MAX_BYTES: usize = 64 * 1024;
const MAX_LINES: usize = 2000;

static STUCK: AtomicIsize = AtomicIsize::new(0);
const RUNNING: u8 = 0;
const ENDED: u8 = 1;
const TIMED_OUT: u8 = 2;

fn usvg_options(fonts: Arc<resvg::usvg::fontdb::Database>) -> resvg::usvg::Options<'static> {
    let href = resvg::usvg::ImageHrefResolver {
        resolve_data: Box::new(|_, _, _| None),
        resolve_string: Box::new(|_, _| None),
    };
    resvg::usvg::Options {
        fontdb: fonts,
        image_href_resolver: href,
        ..Default::default()
    }
}

fn norm(s: &str) -> String {
    let s = s
        .replace("<br/>", " ")
        .replace("<br />", " ")
        .replace("<br>", " ");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn safe_url(u: &str) -> bool {
    let u = u.trim();
    match u.split_once(':') {
        Some((scheme, _))
            if scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
                && !scheme.is_empty() =>
        {
            matches!(
                scheme.to_ascii_lowercase().as_str(),
                "http" | "https" | "mailto"
            )
        }
        _ => !u.is_empty(),
    }
}

struct NodeBox {
    id: String,
    label: String,
    link: Option<Link>,
    rect: egui::Rect,
}

fn node_boxes(
    g: &mermaid_rs_renderer::ir::Graph,
    layout: &mermaid_rs_renderer::layout::Layout,
) -> Vec<NodeBox> {
    let mut v = Vec::new();
    for (id, node) in &g.nodes {
        let Some(n) = layout.nodes.get(id) else {
            continue;
        };
        let label = norm(&node.label);
        let link = if let Some(l) = g.node_links.get(id) {
            safe_url(&l.url).then(|| Link::Url(l.url.trim().to_string()))
        } else if g
            .node_classes
            .get(id)
            .is_some_and(|c| c.iter().any(|c| c == "internal-link"))
            && !label.is_empty()
        {
            Some(Link::Note(label.clone()))
        } else {
            None
        };
        v.push(NodeBox {
            id: id.clone(),
            label,
            link,
            rect: egui::Rect::from_min_size(egui::pos2(n.x, n.y), egui::vec2(n.width, n.height)),
        });
    }
    v
}

fn collect_labels(
    g: &resvg::usvg::Group,
    (nodes, anchors): (&[NodeBox], &[Option<egui::Pos2>]),
    out: &mut Vec<Label>,
) {
    for n in g.children() {
        match n {
            resvg::usvg::Node::Group(g) => collect_labels(g, (nodes, anchors), out),
            resvg::usvg::Node::Text(t) if out.len() < MAX_LABELS => {
                let lines: Vec<&str> = t
                    .chunks()
                    .iter()
                    .map(resvg::usvg::TextChunk::text)
                    .collect();
                let text = lines.join("\n");
                let size = t
                    .chunks()
                    .first()
                    .and_then(|c| c.spans().first())
                    .map_or(12.0, |s| s.font_size().get());
                let b = t.abs_bounding_box();
                if text.trim().is_empty() || !(b.width() > 0.0 && b.height() > 0.0) {
                    continue;
                }
                let rect = egui::Rect::from_min_size(
                    egui::pos2(b.x(), b.y()),
                    egui::vec2(b.width(), b.height()),
                );
                let inside = nodes
                    .iter()
                    .filter(|n| n.rect.expand(1.0).contains_rect(rect))
                    .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()));
                let node = inside.or_else(|| {
                    let t = norm(&text);
                    nodes
                        .iter()
                        .find(|n| n.label == t && n.rect.intersects(rect))
                });
                let edge = node.is_none().then(|| {
                    anchors
                        .iter()
                        .enumerate()
                        .filter_map(|(k, a)| Some((k, (*a)?.distance(rect.center()))))
                        .filter(|(_, d)| *d < rect.height().max(rect.width()))
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(k, _)| k)
                });
                out.push(Label {
                    rect,
                    text,
                    size,
                    link: node.and_then(|n| n.link.clone()),
                    shape: inside.filter(|n| n.link.is_some()).map(|n| n.rect),
                    node: node.map(|n| n.id.clone()),
                    edge: edge.flatten(),
                });
            }
            _ => {}
        }
    }
}

fn labels(
    tree: &resvg::usvg::Tree,
    nodes: &[NodeBox],
    anchors: &[Option<egui::Pos2>],
) -> Vec<Label> {
    let mut v = Vec::new();
    collect_labels(tree.root(), (nodes, anchors), &mut v);
    let row = |l: &Label| {
        (
            (l.rect.center().y / (l.size * 1.2).max(1.0)).round() as i64,
            l.rect.min.x,
        )
    };
    v.sort_by(|a, b| {
        let (ra, rb) = (row(a), row(b));
        ra.0.cmp(&rb.0).then(ra.1.total_cmp(&rb.1))
    });
    v
}

fn content_bounds(tree: &resvg::usvg::Tree) -> Option<resvg::usvg::Rect> {
    let (w, h) = (tree.size().width(), tree.size().height());
    let fills_canvas = |b: resvg::usvg::Rect| {
        b.x() <= 0.5 && b.y() <= 0.5 && b.right() >= w - 0.5 && b.bottom() >= h - 0.5
    };
    let mut it = tree
        .root()
        .children()
        .iter()
        .map(resvg::usvg::Node::abs_stroke_bounding_box)
        .filter(|b| !fills_canvas(*b));
    let first = it.next()?;
    Some(it.fold(first, |a, b| {
        resvg::usvg::Rect::from_ltrb(
            a.left().min(b.left()),
            a.top().min(b.top()),
            a.right().max(b.right()),
            a.bottom().max(b.bottom()),
        )
        .unwrap_or(a)
    }))
}

type Edges = (Vec<Edge>, Vec<Option<egui::Pos2>>);

fn edges(layout: &mermaid_rs_renderer::layout::Layout) -> Edges {
    layout
        .edges
        .iter()
        .filter(|e| e.points.len() >= 2)
        .map(|e| {
            (
                Edge {
                    from: e.from.clone(),
                    to: e.to.clone(),
                    points: e.points.iter().map(|&(x, y)| egui::pos2(x, y)).collect(),
                },
                e.label
                    .as_ref()
                    .and(e.label_anchor)
                    .map(|(x, y)| egui::pos2(x, y)),
            )
        })
        .unzip()
}

struct Deco<'a> {
    title: Option<&'a str>,
    theme: &'a mermaid_rs_renderer::Theme,
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn titled(
    svg: &str,
    tree: &resvg::usvg::Tree,
    title: &str,
    theme: &mermaid_rs_renderer::Theme,
) -> Option<String> {
    let b = content_bounds(tree)?;
    let size = theme.font_size * 1.25;
    let text = format!(
        "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"{}\" font-size=\"{size}\" font-weight=\"bold\" fill=\"{}\">{}</text>",
        b.x() + b.width() / 2.0,
        b.y() - size * 0.8,
        xml(&theme.font_family),
        xml(&theme.text_color),
        xml(title),
    );
    let end = svg.rfind("</svg>")?;
    Some(format!("{}{text}{}", &svg[..end], &svg[end..]))
}

fn hex_color(s: &str) -> Option<resvg::tiny_skia::Color> {
    let h = s.trim().strip_prefix('#')?;
    let v = |i: usize, n: usize| u8::from_str_radix(h.get(i..i + n)?, 16).ok();
    let (r, g, b) = match h.len() {
        3 | 4 => (v(0, 1)? * 17, v(1, 1)? * 17, v(2, 1)? * 17),
        6 | 8 => (v(0, 2)?, v(2, 2)?, v(4, 2)?),
        _ => return None,
    };
    Some(resvg::tiny_skia::Color::from_rgba8(r, g, b, 255))
}

fn rasterise(
    svg: &str,
    fonts: Arc<resvg::usvg::fontdb::Database>,
    (job, deco): (&Job, Option<Deco>),
    (nodes, (mut edges, anchors)): (&[NodeBox], Edges),
) -> Result<Rendered, String> {
    let opts = usvg_options(fonts);
    let mut tree = resvg::usvg::Tree::from_str(svg, &opts).map_err(|e| e.to_string())?;
    let pad_of = |b: resvg::usvg::Rect| b.x().min(b.y()).max(0.0);
    let pad = content_bounds(&tree).map(pad_of);
    if let Some(Deco {
        title: Some(t),
        theme,
    }) = &deco
        && let Some(svg) = titled(svg, &tree, t, theme)
    {
        tree = resvg::usvg::Tree::from_str(&svg, &opts).map_err(|e| e.to_string())?;
    }
    let (ox, oy, nw, nh) = match content_bounds(&tree) {
        Some(b) => {
            let pad = pad.unwrap_or_else(|| pad_of(b));
            (
                b.x() - pad,
                b.y() - pad,
                (b.width() + 2.0 * pad).max(1.0),
                (b.height() + 2.0 * pad).max(1.0),
            )
        }
        None => (
            0.0,
            0.0,
            tree.size().width().max(1.0),
            tree.size().height().max(1.0),
        ),
    };
    let scale = match job.px_w {
        Some(px) => (px / nw)
            .min(ZOOM_SIDE / nw)
            .min(ZOOM_SIDE / nh)
            .min((ZOOM_PIXELS / (nw * nh)).sqrt()),
        None => ((job.w_pts / nw).min(1.0) * job.ppp)
            .min(ZOOM_SIDE / nw)
            .min(ZOOM_SIDE / nh)
            .min((MAX_PIXELS / (nw * nh)).sqrt()),
    };
    let (pw, ph) = ((nw * scale).ceil() as u32, (nh * scale).ceil() as u32);
    let mut pm = Pixmap::new(pw.max(1), ph.max(1)).ok_or("diagram too large")?;
    if let Some(c) = deco.and_then(|d| hex_color(&d.theme.background)) {
        pm.fill(c);
    }
    resvg::render(
        &tree,
        Transform::from_translate(-ox, -oy).post_scale(scale, scale),
        &mut pm.as_mut(),
    );
    let image =
        ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data());
    let d = egui::vec2(-ox, -oy);
    let mut labels = labels(&tree, nodes, &anchors);
    for l in &mut labels {
        l.rect = l.rect.translate(d);
        l.shape = l.shape.map(|r| r.translate(d));
    }
    for e in &mut edges {
        e.points.iter_mut().for_each(|p| *p += d);
    }
    let text = Arc::new(DiagramText {
        size: [nw, nh],
        labels,
        edges,
    });
    Ok(Rendered {
        dims: [nw.ceil() as u32, nh.ceil() as u32],
        image,
        text,
    })
}

struct Front {
    title: Option<String>,
    config: Option<serde_json::Value>,
}

fn front_matter(src: &str) -> Front {
    let mut lines = src.lines().skip_while(|l| l.trim().is_empty());
    let mut yaml = String::new();
    let closed = lines.next().is_some_and(|l| l.trim() == "---")
        && lines.any(|l| {
            let end = l.trim() == "---";
            if !end {
                yaml.push_str(l);
                yaml.push('\n');
            }
            end
        });
    let v: serde_json::Value = if closed {
        serde_yaml::from_str(&yaml).unwrap_or_default()
    } else {
        serde_json::Value::Null
    };
    Front {
        title: v
            .get("title")
            .and_then(|t| t.as_str())
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string),
        config: v.get("config").cloned(),
    }
}

fn apply_config(
    c: &serde_json::Value,
    theme: &mut mermaid_rs_renderer::Theme,
    layout: &mut mermaid_rs_renderer::LayoutConfig,
) {
    if let Some(t) = c
        .get("theme")
        .and_then(|t| t.as_str())
        .and_then(mermaid_rs_renderer::Theme::from_name)
    {
        *theme = t;
    }
    if let Some(v) = c.get("themeVariables") {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
        for (k, f) in [
            ("primaryColor", &mut theme.primary_color),
            ("primaryTextColor", &mut theme.primary_text_color),
            ("primaryBorderColor", &mut theme.primary_border_color),
            ("lineColor", &mut theme.line_color),
            ("secondaryColor", &mut theme.secondary_color),
            ("tertiaryColor", &mut theme.tertiary_color),
            ("textColor", &mut theme.text_color),
            ("background", &mut theme.background),
            ("edgeLabelBackground", &mut theme.edge_label_background),
            ("clusterBkg", &mut theme.cluster_background),
            ("clusterBorder", &mut theme.cluster_border),
            ("fontFamily", &mut theme.font_family),
        ] {
            if let Some(x) = s(k) {
                *f = x;
            }
        }
        if let Some(px) = v.get("fontSize").and_then(|x| {
            x.as_f64()
                .or_else(|| x.as_str()?.trim_end_matches("px").parse().ok())
        }) {
            theme.font_size = (px as f32).clamp(6.0, 48.0);
        }
    }
    let f = c.get("flowchart");
    let num = |k: &str| f?.get(k)?.as_f64().map(|x| (x as f32).clamp(4.0, 400.0));
    if let Some(n) = num("nodeSpacing") {
        layout.node_spacing = n;
    }
    if let Some(n) = num("rankSpacing") {
        layout.rank_spacing = n;
    }
}

fn layout_graph(
    g: &mermaid_rs_renderer::ir::Graph,
    theme: &mermaid_rs_renderer::Theme,
    config: &mermaid_rs_renderer::LayoutConfig,
) -> mermaid_rs_renderer::layout::Layout {
    use mermaid_rs_renderer::ir::{DiagramKind, EdgeStyle};
    let dotted =
        g.kind == DiagramKind::Flowchart && g.edges.iter().any(|e| e.style == EdgeStyle::Dotted);
    if !dotted {
        let mut l = mermaid_rs_renderer::compute_layout(g, theme, config);
        tidy_edges(&mut l, g);
        return l;
    }
    let mut solid = g.clone();
    for e in &mut solid.edges {
        if e.style == EdgeStyle::Dotted {
            e.style = EdgeStyle::Solid;
        }
    }
    let mut l = mermaid_rs_renderer::compute_layout(&solid, theme, config);
    if l.edges.len() == g.edges.len() {
        for (le, ge) in l.edges.iter_mut().zip(&g.edges) {
            if ge.style == EdgeStyle::Dotted && le.from == ge.from && le.to == ge.to {
                le.style = EdgeStyle::Dotted;
            }
        }
    }
    tidy_edges(&mut l, g);
    l
}

fn tidy_edges(l: &mut mermaid_rs_renderer::layout::Layout, g: &mermaid_rs_renderer::ir::Graph) {
    use mermaid_rs_renderer::ir::{DiagramKind, Direction};
    if g.kind != DiagramKind::Flowchart {
        return;
    }
    let (vertical, sign) = match g.direction {
        Direction::TopDown => (true, 1.0),
        Direction::BottomTop => (true, -1.0),
        Direction::LeftRight => (false, 1.0),
        Direction::RightLeft => (false, -1.0),
    };
    let main = |p: (f32, f32)| if vertical { p.1 } else { p.0 };
    let at = |m: f32, c: f32| if vertical { (c, m) } else { (m, c) };
    for e in &mut l.edges {
        let (Some(a), Some(b)) = (l.nodes.get(&e.from), l.nodes.get(&e.to)) else {
            continue;
        };
        let span = |n: &mermaid_rs_renderer::layout::NodeLayout| {
            if vertical {
                (n.y, n.y + n.height, n.x + n.width / 2.0)
            } else {
                (n.x, n.x + n.width, n.y + n.height / 2.0)
            }
        };
        let ((a0, a1, ac), (b0, b1, bc)) = (span(a), span(b));
        let (from, to) = if sign > 0.0 { (a1, b0) } else { (a0, b1) };
        let back = e
            .points
            .windows(2)
            .any(|w| (main(w[1]) - main(w[0])) * sign < -1.0);
        if (to - from) * sign < 8.0 || !back {
            continue;
        }
        let mid = (from + to) / 2.0;
        e.points = if (ac - bc).abs() < 1.0 {
            vec![at(from, ac), at(to, ac)]
        } else {
            vec![at(from, ac), at(mid, ac), at(mid, bc), at(to, bc)]
        };
        if e.label_anchor.is_some() {
            e.label_anchor = Some(at(mid, (ac + bc) / 2.0));
        }
    }
}

fn render_now(job: &Job, fonts: Arc<resvg::usvg::fontdb::Database>) -> Result<Rendered, String> {
    let mut theme = if job.dark {
        mermaid_rs_renderer::Theme::dark()
    } else {
        mermaid_rs_renderer::Theme::modern()
    };
    let mut config = mermaid_rs_renderer::LayoutConfig::default();
    let front = front_matter(&job.source);
    let parsed =
        mermaid_rs_renderer::parse_mermaid_strict(&job.source).map_err(|e| e.to_string())?;
    for c in [&front.config, &parsed.init_config].into_iter().flatten() {
        apply_config(c, &mut theme, &mut config);
    }
    let layout = layout_graph(&parsed.graph, &theme, &config);
    let svg = mermaid_rs_renderer::render_svg(&layout, &theme, &config);
    let deco = Deco {
        title: front.title.as_deref(),
        theme: &theme,
    };
    rasterise(
        &svg,
        fonts,
        (job, Some(deco)),
        (&node_boxes(&parsed.graph, &layout), edges(&layout)),
    )
}

pub fn render(job: &Job) -> Result<Rendered, Fail> {
    if job.source.len() > MAX_BYTES || job.source.lines().count() > MAX_LINES {
        return Err(fail(format!(
            "source too large (limit {} kB, {MAX_LINES} lines)",
            MAX_BYTES / 1024
        )));
    }
    if let Some(r) = super::mermaid_cache::load(job) {
        return Ok(r);
    }
    let transient = |msg: &str| Fail {
        msg: msg.into(),
        transient: true,
    };
    let fonts = fonts();
    if STUCK.load(Ordering::SeqCst) >= MAX_STUCK {
        return Err(transient("too many diagrams still rendering"));
    }
    let (tx, rx) = mpsc::channel();
    let state = Arc::new(AtomicU8::new(RUNNING));
    let (owned, st) = (job.clone(), state.clone());
    let spawned = std::thread::Builder::new()
        .name("iron-sheets-mermaid".into())
        .stack_size(STACK)
        .spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                render_now(&owned, fonts)
            }))
            .unwrap_or_else(|_| Err("the renderer crashed".into()));
            let _ = tx.send(r);
            if st.swap(ENDED, Ordering::SeqCst) == TIMED_OUT {
                STUCK.fetch_sub(1, Ordering::SeqCst);
            }
        });
    if spawned.is_err() {
        return Err(transient("could not start the render thread"));
    }
    match rx.recv_timeout(TIMEOUT) {
        Ok(r) => {
            if let Ok(r) = &r {
                super::mermaid_cache::store(job, r);
            }
            r.map_err(fail)
        }
        Err(_) => {
            if state
                .compare_exchange(RUNNING, TIMED_OUT, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                STUCK.fetch_add(1, Ordering::SeqCst);
            }
            Err(fail("timed out"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(s: &str) -> Job {
        Job {
            source: s.into(),
            dark: true,
            w_pts: 600.0,
            ppp: 2.0,
            px_w: None,
        }
    }

    #[test]
    fn flowchart_renders_and_scales() {
        let r = render(&job("flowchart LR\n A-->B")).unwrap();
        assert!(r.dims[0] > 20 && r.image.resolution()[0] as u32 >= r.dims[0]);
    }

    #[test]
    fn wide_diagram_shrinks_to_column() {
        let mut j = job("flowchart LR\n A-->B-->C-->D-->E-->F-->G-->H-->I-->J");
        j.w_pts = 100.0;
        j.ppp = 1.0;
        let r = render(&j).unwrap();
        assert!(r.dims[0] > 100 && r.image.resolution()[0] <= 101);
    }

    #[test]
    fn text_is_extracted_in_reading_order_with_links() {
        let src = "flowchart TD\n  A[Start] --> B[Docs]\n  B --> C[My Note]\n  click B \"https://example.com\"\n  class C internal-link;\n";
        let t = render(&job(src)).unwrap().text;
        let texts: Vec<&str> = t.labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["Start", "Docs", "My Note"], "{texts:?}");
        assert!(t.labels[0].link.is_none());
        assert_eq!(
            t.labels[1].link,
            Some(Link::Url("https://example.com".into()))
        );
        assert_eq!(t.labels[2].link, Some(Link::Note("My Note".into())));
        let shape = t.labels[1].shape.expect("node shape");
        assert!(
            shape.contains_rect(t.labels[1].rect) && shape.width() > t.labels[1].rect.width() + 4.0,
            "{shape:?}"
        );
        assert!(t.labels[0].shape.is_none());
        assert!(
            t.labels
                .iter()
                .all(|l| l.rect.width() > 0.0 && l.rect.max.x <= t.size[0] + 1.0)
        );
    }

    #[test]
    fn edges_carry_their_ends_and_a_path_inside_the_diagram() {
        let src = "flowchart TD\n  A[Start] --> B[Docs]\n  B -->|yes| C[End]\n";
        let t = render(&job(src)).unwrap().text;
        let ends: Vec<_> = t
            .edges
            .iter()
            .map(|e| (e.from.as_str(), e.to.as_str()))
            .collect();
        assert_eq!(ends, [("A", "B"), ("B", "C")]);
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(t.size[0], t.size[1]));
        for e in &t.edges {
            assert!(
                e.points.iter().all(|p| area.expand(1.0).contains(*p)),
                "{e:?} in {area:?}"
            );
        }
        let at = |name: &str| {
            t.labels
                .iter()
                .find(|l| l.text == name)
                .unwrap()
                .rect
                .center()
        };
        let first = &t.edges[0].points;
        let (top, bottom) = (first[0], first[first.len() - 1]);
        assert!(
            top.distance(at("Start")) < bottom.distance(at("Start"))
                && bottom.distance(at("Docs")) < top.distance(at("Docs")),
            "A -> B runs from Start to Docs: {first:?}"
        );
    }

    #[test]
    fn labels_with_the_same_text_keep_their_own_node_and_link() {
        let src = "flowchart LR\n  A[Go] --> B[Go]\n  click A \"One.md\"\n  click B \"Two.md\"\n";
        let t = render(&job(src)).unwrap().text;
        let got: Vec<_> = t
            .labels
            .iter()
            .map(|l| (l.text.as_str(), l.node.as_deref(), l.link.clone()))
            .collect();
        assert_eq!(
            got,
            [
                ("Go", Some("A"), Some(Link::Url("One.md".into()))),
                ("Go", Some("B"), Some(Link::Url("Two.md".into())))
            ]
        );
        assert!(t.labels.iter().all(|l| l.shape.is_some()));
    }

    #[test]
    fn only_safe_link_targets_are_followed() {
        assert!(
            safe_url("https://a.b")
                && safe_url("mailto:a@b")
                && safe_url("Notes/Plan.md")
                && safe_url("#head")
        );
        assert!(
            !safe_url("javascript:alert(1)") && !safe_url("file:///etc/passwd") && !safe_url("")
        );
        let src = "flowchart TD\n  A[Evil]\n  click A \"javascript:alert(1)\"\n";
        assert!(
            render(&job(src))
                .unwrap()
                .text
                .labels
                .iter()
                .all(|l| l.link.is_none())
        );
    }

    #[test]
    fn zoomed_raster_is_sharper_and_capped() {
        let mut j = job("flowchart LR\n A-->B");
        let base = render(&j).unwrap();
        j.px_w = Some(base.image.resolution()[0] as f32 * 3.0);
        let z = render(&j).unwrap();
        assert!(z.image.resolution()[0] > base.image.resolution()[0] * 2 && z.dims == base.dims);
        j.px_w = Some(1e6);
        let big = render(&j).unwrap();
        let [w, h] = big.image.resolution();
        assert!(w as f32 <= ZOOM_SIDE && h as f32 <= ZOOM_SIDE);
        assert!(w * h <= ZOOM_PIXELS as usize + w + h, "{w}x{h}");
    }

    #[test]
    fn picture_is_centred_with_even_margins() {
        for src in [
            "flowchart TB\n    A-->B",
            "flowchart LR\n A-->B",
            "flowchart TD\n  A[Start] --> B[Docs]",
        ] {
            let img = render(&job(src)).unwrap().image;
            let [w, h] = img.resolution();
            let bg = img.pixels()[0];
            let used = |x: usize| (0..h).any(|y| img.pixels()[y * w + x] != bg);
            let left = (0..w).find(|&x| used(x)).unwrap();
            let right = w - 1 - (0..w).rev().find(|&x| used(x)).unwrap();
            let rows = |y: usize| (0..w).any(|x| img.pixels()[y * w + x] != bg);
            let top = (0..h).find(|&y| rows(y)).unwrap();
            let bottom = h - 1 - (0..h).rev().find(|&y| rows(y)).unwrap();
            assert!(
                left.abs_diff(right) <= 2 && top.abs_diff(bottom) <= 2,
                "{src:?}: l={left} r={right} t={top} b={bottom}"
            );
        }
    }

    #[test]
    fn tall_diagrams_stay_sharp_at_their_shown_size() {
        let chain: String = (0..30)
            .map(|i| format!("  N{i} --> N{}\n", i + 1))
            .collect();
        let r = render(&job(&format!("flowchart TD\n{chain}"))).unwrap();
        let [w, h] = r.image.resolution();
        assert!(
            r.dims[1] > 2048 / 2,
            "the test needs a tall diagram: {:?}",
            r.dims
        );
        assert!(
            h as f32 >= r.dims[1] as f32 * 2.0 * 0.99 && w as f32 >= r.dims[0] as f32 * 1.98,
            "{w}x{h} for {:?} at 2 px per point",
            r.dims
        );
    }

    #[test]
    fn front_matter_title_and_theme_are_honoured() {
        let src = "---\ntitle: Order flow\nconfig:\n  theme: forest\n---\nflowchart LR\n  A[Cart] --> B[Pay]\n";
        let r = render(&job(src)).unwrap();
        let title = r
            .text
            .labels
            .iter()
            .find(|l| l.text == "Order flow")
            .expect("title");
        let cart = r
            .text
            .labels
            .iter()
            .find(|l| l.text == "Cart")
            .expect("node");
        assert!(
            title.rect.max.y < cart.rect.min.y && title.rect.min.y > 1.0,
            "{title:?}"
        );
        let plain = render(&job("flowchart LR\n  A[Cart] --> B[Pay]\n")).unwrap();
        assert_ne!(
            r.image.pixels()[r.image.width() * 30 + 3],
            plain.image.pixels()[0],
            "forest is a light theme"
        );
        let f = front_matter("---\ntitle: x\n---\nflowchart LR\n");
        assert_eq!(f.title.as_deref(), Some("x"));
        assert!(front_matter("flowchart LR\n---\n").title.is_none());
        let odd = "---\ntitle: a <b> & \"c\"\nconfig:\n  themeVariables:\n    fontFamily: 'x\" onload=\"y'\n---\nflowchart LR\n  A --> B\n";
        let r = render(&job(odd)).expect("odd theme values still render");
        assert!(r.text.labels.iter().any(|l| l.text == "a <b> & \"c\""));
    }

    #[test]
    fn dotted_edges_rank_their_target_below_the_source() {
        let src = "flowchart TD\n  A[Top] --> B[Mid]\n  B --> C[Low]\n  C -.-> D[Side]\n";
        let t = render(&job(src)).unwrap().text;
        let y = |s: &str| t.labels.iter().find(|l| l.text == s).unwrap().rect.min.y;
        assert!(y("Side") > y("Low"), "Side {} Low {}", y("Side"), y("Low"));
    }

    #[test]
    fn forward_edges_never_run_backwards() {
        let src = "flowchart TD\n  A[Christmas] -->|Get money| B(Go shopping)\n  B --> C{Let me think}\n  C -->|One| D[Laptop]\n  C -->|Two| E[iPhone]\n  C -->|Three| F[fa:fa-car Car]\n  D --> G[Store]\n  E --> G\n  F --> G\n";
        let t = render(&job(src)).unwrap().text;
        for e in &t.edges {
            assert!(
                e.points.windows(2).all(|w| w[1].y >= w[0].y - 1.0),
                "{} -> {}: {:?}",
                e.from,
                e.to,
                e.points
            );
        }
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(!render(&job("not a diagram at all")).unwrap_err().transient);
    }

    #[test]
    fn oversized_source_is_refused() {
        let e = render(&job(&"A-->B\n".repeat(MAX_LINES + 1))).unwrap_err();
        assert!(e.msg.contains("too large") && !e.transient);
    }

    #[test]
    fn diagram_cannot_read_files() {
        let dir = std::env::temp_dir().join(format!("iron-sheets-mermaid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("p.png");
        Pixmap::new(4, 4).unwrap().save_png(&png).unwrap();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><image href="{}" width="4" height="4"/></svg>"#,
            png.display()
        );
        let default = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).unwrap();
        assert!(
            !default.root().children().is_empty(),
            "control: the default resolver loads the file"
        );
        assert!(
            resvg::usvg::Tree::from_str(&svg, &usvg_options(fonts()))
                .unwrap()
                .root()
                .children()
                .is_empty()
        );
        assert!(rasterise(&svg, fonts(), (&job(""), None), (&[], (vec![], vec![]))).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn label_boxes_lie_on_the_drawn_text() {
        for src in [
            "graph TD\n A-->B\n",
            "graph LR\n A-->B\n",
            "sequenceDiagram\n Alice->>Bob: Hi\n",
        ] {
            let mut j = job(src);
            j.ppp = 1.0;
            let r = render(&j).unwrap();
            let (sx, sy) = (
                r.image.resolution()[0] as f32 / r.text.size[0],
                r.image.resolution()[1] as f32 / r.text.size[1],
            );
            assert!(!r.text.labels.is_empty());
            for l in &r.text.labels {
                let (mut n, mut cx, mut cy) = (0.0, 0.0, 0.0);
                for y in (l.rect.min.y * sy) as usize
                    ..=((l.rect.max.y * sy) as usize).min(r.image.resolution()[1] - 1)
                {
                    for x in (l.rect.min.x * sx) as usize
                        ..=((l.rect.max.x * sx) as usize).min(r.image.resolution()[0] - 1)
                    {
                        let c = r.image.pixels()[y * r.image.resolution()[0] + x];
                        if c.r() > 180 && c.g() > 180 {
                            (n, cx, cy) = (n + 1.0, cx + x as f32, cy + y as f32);
                        }
                    }
                }
                assert!(n > 5.0, "{src:?}: no text pixels in {:?}", l.rect);
                let (dx, dy) = (
                    (cx / n / sx - l.rect.center().x).abs(),
                    (cy / n / sy - l.rect.center().y).abs(),
                );
                assert!(
                    dx < 5.0 && dy < 5.0,
                    "{src:?} {:?}: ink off the box by ({dx}, {dy})",
                    l.text
                );
            }
        }
    }

    #[test]
    fn a_missing_trailing_newline_changes_nothing() {
        let texts = |s: &str| {
            render(&job(s))
                .unwrap()
                .text
                .labels
                .iter()
                .map(|l| l.text.clone())
                .collect::<Vec<_>>()
        };
        for b in [
            "graph TD\n A[Start]-->B[End]",
            "flowchart LR\n A-->B\n B-->C[Done]",
        ] {
            assert_eq!(texts(b), texts(&format!("{b}\n")), "{b:?}");
        }
    }
}

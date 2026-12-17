use crate::common::*;
use egui::{Pos2, Rect};
use egui_kittest::Harness;
use iron_sheets::command::Command;
use iron_sheets_core::config::{ThemePref, ViewMode};
use std::path::PathBuf;
use std::time::Duration;

type H = Harness<'static, Slot>;

pub const SAMPLES: [(&str, &str); 8] = [
    (
        "flowchart-lr-arrows",
        "flowchart LR\n  A[Start] --> B[Next]\n  B -->|yes| C[Done]\n  B -- no --> D[Retry]\n  D -.-> A\n  C ==> E[(DB)]\n  E --o F((Circle))\n  F --x G{Decide}\n  G <--> H[End]\n  H -.->|dotted label| A\n",
    ),
    (
        "flowchart-td-arrows",
        "flowchart TD\n  A[Start] --> B{Is it?}\n  B -->|Yes| C[OK]\n  C --> D[Rethink]\n  D --> B\n  B -->|No| E[End]\n  C -.-> F[Side]\n  F ==> E\n",
    ),
    (
        "flowchart-td-big",
        "flowchart TD\n  A[Christmas] -->|Get money| B(Go shopping)\n  B --> C{Let me think}\n  C -->|One| D[Laptop]\n  C -->|Two| E[iPhone]\n  C -->|Three| F[Car]\n  D --> G[Store]\n  E --> G\n  F --> G\n  G --> H[Home]\n  H --> I[Unpack]\n  I --> J[Enjoy]\n  J --> K[Repeat]\n  K --> L[Plan]\n  L --> M[Save]\n  M --> N[Wait]\n  N -->|next year| A\n",
    ),
    (
        "flowchart-subgraphs",
        "flowchart TB\n  c1-->a2\n  subgraph one\n  a1-->a2\n  end\n  subgraph two\n  b1-->b2\n  end\n  subgraph three\n  c1-->c2\n  end\n  one --> two\n  three --> two\n  two --> c2\n",
    ),
    (
        "sequence",
        "sequenceDiagram\n  Alice->>John: Hello John, how are you?\n  John-->>Alice: Great!\n  Alice-)John: See you later!\n",
    ),
    (
        "class",
        "classDiagram\n  Animal <|-- Duck\n  Animal <|-- Fish\n  Animal : +int age\n  Animal: +isMammal()\n  class Duck{\n    +String beakColor\n    +swim()\n  }\n",
    ),
    (
        "state",
        "stateDiagram-v2\n  [*] --> Still\n  Still --> [*]\n  Still --> Moving\n  Moving --> Still\n  Moving --> Crash\n  Crash --> [*]\n",
    ),
    (
        "front-matter",
        "---\ntitle: Order flow\nconfig:\n  theme: forest\n---\nflowchart LR\n  A[Cart] --> B[Pay]\n",
    ),
];

fn open(src: &str, view: ViewMode, ppp: f32) -> (Fx, H, PathBuf) {
    let fx = Fx::new();
    let p = fx.notes().join("M.md");
    std::fs::write(&p, format!("# D\n\n```mermaid\n{src}```\n\nafter\n")).expect("write");
    let mut o = fx.opts(vec![fx.notes()]);
    o.config.theme = ThemePref::Dark;
    o.config.preview_show_caret = true;
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_pixels_per_point(ppp)
        .with_step_dt(0.05)
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, slot: &mut Slot| {
                if slot.app.is_none()
                    && let Some(o) = slot.opts.take()
                {
                    slot.app = Some(iron_sheets::App::new(ui.ctx(), o));
                }
                if let Some(a) = slot.app.as_mut() {
                    a.frame(ui);
                }
            },
            Slot {
                opts: Some(o),
                app: None,
                host: None,
            },
        );
    let st = &mut h.state_mut().app().state;
    st.commands.push(Command::OpenPath {
        path: p.clone(),
        new_tab: true,
        line: None,
    });
    st.commands.push(Command::SetViewMode(view));
    wait(&mut h, "diagram painted", |h| {
        hit(h, "diagram").is_some() && hit(h, "diagram-blank").is_none()
    });
    (fx, h, p)
}

fn prev(h: &mut H) -> &mut iron_sheets::preview::markdown::MarkdownPreview {
    &mut h.state_mut().app().state.ui.md_preview
}

fn hit(h: &mut H, label: &str) -> Option<Rect> {
    prev(h)
        .hits
        .iter()
        .find(|(_, l)| l == label)
        .map(|(r, _)| *r)
}

fn hits(h: &mut H, label: &str) -> Vec<Rect> {
    prev(h)
        .hits
        .iter()
        .filter(|(_, l)| l == label)
        .map(|(r, _)| *r)
        .collect()
}

fn wait(h: &mut H, what: &str, cond: impl Fn(&mut H) -> bool) {
    for _ in wait_frames() {
        h.step();
        if cond(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timeout: {what}");
}

fn put_caret(h: &mut H, p: &std::path::Path, needle: &str, nth: usize, into: usize) {
    let st = &mut h.state_mut().app().state;
    let text = st.docs.get(p).expect("doc").text.clone();
    let at = text
        .match_indices(needle)
        .nth(nth)
        .map(|(i, _)| i + into)
        .expect("needle");
    if let Some(t) = st.tabs.active_tab_mut() {
        t.pending_cursor = Some(at..at);
    }
}

#[test]
fn sample_diagrams_render_in_the_preview() {
    for (name, src) in SAMPLES {
        let (_fx, mut h, _) = open(src, ViewMode::Preview, 1.0);
        for _ in 0..10 {
            h.step();
        }
        shot(&mut h, &format!("r3-mermaid-{name}"));
    }
}

#[test]
fn the_caret_on_a_node_text_shows_in_that_node() {
    let src = "flowchart TD\n  A[Start here] --> B[Next step]\n  B --> C[Done]\n";
    let (_fx, mut h, p) = open(src, ViewMode::Split, 1.0);
    put_caret(&mut h, &p, "Next step", 0, 4);
    wait(&mut h, "preview caret", |h| {
        hit(h, "preview-caret").is_some()
    });
    let caret = hit(&mut h, "preview-caret").expect("caret");
    shot(&mut h, "r3-mermaid-caret-node");
    let texts = hits(&mut h, "diagram-text");
    assert!(
        texts.iter().any(|t| t.expand(2.0).contains(caret.center())),
        "the caret {caret:?} lies on a node text: {texts:?}"
    );
    assert!(caret.height() < 40.0, "a caret, not an outline: {caret:?}");
}

#[test]
fn the_caret_on_an_edge_label_shows_on_that_edges_label() {
    let src = "flowchart TD\n  A[Start] -->|yes| B[Mid]\n  B --> C[Other]\n  C -->|yes| D[End]\n";
    let (_fx, mut h, p) = open(src, ViewMode::Split, 1.0);
    wait(&mut h, "edges mapped", |h| {
        hit(h, "diagram-edge:4").is_some() && hit(h, "diagram-edge:6").is_some()
    });
    let mid = |h: &mut H, line: u32| -> Pos2 {
        hit(h, &format!("diagram-edge:{line}"))
            .expect("edge")
            .center()
    };
    for (nth, line, other) in [(1, 6, 4), (0, 4, 6)] {
        put_caret(&mut h, &p, "|yes|", nth, 2);
        let (near, far) = (mid(&mut h, line), mid(&mut h, other));
        wait(&mut h, "preview caret on the right label", |h| {
            hit(h, "preview-caret").is_some_and(|c| {
                c.center().distance(near) < c.center().distance(far) && c.height() < 40.0
            })
        });
    }
    for _ in 0..5 {
        h.step();
    }
    shot(&mut h, "r3-mermaid-caret-edge-label");
}

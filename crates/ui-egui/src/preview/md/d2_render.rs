use super::mermaid::Job;
use d2_rs_core::{CancellationToken, Size};
use d2_rs_language::compiler::{self, GraphMeasurer};
use d2_rs_layout::{EngineKind, LayoutDispatcher};
use d2_rs_text::measure::TrueTypeFont;
use std::sync::OnceLock;

const DARK_THEME: i64 = 200;
const PAD: f64 = 16.0;

pub fn faces() -> impl Iterator<Item = &'static [u8]> {
    use d2_rs_text::d2fonts::{FONT_STYLES, FontFamily, FontStyle, font_face};
    [FontFamily::SourceSansPro, FontFamily::SourceCodePro]
        .into_iter()
        .flat_map(|f| FONT_STYLES.map(|s| font_face(f.font(s))))
        .chain(
            [FontStyle::Regular, FontStyle::Bold].map(|s| font_face(FontFamily::HandDrawn.font(s))),
        )
}

struct Fonts {
    regular: TrueTypeFont,
    bold: TrueTypeFont,
    italic: TrueTypeFont,
    mono: TrueTypeFont,
    mono_bold: TrueTypeFont,
    mono_italic: TrueTypeFont,
}

fn fonts() -> Result<&'static Fonts, String> {
    use d2_rs_text::measure as m;
    static FONTS: OnceLock<Result<Fonts, String>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let f = |r: Result<TrueTypeFont, _>| r.map_err(|e: m::FontError| e.to_string());
            Ok(Fonts {
                regular: f(m::bundled_source_sans_pro_regular())?,
                bold: f(m::bundled_source_sans_pro_bold())?,
                italic: f(m::bundled_source_sans_pro_italic())?,
                mono: f(m::bundled_source_code_pro_regular())?,
                mono_bold: f(m::bundled_source_code_pro_bold())?,
                mono_italic: f(m::bundled_source_code_pro_italic())?,
            })
        })
        .as_ref()
        .map_err(Clone::clone)
}

struct Measurer(&'static Fonts);

impl Measurer {
    fn raw(&self, mono: bool, label: &str, size: u32, bold: bool, italic: bool) -> Size {
        let f = self.0;
        let (r, b, i) = if mono {
            (&f.mono, &f.mono_bold, &f.mono_italic)
        } else {
            (&f.regular, &f.bold, &f.italic)
        };
        let font = if bold {
            b
        } else if italic {
            i
        } else {
            r
        };
        let m = font.measure_with_fallback(label, f64::from(size), &f.mono);
        Size {
            width: m.width.ceil(),
            height: m.height.ceil(),
        }
    }

    fn padded(s: Size) -> Size {
        Size {
            width: (s.width + 45.0).max(40.0),
            height: (s.height + 45.0).max(24.0),
        }
    }
}

impl GraphMeasurer for Measurer {
    fn supports_shape_fitting(&self) -> bool {
        true
    }

    fn measure(&self, label: &str) -> Size {
        self.measure_styled_at_size(label, 16, false, false)
    }

    fn measure_label(&self, label: &str) -> Size {
        self.raw(false, label, 16, false, false)
    }

    fn measure_at_size(&self, label: &str, size: u32) -> Size {
        self.measure_styled_at_size(label, size, false, false)
    }

    fn measure_label_at_size(&self, label: &str, size: u32) -> Size {
        self.raw(false, label, size, false, false)
    }

    fn measure_styled_at_size(&self, label: &str, size: u32, bold: bool, italic: bool) -> Size {
        Self::padded(self.raw(false, label, size, bold, italic))
    }

    fn measure_mono_styled_at_size(
        &self,
        label: &str,
        size: u32,
        bold: bool,
        italic: bool,
    ) -> Size {
        Self::padded(self.raw(true, label, size, bold, italic))
    }

    fn measure_styled_label_at_size(
        &self,
        label: &str,
        size: u32,
        bold: bool,
        italic: bool,
    ) -> Size {
        self.raw(false, label, size, bold, italic)
    }

    fn measure_code_label_at_size(&self, label: &str, size: u32) -> Size {
        let f = self.0;
        let m = f
            .mono
            .measure_d2_code_label(label, f64::from(size), &f.mono);
        Size {
            width: m.width.ceil(),
            height: m.height,
        }
    }

    fn measure_mono_label_at_size(&self, label: &str, size: u32) -> Size {
        self.raw(true, label, size, false, false)
    }

    fn measure_mono_styled_label_at_size(
        &self,
        label: &str,
        size: u32,
        bold: bool,
        italic: bool,
    ) -> Size {
        self.raw(true, label, size, bold, italic)
    }
}

#[cfg(test)]
pub fn bold_width(label: &str) -> f32 {
    fonts().map_or(0.0, |f| {
        Measurer(f).raw(false, label, 16, true, false).width as f32
    })
}

fn engine(name: Option<&str>) -> Result<EngineKind, String> {
    name.map_or(Ok(EngineKind::Elk), |n| {
        n.parse().map_err(|e| format!("{e}"))
    })
}

pub fn svg(job: &Job, cancel: &CancellationToken) -> Result<String, String> {
    let parsed = d2_rs_language::parse("", job.source.as_bytes(), None);
    if let Some(e) = parsed.error {
        return Err(e.to_string());
    }
    let (compiler, root) = compiler::compile_ir(d2_rs_core::ast::Shared::new(parsed.map))
        .map_err(|e| e.to_string())?;
    if let Some(e) = compiler.errors.first() {
        return Err(e.to_string());
    }
    let config = compiler::extract_config_checked(&compiler, root)
        .map_err(|e| e.first().map(ToString::to_string).unwrap_or_default())?
        .unwrap_or_default();
    let theme = if job.dark {
        config
            .dark_theme_id
            .or(config.theme_id)
            .or(Some(DARK_THEME))
    } else {
        config.theme_id
    };
    let palette = theme.and_then(d2_rs_core::theme::palette);
    let rules = palette.map(|p| p.special_rules);
    let (mut graph, labels, styles) = compiler::lower_render_graph_with_measurer(
        &compiler,
        root,
        &Measurer(fonts()?),
        rules.is_some_and(|r| r.caps_lock),
        rules.is_some_and(|r| r.mono),
    )
    .map_err(|e| e.to_string())?;
    graph.target_theme_id = theme;
    let layout = LayoutDispatcher
        .layout_compiled_with_cancellation(
            &graph,
            engine(config.layout_engine.as_deref())?,
            &d2_rs_core::LayoutOptions::default(),
            Some(cancel),
        )
        .map_err(|e| e.to_string())?;
    let opts = d2_rs_render::RenderOptions {
        pad: PAD,
        theme_id: theme,
        ..Default::default()
    };
    let sketch = config.sketch.unwrap_or(false);
    let bytes = d2_rs_render::render_d2svg(&graph, &layout, &labels, &styles, &opts, sketch)?;
    let svg = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    Ok(rewrite_fonts(&svg, sketch))
}

fn face_css(face: &str, sketch: bool) -> Option<String> {
    let (family, style) = match face.strip_prefix("mono") {
        Some(s) => ("Source Code Pro", s.trim_start_matches('-')),
        None if sketch => ("Fuzzy Bubbles", face),
        None => ("Source Sans Pro", face),
    };
    let extra = match style {
        "" | "regular" => "",
        "bold" => ";font-weight:bold",
        "semibold" => ";font-weight:600",
        "italic" => ";font-style:italic",
        _ => return None,
    };
    Some(format!("\"{family}\"{extra}"))
}

pub fn rewrite_fonts(svg: &str, sketch: bool) -> String {
    const KEY: &str = "font-family:";
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(i) = rest.find(KEY) {
        let (head, tail) = rest.split_at(i + KEY.len());
        out.push_str(head);
        let v = tail.trim_start();
        let q = usize::from(v.starts_with('"'));
        let n = v[q..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(v.len() - q);
        let name = &v[q..q + n];
        let close = q + n + usize::from(q == 1 && v[q + n..].starts_with('"'));
        let css = name
            .rsplit_once("font-")
            .filter(|(pre, _)| pre.is_empty() || pre.ends_with('-'))
            .and_then(|(_, face)| face_css(face, sketch));
        match css {
            Some(css) => {
                out.push_str(&css);
                rest = &v[close..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn d2_font_names_become_the_bundled_families() {
        let src = ".d2-1 .text-bold{font-family:d2-1-font-bold}@font-face{font-family:d2-1-font-bold;src:url(x)}.d2-1 .text{font-family: \"d2-1-font-regular\";}.m{font-family:d2-1-font-mono-italic}.s{font-family:d2-1-font-semibold}.k{font-family:Arial}";
        assert_eq!(
            rewrite_fonts(src, false),
            ".d2-1 .text-bold{font-family:\"Source Sans Pro\";font-weight:bold}@font-face{font-family:\"Source Sans Pro\";font-weight:bold;src:url(x)}.d2-1 .text{font-family:\"Source Sans Pro\";}.m{font-family:\"Source Code Pro\";font-style:italic}.s{font-family:\"Source Sans Pro\";font-weight:600}.k{font-family:Arial}"
        );
        assert_eq!(
            rewrite_fonts(
                "{font-family:d2-1-font-italic}{font-family:d2-1-font-mono}",
                true
            ),
            "{font-family:\"Fuzzy Bubbles\";font-style:italic}{font-family:\"Source Code Pro\"}"
        );
        assert_eq!(rewrite_fonts("font-family:", false), "font-family:");
        assert_eq!(
            rewrite_fonts("a font-family:font-x b", false),
            "a font-family:font-x b"
        );
    }
}

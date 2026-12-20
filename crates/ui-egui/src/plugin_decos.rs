use egui::{Color32, Rect, Sense, Ui};
use iron_sheets_app_core::modules::DecoExtra;
use iron_sheets_app_core::plugins::SurfaceSnapshot;

pub fn c32([r, g, b, a]: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

pub struct SpanLook<'a> {
    pub font: &'a egui::FontId,
    pub text: Color32,
    pub bg: Color32,
}

pub fn paint_span(
    ui: &Ui,
    painter: &egui::Painter,
    span_rect: Rect,
    ex: &DecoExtra,
    look: &SpanLook,
    id: egui::Id,
    plugin_cmds: &mut Vec<(String, String)>,
) {
    if let Some(gc) = ex.glow_color {
        let rad = ex.glow_radius.clamp(1.0, 32.0);
        let base = c32(gc);
        for (frac, alpha) in [(1.0_f32, 0.08_f32), (0.66, 0.16), (0.33, 0.28)] {
            painter.rect_filled(
                span_rect.expand(rad * frac),
                4.0,
                base.gamma_multiply(alpha),
            );
        }
    }
    if let Some(bc) = ex.border_color {
        painter.rect_stroke(
            span_rect.expand(1.0),
            2.0,
            egui::Stroke::new(1.0, c32(bc)),
            egui::StrokeKind::Outside,
        );
    }
    if let Some(gr) = &ex.glyph_replace {
        painter.rect_filled(span_rect, 1.0, look.bg);
        painter.text(
            span_rect.center(),
            egui::Align2::CENTER_CENTER,
            gr,
            look.font.clone(),
            ex.fg.map_or(look.text, c32),
        );
    }
    for (before, tag_opt) in [(true, &ex.inline_before), (false, &ex.inline_after)] {
        let Some(tag) = tag_opt else {
            continue;
        };
        let font = egui::FontId::proportional((look.font.size * 0.8).max(9.0));
        let fg = tag
            .color
            .map_or_else(|| ui.visuals().strong_text_color(), c32);
        let bg = tag
            .bg
            .map_or_else(|| ui.visuals().widgets.inactive.bg_fill, c32);
        let galley = painter.layout_no_wrap(tag.text.clone(), font, fg);
        let pad = egui::vec2(4.0, 1.0);
        let pill_size = galley.size() + pad * 2.0;
        let pill_y = span_rect.center().y - pill_size.y * 0.5;
        let pill_x = if before {
            span_rect.left() - pill_size.x - 3.0
        } else {
            span_rect.right() + 3.0
        };
        let pill_rect = Rect::from_min_size(egui::pos2(pill_x, pill_y), pill_size);
        painter.rect_filled(pill_rect, 3.0, bg);
        painter.galley(pill_rect.min + pad, galley, fg);
        if let Some(cmd) = &tag.cmd {
            let resp = ui.interact(pill_rect, id.with(("deco_tag", before)), Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                plugin_cmds.push((cmd.clone(), String::new()));
            }
        }
    }
    if let Some(tip) = &ex.tooltip {
        ui.interact(span_rect, id.with("deco_tip"), Sense::hover())
            .on_hover_text(tip);
    }
}

pub fn editor_surface(live: bool) -> iron_sheets_app_core::plugins::Surface {
    use iron_sheets_app_core::plugins::Surface;
    if live { Surface::Live } else { Surface::Source }
}

fn surface_snapshot(s: &crate::editor::PluginEditorSnap) -> SurfaceSnapshot {
    SurfaceSnapshot {
        surface: s.surface,
        rect: s.editor_rect,
        caret_rect: s.caret_rect,
        scroll_offset: s.scroll_offset,
        viewport_h: s.viewport_h,
        content_h: s.content_h,
        visible_lines: s.visible_lines,
        visible_headings: s.visible_headings.clone(),
        visible_code_blocks: s.visible_code_blocks.clone(),
        visible_callouts: s.visible_callouts.clone(),
    }
}

pub fn surfaces_of<'a>(
    tab_id: u64,
    pass: u64,
    snaps: impl IntoIterator<Item = Option<&'a crate::editor::PluginEditorSnap>>,
) -> Vec<SurfaceSnapshot> {
    snaps
        .into_iter()
        .flatten()
        .filter(|s| s.tab_id == tab_id && s.pass + 1 >= pass)
        .map(surface_snapshot)
        .collect()
}

pub fn caret(state: &crate::state::AppState, pass: u64) -> Option<[f32; 4]> {
    [
        &state.ui.editor.plugin_snap,
        &state.ui.md_preview.plugin_snap,
    ]
    .into_iter()
    .flatten()
    .filter(|s| s.pass + 1 >= pass)
    .find_map(|s| s.caret_rect)
}

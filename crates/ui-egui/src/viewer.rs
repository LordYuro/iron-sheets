use crate::aux_window::{self, AuxSpec};
use crate::icons::Icon;
use egui::{Area, Color32, Context, Id, LayerId, Order, Pos2, Rect, Sense, Vec2, vec2};
use iron_sheets_app_core::command::Command;
use iron_sheets_app_core::i18n::tr;
use iron_sheets_core::config::AuxWindowGeom;
use parking_lot::Mutex;
use std::sync::Arc;

const MIN_ZOOM: f32 = 0.1;
const MAX_ZOOM: f32 = 64.0;
const MARGIN: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom: f32,
    pub pan: Vec2,
}

impl Default for View {
    fn default() -> Self {
        View {
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

impl View {
    pub fn restored(zoom: f32, pan: [f32; 2]) -> View {
        if !zoom.is_finite() {
            return View::default();
        }
        let pan = vec2(pan[0], pan[1]);
        View {
            zoom: zoom.clamp(MIN_ZOOM, MAX_ZOOM),
            pan: if pan.is_finite() { pan } else { Vec2::ZERO },
        }
    }

    pub fn rect(&self, area: Rect, size: Vec2, max_fit: f32) -> Rect {
        Rect::from_center_size(
            area.center() + self.pan,
            size * self.scale(area, size, max_fit),
        )
    }

    fn scale(&self, area: Rect, size: Vec2, max_fit: f32) -> f32 {
        let avail = (area.size() - Vec2::splat(2.0 * MARGIN)).max(Vec2::splat(1.0));
        (avail.x / size.x.max(1.0))
            .min(avail.y / size.y.max(1.0))
            .min(max_fit)
            * self.zoom
    }

    pub fn wheel(&mut self, at: Pos2, delta: Vec2, pinch: f32, area: Rect) {
        self.pan.x += delta.x;
        let f = pinch * (delta.y * 0.002).exp();
        if f != 1.0 {
            self.zoom_at(at, f, area);
        }
    }

    pub fn zoom_at(&mut self, at: Pos2, factor: f32, area: Rect) {
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM.min(self.zoom), MAX_ZOOM);
        let k = zoom / self.zoom;
        let centre = area.center() + self.pan;
        self.pan = at - (at - centre) * k - area.center();
        self.zoom = zoom;
    }
}

pub fn pan_zoom(
    ui: &egui::Ui,
    bg: &egui::Response,
    view: &mut View,
    area: Rect,
    pan: &dyn Fn(Pos2) -> bool,
) {
    let origin = ui.input(|i| i.pointer.press_origin());
    if bg.dragged() && origin.is_none_or(pan) {
        view.pan += bg.drag_delta();
    }
    if let Some(p) = bg.hover_pos() {
        let (pinch, wheel) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
        view.wheel(p, wheel, pinch, area);
    }
    if bg.double_clicked() && bg.interact_pointer_pos().is_none_or(pan) {
        *view = View::default();
    }
}

pub fn toolbar(ui: &egui::Ui, id: Id, area: Rect, gap: f32, view: &mut View) {
    const W: f32 = 28.0;
    let bar = Rect::from_min_size(
        Pos2::new(area.max.x - gap - (3.0 * W + 4.0 * 4.0), area.min.y + 8.0),
        vec2(3.0 * W + 16.0, 32.0),
    );
    ui.painter()
        .rect_filled(bar, 6.0, Color32::from_black_alpha(200));
    for (k, icon) in [Icon::ZoomOut, Icon::ZoomIn, Icon::Reset]
        .into_iter()
        .enumerate()
    {
        let r = Rect::from_min_size(
            bar.min + vec2(4.0 + k as f32 * (W + 4.0), 4.0),
            vec2(W, 24.0),
        );
        let name = [tr("Zoom out"), tr("Zoom in"), tr("Reset")][k];
        let rs = ui
            .interact(r, id.with(("zoom-btn", k)), Sense::click())
            .on_hover_text(name);
        crate::icons::name(&rs, name);
        ui.painter().rect_filled(
            r,
            4.0,
            Color32::from_white_alpha(if rs.hovered() { 60 } else { 28 }),
        );
        crate::icons::paint(ui.painter(), r, icon, Color32::WHITE);
        if rs.clicked() {
            match k {
                0 => view.zoom_at(area.center(), 0.8, area),
                1 => view.zoom_at(area.center(), 1.25, area),
                _ => *view = View::default(),
            }
        }
    }
}

pub fn show_with(
    ctx: &Context,
    id: Id,
    view: &mut View,
    size: Vec2,
    max_fit: f32,
    pan: &dyn Fn(Pos2) -> bool,
    paint: impl FnOnce(&mut egui::Ui, Rect, &egui::Response, &mut View),
) -> bool {
    let screen = ctx.content_rect();
    let mut close = false;
    let layer = LayerId::new(Order::Foreground, id);
    Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(screen);
            let bg = ui.allocate_rect(screen, Sense::click_and_drag());
            bg.request_focus();
            ui.painter()
                .rect_filled(screen, 0.0, Color32::from_black_alpha(225));
            pan_zoom(ui, &bg, view, screen, pan);
            let r = view.rect(screen, size, max_fit);
            paint(ui, r, &bg, view);
            toolbar(ui, id, screen, 56.0, view);
            let x = Rect::from_min_size(screen.right_top() + vec2(-48.0, 8.0), Vec2::splat(40.0));
            let xr = ui
                .interact(x, id.with("close"), Sense::click())
                .on_hover_text(tr("Close (Esc)"));
            crate::icons::name(&xr, tr("Close"));
            let col = if xr.hovered() {
                Color32::WHITE
            } else {
                Color32::from_gray(190)
            };
            crate::icons::paint(ui.painter(), x, Icon::Close, col);
            let outside = bg.clicked() && bg.interact_pointer_pos().is_some_and(|p| !r.contains(p));
            close = xr.clicked()
                || outside
                || (ui
                    .ctx()
                    .memory(|m| m.areas().top_layer_id(Order::Foreground))
                    == Some(layer)
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)));
        });
    close
}

pub fn body(
    ui: &mut egui::Ui,
    view: &mut View,
    size: Vec2,
    max_fit: f32,
    pan: &dyn Fn(Pos2) -> bool,
    paint: impl FnOnce(&mut egui::Ui, Rect, &egui::Response),
) {
    let area = ui.available_rect_before_wrap();
    let bg = ui.allocate_rect(area, Sense::click_and_drag());
    pan_zoom(ui, &bg, view, area, pan);
    let r = view.rect(area, size, max_fit);
    ui.set_clip_rect(area);
    paint(ui, r, &bg);
    toolbar(ui, bg.id, area, 8.0, view);
}

pub struct Win<T> {
    pub item: T,
    cmds: Vec<Command>,
    geom: AuxWindowGeom,
    focus: bool,
    placed: Option<aux_window::Placed>,
    closed: bool,
    sig: u64,
}

pub type Shared<T> = Arc<Mutex<Win<T>>>;

pub fn shared<T>(item: T) -> Shared<T> {
    Arc::new(Mutex::new(Win {
        item,
        cmds: Vec::new(),
        geom: AuxWindowGeom::default(),
        focus: true,
        placed: None,
        closed: false,
        sig: 0,
    }))
}

pub fn show_deferred<T: Send + 'static>(
    ctx: &Context,
    spec: &AuxSpec,
    w: &Shared<T>,
    sig: u64,
    cmds: &mut Vec<Command>,
    draw: fn(&mut egui::Ui, &mut T, &mut Vec<Command>) -> bool,
) -> bool {
    let mut g = w.lock();
    cmds.append(&mut g.cmds);
    let focus = std::mem::take(&mut g.focus);
    if !aux_window::is_native(ctx) {
        return aux_window::show_embedded(ctx, spec, focus, |ui| {
            if draw(ui, &mut g.item, cmds) {
                ui.ctx().request_repaint();
            }
        })
        .close;
    }
    if std::mem::take(&mut g.closed) {
        return true;
    }
    let Some((builder, p)) = aux_window::prepare(ctx, spec, &g.geom, focus) else {
        return false;
    };
    let p = g.placed.map_or(p, |old| old.merge(p));
    g.placed = Some(p);
    if sig != g.sig || p.pending() {
        g.sig = sig;
        ctx.request_repaint_of(p.viewport());
    }
    drop(g);
    let w = w.clone();
    ctx.show_viewport_deferred(p.viewport(), builder, move |ui, class| {
        let mut g = w.lock();
        let g = &mut *g;
        let Some(placed) = g.placed else {
            return;
        };
        let mut wake = false;
        let shown = aux_window::window_ui(ui, class, &placed, &mut g.geom, |ui| {
            wake = draw(ui, &mut g.item, &mut g.cmds);
        });
        if let Some(p) = g.placed.as_mut() {
            p.consumed();
        }
        g.closed |= shown.close;
        if wake || g.closed || !g.cmds.is_empty() {
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
        }
    });
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restored_view_is_clamped_and_finite() {
        assert_eq!(View::restored(0.0, [f32::NAN, 3.0]).zoom, MIN_ZOOM);
        assert_eq!(View::restored(1e9, [0.0, 0.0]).zoom, MAX_ZOOM);
        assert_eq!(View::restored(f32::NAN, [1.0, 2.0]), View::default());
        let v = View::restored(2.0, [f32::INFINITY, 4.0]);
        assert_eq!((v.zoom, v.pan), (2.0, Vec2::ZERO));
        assert_eq!(View::restored(2.0, [1.0, 4.0]).pan, vec2(1.0, 4.0));
    }

    fn area() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))
    }

    #[test]
    fn fits_the_window_and_caps_small_content() {
        let v = View::default();
        let r = v.rect(area(), vec2(2000.0, 1000.0), 1.0);
        assert!((r.width() - 952.0).abs() < 0.01 && r.center() == area().center());
        assert_eq!(
            v.rect(area(), vec2(100.0, 50.0), 1.0).size(),
            vec2(100.0, 50.0)
        );
        assert!(v.rect(area(), vec2(100.0, 50.0), f32::MAX).width() > 100.0);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let size = vec2(400.0, 300.0);
        let mut v = View {
            zoom: 1.0,
            pan: vec2(30.0, -10.0),
        };
        let at = pos2(600.0, 250.0);
        let r0 = v.rect(area(), size, 1.0);
        let rel = ((at - r0.min) / r0.size()).to_pos2();
        v.zoom_at(at, 2.5, area());
        let r1 = v.rect(area(), size, 1.0);
        let after = r1.min + rel.to_vec2() * r1.size();
        assert!((after - at).length() < 0.01, "{after:?}");
        assert!((r1.width() / r0.width() - 2.5).abs() < 1e-3);
        v.zoom_at(at, 1e9, area());
        assert_eq!(v.zoom, MAX_ZOOM);
    }

    #[test]
    fn the_side_wheel_pans_sideways_and_the_wheel_still_zooms() {
        let mut v = View::default();
        v.wheel(pos2(600.0, 250.0), vec2(-40.0, 0.0), 1.0, area());
        assert_eq!(
            v,
            View {
                zoom: 1.0,
                pan: vec2(-40.0, 0.0)
            }
        );
        v.wheel(pos2(600.0, 250.0), vec2(0.0, 100.0), 1.0, area());
        assert!(v.zoom > 1.0);
    }

    fn pos2(x: f32, y: f32) -> Pos2 {
        Pos2::new(x, y)
    }
}

use super::area::name_of;
use super::{Dock, GEOM_HEIGHT_MIN, asks, panel_key};
use crate::state::{AppState, SidebarView};
use egui::{ViewportBuilder, ViewportClass, ViewportCommand, ViewportId};
use iron_sheets_app_core::i18n::trn;
use iron_sheets_app_core::layout::{Area, DockOp, Place, TabId, is_view};
use iron_sheets_core::config::AuxWindowGeom;

pub(super) const WINDOW_SIZE: egui::Vec2 = egui::vec2(720.0, 520.0);
pub(super) const WINDOW_MIN: egui::Vec2 = egui::vec2(320.0, GEOM_HEIGHT_MIN);
const GIVE_UP_SECS: f64 = 2.0;

pub(super) struct Native {
    pub id: u32,
    pub vid: ViewportId,
    pub size: egui::Vec2,
    pub pos: Option<egui::Pos2>,
    pub geom: AuxWindowGeom,
    pub raise: bool,
    pub focused: bool,
    failed_at: Option<f64>,
    created: bool,
}

pub(super) fn geom_of(size: egui::Vec2) -> AuxWindowGeom {
    AuxWindowGeom {
        width: size.x,
        height: size.y,
        ..AuxWindowGeom::default()
    }
}

impl Native {
    pub(super) fn new(id: u32, geom: AuxWindowGeom, raise: bool) -> Native {
        let pos = geom
            .x
            .zip(geom.y)
            .filter(|&(x, y)| crate::aux_window::sane_pos(x, y))
            .map(|(x, y)| egui::pos2(x, y));
        Native {
            id,
            vid: ViewportId::from_hash_of(("dock_window", id)),
            size: egui::vec2(geom.width, geom.height).max(WINDOW_MIN),
            pos,
            geom: AuxWindowGeom {
                x: pos.map(|p| p.x),
                y: pos.map(|p| p.y),
                ..geom
            },
            raise,
            focused: false,
            failed_at: None,
            created: false,
        }
    }

    fn builder(&mut self, ctx: &egui::Context, title: &str) -> ViewportBuilder {
        if !self.created {
            let monitor = ctx
                .input(|i| i.viewport().monitor_size)
                .map(|m| m * ctx.zoom_factor());
            if let Some(m) = monitor {
                self.size = self.size.min(m).max(WINDOW_MIN);
            }
        }
        crate::aux_window::rezoom(
            ctx,
            ViewportBuilder::default()
                .with_title(title)
                .with_app_id(crate::app::APP_ID)
                .with_min_inner_size(WINDOW_MIN),
            self.size,
            self.pos,
        )
    }

    fn read_geom(&mut self, ctx: &egui::Context) -> bool {
        let (inner, outer, minimized) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.inner_rect.unwrap_or_else(|| i.viewport_rect()),
                v.outer_rect,
                v.minimized.unwrap_or(false),
            )
        });
        if minimized {
            return false;
        }
        let before = self.geom;
        let inner = crate::aux_window::unzoom(ctx, inner);
        if inner.width() >= 100.0 && inner.height() >= 100.0 {
            (self.geom.width, self.geom.height) = (inner.width(), inner.height());
        }
        if let Some(o) = outer.map(|o| crate::aux_window::unzoom(ctx, o)) {
            (self.geom.x, self.geom.y) = (Some(o.min.x), Some(o.min.y));
        }
        self.geom.moved_from(&before)
    }
}

impl Dock {
    pub(super) fn show_windows(&mut self, ctx: &egui::Context, state: &mut AppState) {
        let main_up = ctx.embed_viewports()
            || ctx.input(|i| i.viewport().focused == Some(true) || i.time > 1.0);
        let active = state.tabs.active_tab().map(|t| t.id);
        for mut n in std::mem::take(&mut self.windows) {
            let area = Area::Window(n.id);
            let tabs = self.layout.tabs_in(area);
            if !n.created && !n.raise && !main_up && !tabs.iter().any(|t| Some(*t) == active) {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            } else {
                self.show_window(ctx, state, &mut n, &tabs);
            }
            self.windows.push(n);
        }
    }

    fn show_window(
        &mut self,
        ctx: &egui::Context,
        state: &mut AppState,
        n: &mut Native,
        tabs: &[TabId],
    ) {
        let area = Area::Window(n.id);
        let title = self
            .layout
            .current(area)
            .and_then(|g| self.layout.group(g)?.1.shown())
            .map_or_else(
                || "iron sheets".to_string(),
                |t| format!("{} - iron sheets", name_of(state, t)),
            );
        let builder = n.builder(ctx, &title);
        let (vid, created) = (n.vid, n.created);
        let mut ran = false;
        let shown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ctx.show_viewport_immediate(vid, builder, |ui, class| {
                ran = true;
                if class == ViewportClass::Immediate {
                    self.native_events(ui.ctx(), state, n, tabs, created);
                    self.paint_ghost(ui.ctx());
                }
                egui::CentralPanel::default().show(ui, |ui| {
                    self.show_area(ui, state, area);
                    self.paint_target(ui.ctx());
                });
            });
        }));
        match shown {
            Err(e) if ran => std::panic::resume_unwind(e),
            Err(_) => {
                let now = ctx.input(|i| i.time);
                if now - *n.failed_at.get_or_insert(now) < GIVE_UP_SECS {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                } else {
                    self.give_up(state, tabs);
                }
            }
            Ok(()) => (n.created, n.failed_at) = (true, None),
        }
    }

    fn native_events(
        &mut self,
        ctx: &egui::Context,
        state: &mut AppState,
        n: &mut Native,
        tabs: &[TabId],
        created: bool,
    ) {
        if !created && n.raise {
            ctx.send_viewport_cmd_to(n.vid, ViewportCommand::Focus);
        }
        let (close, focused) =
            ctx.input(|i| (i.viewport().close_requested(), i.viewport().focused));
        if let Some(f) = focused {
            if f && !n.focused && created {
                if let Some(g) = self.layout.current(Area::Window(n.id)) {
                    self.layout.focus(g);
                }
            }
            n.focused = f;
        }
        if n.read_geom(ctx) {
            self.geom_revision += 1;
            for &id in tabs.iter().filter(|t| is_view(**t)) {
                state.config.panel_windows.insert(panel_key(id), n.geom);
                state.touch_config();
            }
        }
        crate::command::collect_shortcuts(ctx, state);
        if close {
            for &id in tabs {
                if SidebarView::from_tab_id(id).is_some() {
                    self.asks.push((id, DockOp::To(Area::Left)));
                } else {
                    self.closing.push(id);
                }
            }
            self.ask_in_main = self.ask_in_main.take().or_else(|| {
                tabs.iter()
                    .rfind(|id| asks(state, **id))
                    .map(|id| name_of(state, *id))
            });
        }
    }

    fn give_up(&mut self, state: &mut AppState, tabs: &[TabId]) {
        let keep = self.layout.focused_tab();
        self.layout.move_tabs(tabs, Place::Area(Area::Main), 0.5);
        if let Some(t) = keep {
            self.layout.show(t);
        }
        state.status.error(trn(
            "Could not open a window; its {n} tab moved to the main window (Move to new window in a tab's menu tries again)",
            "Could not open a window; its {n} tabs moved to the main window (Move to new window in a tab's menu tries again)",
            tabs.len(),
        ));
    }
}

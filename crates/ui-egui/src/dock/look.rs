use crate::theme::tokens;
use egui::{Color32, CornerRadius, Margin, Stroke};

pub const BAR_H: f32 = 24.0;
pub const BAR_INSET: f32 = 4.0;
pub const TITLE_PAD: f32 = 8.0;
pub const CLOSE_W: f32 = 24.0;
pub const TAB_GAP: f32 = 2.0;
pub const ACCENT_W: f32 = 2.5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TabLook {
    pub fill: Color32,
    pub outline: Color32,
}

#[derive(Clone, Debug)]
pub struct Look {
    pub bar: Color32,
    pub body: Color32,
    pub active: TabLook,
    pub inactive: TabLook,
    pub hovered: TabLook,
    pub focus_outline: Color32,
    pub margin: Margin,
    pub separator: Color32,
    pub separator_hot: Color32,
    pub accent: Stroke,
}

pub fn bar_rounding() -> CornerRadius {
    let r = tokens::RADIUS as u8;
    CornerRadius {
        nw: r,
        ne: r,
        sw: 0,
        se: 0,
    }
}

pub fn body_rounding() -> CornerRadius {
    let r = tokens::RADIUS as u8;
    CornerRadius {
        nw: 0,
        ne: 0,
        sw: r,
        se: r,
    }
}

pub fn look(style: &egui::Style, high_contrast: bool, sidebar: bool) -> Look {
    let v = &style.visuals;
    let light = !v.dark_mode;
    let outline = v.widgets.noninteractive.bg_stroke.color;
    let body = if light && sidebar {
        crate::theme::chrome_fill(v, high_contrast)
    } else {
        v.window_fill()
    };
    let bar = if light {
        crate::theme::tab_bar_fill(v, high_contrast)
    } else {
        v.extreme_bg_color
    };
    let active = TabLook {
        fill: body,
        outline,
    };
    let inactive = if light {
        TabLook {
            fill: bar,
            outline: Color32::TRANSPARENT,
        }
    } else {
        TabLook {
            fill: egui::ecolor::tint_color_towards(v.window_fill, v.extreme_bg_color),
            outline: egui::ecolor::tint_color_towards(outline, v.extreme_bg_color),
        }
    };
    Look {
        bar,
        body,
        active,
        inactive,
        hovered: TabLook {
            fill: if light {
                v.widgets.hovered.weak_bg_fill
            } else {
                inactive.fill
            },
            outline: if light {
                outline
            } else {
                v.widgets.hovered.bg_stroke.color
            },
        },
        focus_outline: v.selection.stroke.color,
        margin: style.spacing.window_margin,
        separator: outline,
        separator_hot: v.widgets.hovered.fg_stroke.color,
        accent: Stroke::new(ACCENT_W, v.selection.stroke.color),
    }
}

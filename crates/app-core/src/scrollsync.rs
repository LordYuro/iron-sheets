use crate::tabs::Tab;
use iron_sheets_core::config::SyncAlign;
pub use iron_sheets_core::scrollsync::ScrollMap;

#[derive(Debug, Clone, Default)]
pub struct PaneScroll {
    pub offset: f32,
    pub viewport_h: f32,
    pub content_h: f32,
    pub force: Option<f32>,
    pub user_scrolled: bool,
    pub touched: bool,
    pub map: ScrollMap,
    pub last_offset: f32,
    pub follow: Option<Follow>,
    pub anchor: Option<f32>,
    pub anchor_moved: bool,
    pub x: f32,
    pub force_x: Option<f32>,
    pub blocks_x: Vec<(u32, f32)>,
    pub shown: f32,
    pub clamped: bool,
    pub restore_line: Option<f32>,
    pub restore_y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Follow {
    Top,
    Bottom,
    Line(f32),
    Anchor { line: f32, frac: f32 },
    Fraction(f32),
}

impl PaneScroll {
    pub fn restore(&mut self, line: f32) {
        self.restore_line = Some(line);
        self.restore_y = f32::NAN;
    }

    pub fn hold_restored_line(&mut self, user_input: bool) -> bool {
        if user_input {
            self.restore_line = None;
        }
        let Some(line) = self.restore_line.filter(|_| !self.map.is_empty()) else {
            return false;
        };
        let y = self.map.y_for_line(line).max(0.0);
        if (y - self.restore_y).abs() <= 0.5 {
            return false;
        }
        self.restore_y = y;
        self.follow = None;
        self.force = Some(y);
        true
    }

    pub fn max_offset(&self) -> f32 {
        (self.content_h - self.viewport_h).max(0.0)
    }

    pub fn follow_offset(&self, follow: Follow, max_offset: f32) -> f32 {
        let y = match follow {
            Follow::Top => 0.0,
            Follow::Bottom => max_offset,
            Follow::Line(l) => y_at(&self.map, l),
            Follow::Anchor { line, frac } => y_at(&self.map, line) - frac * self.viewport_h,
            Follow::Fraction(f) => f * max_offset,
        };
        y.clamp(0.0, max_offset)
    }
}

const EDGE: f32 = 0.5;

fn pad(map: &ScrollMap) -> (f32, f32) {
    (
        map.line_for_y(f32::NEG_INFINITY),
        map.y_for_line(f32::NEG_INFINITY),
    )
}

fn line_at(map: &ScrollMap, y: f32) -> f32 {
    let (l0, y0) = pad(map);
    if y0 > 0.0 && y < y0 {
        l0 - (y0 - y.max(0.0)) / y0
    } else {
        map.line_for_y(y)
    }
}

fn y_at(map: &ScrollMap, line: f32) -> f32 {
    let (l0, y0) = pad(map);
    if line < l0 {
        y0 * (1.0 - (l0 - line)).max(0.0)
    } else {
        map.y_for_line(line)
    }
}

fn drive_top(a: &PaneScroll, b: &PaneScroll) -> Follow {
    let max_a = a.max_offset();
    if a.shown <= EDGE {
        Follow::Top
    } else if max_a > 0.0 && a.shown >= max_a - EDGE {
        Follow::Bottom
    } else if a.map.is_empty() || b.map.is_empty() {
        Follow::Fraction(if max_a > 0.0 { a.shown / max_a } else { 0.0 })
    } else {
        Follow::Line(line_at(&a.map, a.shown))
    }
}

fn drive(a: &PaneScroll, b: &mut PaneScroll, align: SyncAlign) {
    let (max_a, max_b) = (a.max_offset(), b.max_offset());
    let follow = match align {
        SyncAlign::Top => drive_top(a, b),
        SyncAlign::Bottom => match drive_top(a, b) {
            Follow::Line(_) => Follow::Anchor {
                line: line_at(&a.map, a.shown + a.viewport_h),
                frac: 1.0,
            },
            f => f,
        },
        SyncAlign::Caret => {
            if a.map.is_empty() || b.map.is_empty() {
                drive_top(a, b)
            } else if let Some(anchor) = a.anchor {
                let anchor = (a.offset + anchor - a.shown).clamp(0.0, a.viewport_h.max(0.0));
                if a.shown <= EDGE && anchor <= EDGE {
                    Follow::Top
                } else if max_a > 0.0 && a.shown >= max_a - EDGE && anchor >= a.viewport_h - EDGE {
                    Follow::Bottom
                } else {
                    let frac = if a.viewport_h > 0.0 {
                        (anchor / a.viewport_h).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    Follow::Anchor {
                        line: line_at(&a.map, a.shown + anchor),
                        frac,
                    }
                }
            } else {
                drive_top(a, b)
            }
        }
    };
    b.follow = Some(follow);
    b.force = Some(b.follow_offset(follow, max_b));
}

pub fn sync(tab: &mut Tab, enabled: bool, align: SyncAlign) {
    let resync = std::mem::take(&mut tab.resync) && enabled;
    let caret = align == SyncAlign::Caret;
    let (e, p) = (&mut tab.editor_scroll, &mut tab.preview_scroll);
    let e_moved = e.user_scrolled || (caret && e.anchor_moved);
    let p_moved = p.user_scrolled || (caret && p.anchor_moved);
    if resync && !e_moved && !p_moved {
        drive(e, p, align);
    }
    let stale = |f: Option<Follow>| matches!(f, Some(Follow::Fraction(_)));
    let settled = |s: &PaneScroll| !s.map.is_empty() && s.force.is_none();
    if enabled && !e_moved && !p_moved && settled(e) && settled(p) {
        if stale(p.follow) {
            drive(e, p, align);
        } else if stale(e.follow) {
            drive(p, e, align);
        }
    }
    if e_moved {
        e.follow = None;
    }
    if p_moved {
        p.follow = None;
    }
    if enabled {
        if p_moved && !e_moved {
            drive(p, e, align);
        } else if e_moved {
            drive(e, p, align);
        }
    }
    e.user_scrolled = false;
    p.user_scrolled = false;
    e.anchor_moved = false;
    p.anchor_moved = false;
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_restored_line_holds_while_the_map_settles_until_the_user_acts() {
        let mut p = PaneScroll::default();
        p.restore(10.0);
        assert!(!p.hold_restored_line(false), "no map yet");
        p.map = ScrollMap::from_points(vec![(0.0, 0.0), (100.0, 1000.0)]);
        assert!(p.hold_restored_line(false));
        assert_eq!(p.force, Some(100.0));
        p.force = None;
        assert!(!p.hold_restored_line(false), "same target: no new force");
        p.map = ScrollMap::from_points(vec![(0.0, 0.0), (100.0, 2000.0)]);
        assert!(p.hold_restored_line(false));
        assert_eq!(p.force, Some(200.0));
        p.force = None;
        p.map = ScrollMap::from_points(vec![(0.0, 0.0), (100.0, 3000.0)]);
        assert!(!p.hold_restored_line(true), "user input ends it");
        assert_eq!((p.force, p.restore_line), (None, None));
    }

    use super::*;

    fn pane(content: f32, viewport: f32, pts: Vec<(f32, f32)>) -> PaneScroll {
        PaneScroll {
            content_h: content,
            viewport_h: viewport,
            map: ScrollMap::from_points(pts),
            ..Default::default()
        }
    }

    fn tab() -> Tab {
        let mut t = Tab::new(1, "a.md".into());
        t.editor_scroll = pane(
            2000.0,
            400.0,
            (0..100).map(|l| (l as f32, l as f32 * 20.0)).collect(),
        );
        t.preview_scroll = pane(
            3300.0,
            600.0,
            (0..100).map(|l| (l as f32, l as f32 * 30.0)).collect(),
        );
        t
    }

    #[test]
    fn enabling_sync_moves_the_preview_to_the_editor_once() {
        let mut t = tab();
        t.editor_scroll.offset = 400.0;
        t.editor_scroll.shown = 400.0;
        t.resync = true;
        sync(&mut t, true, SyncAlign::Top);
        assert!(
            (t.preview_scroll.force.unwrap() - 600.0).abs() < 0.01,
            "preview follows the editor's line 20"
        );
        assert_eq!(
            t.preview_scroll.follow,
            Some(Follow::Line(20.0)),
            "and keeps following while its layout settles"
        );
        assert!(!t.resync, "only once");
        t.preview_scroll.force = None;
        sync(&mut t, true, SyncAlign::Top);
        assert!(t.preview_scroll.force.is_none());
    }

    #[test]
    fn scrolling_the_preview_while_sync_is_enabled_wins() {
        let mut t = tab();
        t.editor_scroll.offset = 400.0;
        t.editor_scroll.shown = 400.0;
        t.preview_scroll.offset = 90.0;
        t.preview_scroll.shown = 90.0;
        t.preview_scroll.user_scrolled = true;
        t.resync = true;
        sync(&mut t, true, SyncAlign::Top);
        assert!(t.preview_scroll.force.is_none() && t.editor_scroll.force.is_some());
        assert!(!t.resync);
    }

    #[test]
    fn a_fraction_follow_from_before_the_maps_becomes_a_line_follow() {
        let mut t = tab();
        t.editor_scroll.offset = 400.0;
        t.editor_scroll.shown = 400.0;
        t.preview_scroll.follow = Some(Follow::Fraction(0.25));
        sync(&mut t, true, SyncAlign::Top);
        assert_eq!(t.preview_scroll.follow, Some(Follow::Line(20.0)));
        assert!((t.preview_scroll.force.unwrap_or(0.0) - 600.0).abs() < 0.01);
        t.preview_scroll.force = None;
        t.editor_scroll.map = ScrollMap::default();
        t.preview_scroll.follow = Some(Follow::Fraction(0.25));
        sync(&mut t, true, SyncAlign::Top);
        assert_eq!(
            t.preview_scroll.follow,
            Some(Follow::Fraction(0.25)),
            "no map yet"
        );
        sync(&mut t, false, SyncAlign::Top);
        assert!(t.preview_scroll.force.is_none(), "sync off");
    }

    #[test]
    fn a_fraction_follow_waits_for_a_pending_editor_force() {
        let mut t = tab();
        t.editor_scroll.force = Some(400.0);
        t.preview_scroll.follow = Some(Follow::Fraction(0.25));
        sync(&mut t, true, SyncAlign::Top);
        assert_eq!(t.preview_scroll.follow, Some(Follow::Fraction(0.25)));
        t.editor_scroll.force = None;
        t.editor_scroll.offset = 400.0;
        t.editor_scroll.shown = 400.0;
        sync(&mut t, true, SyncAlign::Top);
        assert_eq!(t.preview_scroll.follow, Some(Follow::Line(20.0)));
    }

    #[test]
    fn editor_drives_preview() {
        let mut t = tab();
        t.editor_scroll.offset = 400.0;
        t.editor_scroll.shown = 400.0;
        t.editor_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Top);
        assert!((t.preview_scroll.force.unwrap() - 600.0).abs() < 0.01);
        assert!(t.editor_scroll.force.is_none());
        assert!(!t.editor_scroll.user_scrolled);
    }

    #[test]
    fn an_offset_inside_the_top_pad_maps_proportionally() {
        let mut t = tab();
        t.editor_scroll.map = ScrollMap::from_points(
            (0..100)
                .map(|l| (l as f32, 100.0 + l as f32 * 20.0))
                .collect(),
        );
        t.preview_scroll.map = ScrollMap::from_points(
            (0..100)
                .map(|l| (l as f32, 60.0 + l as f32 * 30.0))
                .collect(),
        );
        t.editor_scroll.offset = 50.0;
        t.editor_scroll.shown = 50.0;
        t.editor_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Top);
        assert!((t.preview_scroll.force.unwrap() - 30.0).abs() < 0.01);
        t.preview_scroll.force = None;
        t.preview_scroll.offset = 15.0;
        t.preview_scroll.shown = 15.0;
        t.preview_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Top);
        assert!((t.editor_scroll.force.unwrap() - 25.0).abs() < 0.01);
        t.editor_scroll.map = ScrollMap::from_points(vec![(0.0, 0.0), (99.0, 1980.0)]);
        sync_from_editor(&mut t, 0.0 + 10.0);
        assert!(
            (t.preview_scroll.force.unwrap() - 75.0).abs() < 0.01,
            "below the pad: line 0.5"
        );
    }

    fn sync_from_editor(t: &mut Tab, y: f32) {
        t.editor_scroll.offset = y;
        t.editor_scroll.shown = y;
        t.editor_scroll.user_scrolled = true;
        sync(t, true, SyncAlign::Top);
    }

    #[test]
    fn preview_drives_editor() {
        let mut t = tab();
        t.preview_scroll.offset = 900.0;
        t.preview_scroll.shown = 900.0;
        t.preview_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Top);
        assert!((t.editor_scroll.force.unwrap() - 600.0).abs() < 0.01);
        assert!(t.preview_scroll.force.is_none());
    }

    #[test]
    fn snaps_top_and_bottom() {
        let mut t = tab();
        t.editor_scroll.offset = 0.0;
        t.editor_scroll.shown = 0.0;
        t.editor_scroll.user_scrolled = true;
        t.preview_scroll.offset = 700.0;
        t.preview_scroll.shown = 700.0;
        sync(&mut t, true, SyncAlign::Top);
        assert_eq!(t.preview_scroll.force, Some(0.0));
        let mut t = tab();
        t.editor_scroll.offset = 1600.0;
        t.editor_scroll.shown = 1600.0;
        t.editor_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Top);
        assert_eq!(t.preview_scroll.force, Some(2700.0));
    }

    #[test]
    fn no_feedback_and_disabled() {
        let mut t = tab();
        t.editor_scroll.offset = 400.0;
        t.editor_scroll.shown = 400.0;
        t.preview_scroll.offset = 600.0;
        t.preview_scroll.shown = 600.0;
        sync(&mut t, true, SyncAlign::Top);
        assert!(t.editor_scroll.force.is_none() && t.preview_scroll.force.is_none());
        t.editor_scroll.user_scrolled = true;
        sync(&mut t, false, SyncAlign::Top);
        assert!(t.preview_scroll.force.is_none());
        assert!(!t.editor_scroll.user_scrolled);
    }

    #[test]
    fn proportional_fallback_without_map() {
        let mut t = tab();
        t.preview_scroll.map = ScrollMap::default();
        t.editor_scroll.offset = 800.0;
        t.editor_scroll.shown = 800.0;
        t.editor_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Top);
        assert!((t.preview_scroll.force.unwrap() - 1350.0).abs() < 0.01);
    }

    #[test]
    fn follower_remembers_its_target_and_survives_a_map_change() {
        let mut t = tab();
        t.editor_scroll.offset = 400.0;
        t.editor_scroll.shown = 400.0;
        t.editor_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Top);
        let f = t.preview_scroll.follow.expect("follow set");
        assert!(matches!(f, Follow::Line(l) if (l - 20.0).abs() < 0.01));
        t.preview_scroll.map =
            ScrollMap::from_points((0..100).map(|l| (l as f32, l as f32 * 40.0)).collect());
        t.preview_scroll.content_h = 4400.0;
        let max = t.preview_scroll.max_offset();
        assert!((t.preview_scroll.follow_offset(f, max) - 800.0).abs() < 0.01);
        t.preview_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Top);
        assert!(t.preview_scroll.follow.is_none());
    }

    #[test]
    fn edges_follow_the_scroll_range() {
        let mut t = tab();
        t.editor_scroll.offset = 1600.0;
        t.editor_scroll.shown = 1600.0;
        t.editor_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Top);
        assert_eq!(t.preview_scroll.follow, Some(Follow::Bottom));
        assert_eq!(
            t.preview_scroll.follow_offset(Follow::Bottom, 3000.0),
            3000.0
        );
    }

    #[test]
    fn follower_is_monotonic_and_exact_over_a_scale_change() {
        let mut t = Tab::new(1, "a.md".into());
        t.editor_scroll = pane(
            2000.0,
            400.0,
            (0..100).map(|l| (l as f32, l as f32 * 20.0)).collect(),
        );
        let mut pts = Vec::new();
        for l in 0..100 {
            let y = if l <= 50 {
                l as f32 * 10.0
            } else {
                500.0 + 190.0 + (l - 51) as f32 * 10.0
            };
            pts.push((l as f32, y));
        }
        t.preview_scroll = pane(1700.0, 400.0, pts);
        let mut prev = 0.0f32;
        for k in 0..160 {
            t.editor_scroll.offset = 700.0 + k as f32 * 2.0;
            t.editor_scroll.shown = 700.0 + k as f32 * 2.0;
            t.editor_scroll.user_scrolled = true;
            sync(&mut t, true, SyncAlign::Top);
            let y = t.preview_scroll.force.expect("force");
            let want = t
                .preview_scroll
                .map
                .y_for_line(t.editor_scroll.map.line_for_y(t.editor_scroll.offset));
            assert!((y - want).abs() < 1e-3);
            assert!(y >= prev, "monotonic");
            prev = y;
        }
    }

    #[test]
    fn caret_align_matches_viewport_fraction_across_viewports() {
        let mut t = tab();
        t.editor_scroll.offset = 400.0;
        t.editor_scroll.shown = 400.0;
        t.editor_scroll.anchor = Some(100.0);
        t.editor_scroll.anchor_moved = true;
        sync(&mut t, true, SyncAlign::Caret);
        let force = t.preview_scroll.force.expect("preview force");
        assert!(
            (force - 600.0).abs() < 0.01,
            "line 25 at y=750 - 0.25*600 = 600, got {force}"
        );
        assert_eq!(
            t.preview_scroll.follow,
            Some(Follow::Anchor {
                line: 25.0,
                frac: 0.25
            })
        );
        t.preview_scroll.map =
            ScrollMap::from_points((0..100).map(|l| (l as f32, l as f32 * 40.0)).collect());
        t.preview_scroll.content_h = 4400.0;
        let max = t.preview_scroll.max_offset();
        let recomputed = t
            .preview_scroll
            .follow_offset(t.preview_scroll.follow.unwrap(), max);
        assert!((recomputed - (1000.0 - 150.0)).abs() < 0.01);
    }

    #[test]
    fn caret_align_clamps_to_bounds_and_preserves_top_mode() {
        let mut t = tab();
        t.editor_scroll.offset = 0.0;
        t.editor_scroll.shown = 0.0;
        t.editor_scroll.anchor = Some(100.0);
        t.editor_scroll.anchor_moved = true;
        sync(&mut t, true, SyncAlign::Caret);
        assert_eq!(t.preview_scroll.force, Some(0.0));

        let mut t = tab();
        t.editor_scroll.offset = 1600.0;
        t.editor_scroll.shown = 1600.0;
        t.editor_scroll.anchor = Some(300.0);
        t.editor_scroll.anchor_moved = true;
        sync(&mut t, true, SyncAlign::Caret);
        let force = t.preview_scroll.force.expect("force near bottom");
        assert!(
            (force - 2400.0).abs() < 0.01,
            "line 95 at y=2850 - 0.75*600 = 2400, got {force}"
        );

        let mut t = tab();
        t.editor_scroll.offset = 1600.0;
        t.editor_scroll.shown = 1600.0;
        t.editor_scroll.anchor = Some(400.0);
        t.editor_scroll.anchor_moved = true;
        sync(&mut t, true, SyncAlign::Caret);
        assert_eq!(t.preview_scroll.force, Some(2700.0));

        let mut t = tab();
        t.editor_scroll.offset = 400.0;
        t.editor_scroll.shown = 400.0;
        t.editor_scroll.anchor = Some(200.0);
        t.editor_scroll.anchor_moved = true;
        sync(&mut t, true, SyncAlign::Top);
        assert!(t.preview_scroll.force.is_none());
        assert!(!t.editor_scroll.anchor_moved);
    }

    #[test]
    fn caret_align_resyncs_without_feedback_or_coast_back() {
        let mut t = tab();
        t.editor_scroll.offset = 400.0;
        t.editor_scroll.shown = 400.0;
        t.editor_scroll.anchor = Some(200.0);
        t.editor_scroll.anchor_moved = true;
        sync(&mut t, true, SyncAlign::Caret);
        assert!((t.preview_scroll.force.unwrap() - 600.0).abs() < 0.01);
        t.preview_scroll.offset = t.preview_scroll.force.take().unwrap();
        t.preview_scroll.shown = t.preview_scroll.offset;

        sync(&mut t, true, SyncAlign::Caret);
        assert!(t.editor_scroll.force.is_none());
        assert!(t.preview_scroll.force.is_none());

        t.preview_scroll.offset = 900.0;
        t.preview_scroll.shown = 900.0;
        t.preview_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Caret);
        assert!((t.editor_scroll.force.unwrap() - 600.0).abs() < 0.01);
        assert!(t.preview_scroll.force.is_none());
        t.editor_scroll.offset = t.editor_scroll.force.take().unwrap();
        t.editor_scroll.shown = t.editor_scroll.offset;

        sync(&mut t, true, SyncAlign::Caret);
        assert!(t.editor_scroll.force.is_none());
        assert!(t.preview_scroll.force.is_none());

        t.editor_scroll.anchor = Some(100.0);
        t.editor_scroll.anchor_moved = true;
        sync(&mut t, true, SyncAlign::Caret);
        assert!(t.editor_scroll.follow.is_none());
        assert!((t.preview_scroll.force.unwrap() - 900.0).abs() < 0.01);
    }

    #[test]
    fn bottom_align_puts_the_line_at_one_pane_bottom_at_the_other_pane_bottom() {
        let mut t = tab();
        t.preview_scroll.viewport_h = 300.0;
        t.editor_scroll.offset = 200.0;
        t.editor_scroll.shown = 200.0;
        t.editor_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Bottom);
        assert_eq!(
            t.preview_scroll.follow,
            Some(Follow::Anchor {
                line: 30.0,
                frac: 1.0
            })
        );
        let force = t.preview_scroll.force.take().expect("preview force");
        assert!(
            (force - 600.0).abs() < 0.01,
            "line 30 at y=900 - 300 = 600, got {force}"
        );

        t.preview_scroll.offset = 900.0;
        t.preview_scroll.shown = 900.0;
        t.preview_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Bottom);
        let force = t.editor_scroll.force.expect("editor force");
        assert!(
            (force - 400.0).abs() < 0.01,
            "line 40 at y=800 - 400 = 400, got {force}"
        );

        let mut t = tab();
        t.editor_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Bottom);
        assert_eq!(t.preview_scroll.follow, Some(Follow::Top));
        let mut t = tab();
        t.editor_scroll.offset = 1600.0;
        t.editor_scroll.shown = 1600.0;
        t.editor_scroll.user_scrolled = true;
        sync(&mut t, true, SyncAlign::Bottom);
        assert_eq!(t.preview_scroll.follow, Some(Follow::Bottom));
    }
}

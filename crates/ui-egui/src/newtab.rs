use crate::preview::markdown::images::{ImageCache, ImgInfo};
use crate::state::AppState;
#[cfg(feature = "quotes")]
use egui::{Align, Layout, UiBuilder, vec2};
use egui::{Color32, Rect, pos2};
#[cfg(feature = "quotes")]
use iron_sheets_app_core::i18n::tr;
#[cfg(feature = "quotes")]
use iron_sheets_app_core::newtab::{Quote, line, load};
use std::path::PathBuf;
#[cfg(feature = "quotes")]
use std::sync::mpsc::Receiver;

#[cfg(feature = "quotes")]
type QuoteList = (Vec<Quote>, Option<String>);

#[derive(Default)]
pub struct NewTabUi {
    #[cfg(feature = "quotes")]
    quotes: Option<(String, iron_sheets_app_core::i18n::Lang, Vec<Quote>)>,
    #[cfg(feature = "quotes")]
    quote_rx: Option<Receiver<QuoteList>>,
    #[cfg(feature = "quotes")]
    quote_lines: std::sync::Arc<[String]>,
    images: ImageCache,
    image_list: Vec<String>,
    image_failed: Vec<PathBuf>,
}

const IMAGE_DOMAIN: u64 = 0x1a6e;
#[cfg(feature = "quotes")]
const QUOTE_DOMAIN: u64 = 0x9007e;

fn abs(state: &AppState, p: &str) -> String {
    if p.trim().is_empty() {
        String::new()
    } else {
        state.dirs.config.join(p.trim()).display().to_string()
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut AppState, tab_id: u64) {
    let images = state
        .ui
        .eff
        .get(
            &state.config,
            state.settings.theme.as_ref(),
            &state.settings.snippets,
            (state.config_gen, state.settings_gen),
        )
        .newtab_images
        .clone();
    let tab = state.tabs.tabs.iter().find(|t| t.id == tab_id);
    let fixed = &state.config.newtab_image_pick;
    let image = tab
        .and_then(|t| {
            iron_sheets_app_core::tabs::choose(&images, fixed, Clone::clone, t.seed, IMAGE_DOMAIN)
        })
        .map(|i| abs(state, &images[i]))
        .unwrap_or_default();
    let full = ui.max_rect();
    let n = &mut state.ui.newtab;
    if n.image_list != images {
        n.images = ImageCache::default();
        n.image_list = images;
        n.image_failed.clear();
    }
    if !image.is_empty() {
        n.images.poll(ui.ctx());
        let path = PathBuf::from(&image);
        if let ImgInfo::Failed(e) = n.images.info(&path) {
            if !n.image_failed.contains(&path) {
                n.image_failed.push(path);
                state
                    .status
                    .error(format!("New-tab background image {image}: {e}"));
            }
        } else if let Some(tex) = state.ui.newtab.images.texture(&path) {
            let [w, h] = tex.resolution();
            let k = (full.width() / w as f32).max(full.height() / h as f32);
            let (fu, fv) = (
                full.width() / (w as f32 * k),
                full.height() / (h as f32 * k),
            );
            let uv = Rect::from_min_max(
                pos2((1.0 - fu) / 2.0, (1.0 - fv) / 2.0),
                pos2((1.0 + fu) / 2.0, (1.0 + fv) / 2.0),
            );
            ui.painter_at(full)
                .image(tex.id(), full, uv, Color32::from_white_alpha(60));
        }
    }
}

#[cfg(feature = "quotes")]
fn quotes_setting(state: &mut AppState) -> (bool, String) {
    let e = state.ui.eff.get(
        &state.config,
        state.settings.theme.as_ref(),
        &state.settings.snippets,
        (state.config_gen, state.settings_gen),
    );
    (e.newtab_quotes, e.newtab_quotes_file.clone())
}

#[cfg(feature = "quotes")]
pub fn quote(ui: &mut egui::Ui, state: &mut AppState, tab_id: u64, full: Rect) {
    let (on, file) = quotes_setting(state);
    if !on {
        return;
    }
    let seed = state
        .tabs
        .tabs
        .iter()
        .find(|t| t.id == tab_id)
        .map(|t| t.seed);
    load_quotes(ui.ctx(), state, &file);
    let Some((_, _, list)) = &state.ui.newtab.quotes else {
        return;
    };
    let Some(q) = seed
        .and_then(|s| {
            iron_sheets_app_core::tabs::choose(
                list,
                &state.config.newtab_quote,
                line,
                s,
                QUOTE_DOMAIN,
            )
        })
        .and_then(|i| list.get(i))
    else {
        return;
    };
    draw_quote(ui, q, full);
}

#[cfg(feature = "quotes")]
fn load_quotes(ctx: &egui::Context, state: &mut AppState, file: &str) {
    let file = abs(state, file);
    let n = &mut state.ui.newtab;
    let lang = iron_sheets_app_core::i18n::current();
    let stale = n
        .quotes
        .as_ref()
        .is_none_or(|(f, l, _)| *f != file || *l != lang);
    if stale {
        let (tx, rx) = std::sync::mpsc::channel();
        let (ctx, f) = (ctx.clone(), file.clone());
        let _ = std::thread::Builder::new()
            .name("iron-sheets-quote".into())
            .spawn(move || {
                let _ = tx.send(load(&f));
                ctx.request_repaint();
            });
        n.quotes = Some((file, lang, Vec::new()));
        n.quote_lines = Default::default();
        n.quote_rx = Some(rx);
    }
    match n.quote_rx.as_ref().map(Receiver::try_recv) {
        Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
            n.quote_rx = None;
            state.status.error(tr("The quotes file could not be read"));
        }
        Some(Ok((list, err))) => {
            n.quote_rx = None;
            n.quote_lines = list.iter().map(line).collect();
            if let Some((_, _, slot)) = &mut n.quotes {
                *slot = list;
            }
            if let Some(e) = err {
                state.status.error(e);
            }
        }
        _ => {}
    }
}

#[cfg(feature = "quotes")]
pub fn quote_lines(ctx: &egui::Context, state: &mut AppState) -> std::sync::Arc<[String]> {
    let file = quotes_setting(state).1;
    load_quotes(ctx, state, &file);
    state.ui.newtab.quote_lines.clone()
}

#[cfg(feature = "quotes")]
fn draw_quote(ui: &mut egui::Ui, q: &Quote, full: Rect) {
    let w = (full.width() - 40.0).clamp(0.0, 640.0);
    let mut text = egui::RichText::new(q.text.trim());
    if crate::theme::has_italic_face(false) {
        let size = egui::TextStyle::Body.resolve(ui.style()).size;
        text = text.font(egui::FontId::new(
            size,
            crate::theme::families().preview_italic,
        ));
    }
    let author = q
        .author
        .as_deref()
        .map(|a| a.trim_start_matches(['—', '–', '-', ' ']).trim())
        .filter(|a| !a.is_empty())
        .map(|a| egui::RichText::new(format!("— {a}")).weak());
    let spacing = ui.spacing().item_spacing.y;
    let height = |t: &egui::RichText| {
        egui::WidgetText::from(t.clone())
            .into_galley(ui, Some(egui::TextWrapMode::Wrap), w, egui::TextStyle::Body)
            .size()
            .y
    };
    let h = height(&text) + author.as_ref().map_or(0.0, |a| spacing + height(a));
    let gap = 14.0;
    let top = (full.bottom() - gap - h - spacing).max(ui.cursor().top() + gap);
    let rect = Rect::from_min_size(pos2(full.center().x - w / 2.0, top), vec2(w, h));
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::Center)),
        |ui| {
            ui.add(egui::Label::new(text).wrap());
            if let Some(a) = author {
                ui.add(egui::Label::new(a).wrap());
            }
        },
    );
    ui.add_space(gap);
}

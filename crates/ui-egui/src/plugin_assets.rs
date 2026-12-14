use egui::{ColorImage, Context, TextureFilter, TextureHandle, TextureOptions, TextureWrapMode};
use iron_sheets_app_core::plugins::{
    LoadedPluginTexture, PluginHost, TexFilter, TexWrap, TextureData,
};
use rustc_hash::FxHashMap;

#[derive(Default)]
pub struct PluginAssets {
    generation: u64,
    textures: FxHashMap<(String, String), TextureHandle>,
    pub errors: Vec<String>,
}

fn tex_options(filter: TexFilter, wrap: TexWrap) -> TextureOptions {
    let f = match filter {
        TexFilter::Linear => TextureFilter::Linear,
        TexFilter::Nearest => TextureFilter::Nearest,
    };
    let w = match wrap {
        TexWrap::Clamp => TextureWrapMode::ClampToEdge,
        TexWrap::Repeat => TextureWrapMode::Repeat,
        TexWrap::MirroredRepeat => TextureWrapMode::MirroredRepeat,
    };
    TextureOptions {
        magnification: f,
        minification: f,
        wrap_mode: w,
        mipmap_mode: None,
    }
}

fn decode_texture(t: &LoadedPluginTexture) -> Result<ColorImage, String> {
    match &t.data {
        TextureData::Rgba8 {
            width,
            height,
            pixels,
        } => Ok(ColorImage::from_rgba_unmultiplied(
            [*width as usize, *height as usize],
            pixels,
        )),
        TextureData::Encoded(bytes) => {
            let img = image::load_from_memory(bytes)
                .map_err(|e| format!("plugin {} texture {}: {e}", t.plugin, t.id))?;
            if img.width() > 2048 || img.height() > 2048 {
                return Err(format!(
                    "plugin {} texture {}: dimensions {}x{} exceed 2048x2048",
                    t.plugin,
                    t.id,
                    img.width(),
                    img.height()
                ));
            }
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            Ok(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
        }
    }
}

impl PluginAssets {
    pub fn sync(&mut self, ctx: &Context, host: Option<&PluginHost>) {
        let Some(host) = host else {
            if !self.textures.is_empty() {
                self.textures.clear();
                self.generation = 0;
            }
            return;
        };
        let tex_gen = host.textures_gen();
        if tex_gen == self.generation {
            return;
        }
        self.generation = tex_gen;
        let list = host.textures();
        self.textures
            .retain(|(p, id), _| list.iter().any(|t| &t.plugin == p && &t.id == id));
        for t in list {
            let key = (t.plugin.clone(), t.id.clone());
            match decode_texture(t) {
                Ok(img) => {
                    let name = format!("plugin:{}/{}", t.plugin, t.id);
                    let handle = ctx.load_texture(name, img, tex_options(t.filter, t.wrap));
                    self.textures.insert(key, handle);
                }
                Err(e) => self.errors.push(e),
            }
        }
    }

    pub fn get(&self, plugin: &str, id: &str) -> Option<&TextureHandle> {
        self.textures
            .get(&(plugin.to_string(), id.to_string()))
    }

    pub fn get_by_key(&self, key: &str) -> Option<&TextureHandle> {
        let (plugin, id) = key.strip_prefix("plugin:").unwrap_or(key).split_once('/')?;
        self.get(plugin, id)
    }
}

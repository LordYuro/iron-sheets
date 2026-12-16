use iron_sheets_app_core::i18n::tr;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Check {
    Font,
    Image,
}

impl Check {
    pub fn of_row(label: &str) -> Option<Check> {
        match label.trim() {
            "Editor font file" | "Preview font file" => Some(Check::Font),
            "New-tab background images" => Some(Check::Image),
            _ => None,
        }
    }

    pub fn path(self, entry: &str, config_dir: &Path) -> PathBuf {
        match self {
            Check::Font => PathBuf::from(entry.trim()),
            Check::Image => config_dir.join(entry.trim()),
        }
    }

    fn run(self, p: &Path) -> Result<(), String> {
        match self {
            Check::Font => crate::theme::load_font_file(&p.to_string_lossy()).map(drop),
            Check::Image if p.is_dir() => match crate::newtab::folder_images(p) {
                Ok(v) if v.is_empty() => Err(tr("no images in this folder").into()),
                Ok(_) => Ok(()),
                Err(e) => Err(e.to_string()),
            },
            Check::Image => crate::preview::markdown::images::check(p),
        }
    }
}

pub fn result(ctx: &egui::Context, path: &Path, check: Check) -> Option<Result<(), String>> {
    let p = path.to_path_buf();
    cached(ctx, (p.clone(), check), None, move || {
        std::panic::catch_unwind(|| check.run(&p))
            .unwrap_or_else(|_| Err("the check crashed".into()))
    })
}

const STALE: Duration = Duration::from_secs(5);

struct Entry<V> {
    value: Option<V>,
    version: u64,
    at: Instant,
}

struct Family<K, V> {
    map: FxHashMap<K, Entry<V>>,
    running: bool,
}

impl<K, V> Default for Family<K, V> {
    fn default() -> Self {
        Family {
            map: FxHashMap::default(),
            running: false,
        }
    }
}

type Shared<K, V> = Arc<Mutex<Family<K, V>>>;

pub fn cached<K, V>(
    ctx: &egui::Context,
    key: K,
    version: Option<u64>,
    work: impl FnOnce() -> V + Send + 'static,
) -> Option<V>
where
    K: Hash + Eq + Clone + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    let fam: Shared<K, V> = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Shared<K, V>>(egui::Id::unique("iron-sheets-bg-check"))
            .clone()
    });
    let mut f = fam.lock();
    let shown = f.map.get(&key).and_then(|e| e.value.clone());
    let fresh = f
        .map
        .get(&key)
        .is_some_and(|e| version.is_none_or(|v| v == e.version) && e.at.elapsed() < STALE);
    if fresh || f.running {
        return shown;
    }
    if f.map.len() >= 256 {
        f.map.clear();
    }
    f.running = true;
    drop(f);
    let (fam2, ctx2, vid) = (fam.clone(), ctx.clone(), ctx.viewport_id());
    let spawned = std::thread::Builder::new()
        .name("iron-sheets-bg-check".into())
        .spawn(move || {
            let value = Some(work());
            let mut f = fam2.lock();
            f.map.insert(
                key,
                Entry {
                    value,
                    version: version.unwrap_or(0),
                    at: Instant::now(),
                },
            );
            f.running = false;
            drop(f);
            ctx2.request_repaint_of(vid);
        });
    if spawned.is_err() {
        fam.lock().running = false;
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait<V: Clone + Send + Sync + 'static>(
        ctx: &egui::Context,
        version: Option<u64>,
        v: V,
        until: impl Fn(&Option<V>) -> bool,
    ) -> Option<V> {
        let t = Instant::now();
        loop {
            let got = cached(ctx, "k", version, {
                let v = v.clone();
                move || v
            });
            if until(&got) || t.elapsed() > Duration::from_secs(5) {
                return got;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_new_version_keeps_showing_the_old_value_until_the_new_one_is_ready() {
        let ctx = egui::Context::default();
        assert_eq!(wait(&ctx, Some(1), 1u32, Option::is_some), Some(1));
        assert_eq!(
            cached(&ctx, "k", Some(2), || {
                std::thread::sleep(Duration::from_millis(100));
                2u32
            }),
            Some(1)
        );
        assert_eq!(
            cached(&ctx, "k", Some(3), || 3u32),
            Some(1),
            "one job at a time"
        );
        assert_eq!(wait(&ctx, Some(2), 9u32, |v| *v == Some(2)), Some(2));
    }

    #[test]
    fn an_old_result_is_checked_again() {
        let ctx = egui::Context::default();
        assert_eq!(wait(&ctx, None, 1u32, Option::is_some), Some(1));
        std::thread::sleep(STALE + Duration::from_millis(50));
        assert_eq!(wait(&ctx, None, 2u32, |v| *v == Some(2)), Some(2));
    }
}

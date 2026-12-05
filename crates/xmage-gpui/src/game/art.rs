//! Card art and card data from `xmage-cards`: images come from the Java
//! client's per-set zips (`config.toml` `[cards] images`) and are decoded once,
//! off the UI thread, into GPUI images cached by printing. The card index
//! (`cards.idx`, ~1 s to load in debug) fills in rules text for the preview.
//!
//! Nothing here blocks the UI thread except [`get`] / [`claim`] (a map lookup);
//! [`load`] and [`load_db`] are blocking and run on the background executor.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::RenderImage;
use image::imageops::FilterType;
use image::RgbaImage;
use xmage_cards::{CardDb, CardInfo, ImageStore};

/// Which image to show.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ArtKey {
    /// A card printing (set code + collector number; the name picks the file).
    Card { set: String, number: String, name: String },
    /// A token from `TOK.zip`.
    Token { set: String, name: String, number: u32 },
    /// Face-down cards.
    Back,
}

impl ArtKey {
    /// The key for a `CardView` / `PermanentView` (both carry these fields).
    pub fn of(set: &str, number: &str, name: &str, is_token: bool, image_file_name: &str, image_number: i32, face_down: bool) -> Option<Self> {
        if face_down {
            return Some(ArtKey::Back);
        }
        if set.is_empty() || name.is_empty() {
            return None;
        }
        if is_token {
            let file = if image_file_name.is_empty() { name } else { image_file_name };
            return Some(ArtKey::Token { set: set.to_string(), name: file.to_string(), number: image_number.max(0) as u32 });
        }
        Some(ArtKey::Card { set: set.to_string(), number: number.to_string(), name: name.to_string() })
    }
}

/// A decoded image at two sizes: `small` for the board and hand, `large` for the preview,
/// plus `tapped`: `small` turned 90° clockwise (landscape) for tapped permanents —
/// GPUI can't rotate elements, so the pixels are rotated once at decode time.
#[derive(Clone)]
pub struct Art {
    pub small: Arc<RenderImage>,
    pub large: Arc<RenderImage>,
    pub tapped: Arc<RenderImage>,
}

/// Board/hand cards are at most ~130 px wide; the preview ~250 px. Twice that
/// keeps them sharp on high-DPI screens without holding full-size bitmaps.
const SMALL_W: u32 = 200;
const LARGE_W: u32 = 520;

#[derive(Clone)]
pub enum Status {
    Loading,
    Ready(Art),
    /// No image for it (not downloaded, unknown printing, undecodable).
    Missing,
}

struct Store {
    images: ImageStore,
    cache: Mutex<HashMap<ArtKey, Status>>,
}

fn config() -> &'static xmage_config::Config {
    static CFG: OnceLock<xmage_config::Config> = OnceLock::new();
    CFG.get_or_init(xmage_config::Config::load)
}

fn store() -> &'static Store {
    static S: OnceLock<Store> = OnceLock::new();
    S.get_or_init(|| Store { images: ImageStore::new(config().card_images_dir()), cache: Mutex::new(HashMap::new()) })
}

/// The image for `key` if it has been asked for: `None` = never requested.
pub fn get(key: &ArtKey) -> Option<Status> {
    store().cache.lock().ok()?.get(key).cloned()
}

/// Just the decoded image, if ready.
pub fn ready(key: &ArtKey) -> Option<Art> {
    match get(key)? {
        Status::Ready(a) => Some(a),
        _ => None,
    }
}

/// Mark `key` as loading. `true` when the caller should run [`load`] for it
/// (nobody has asked before), so each image is read and decoded only once.
pub fn claim(key: &ArtKey) -> bool {
    let Ok(mut cache) = store().cache.lock() else { return false };
    if cache.contains_key(key) {
        return false;
    }
    cache.insert(key.clone(), Status::Loading);
    true
}

/// Blocking: read the jpg and decode it. Call off the UI thread, after [`claim`].
pub fn load(key: &ArtKey) -> bool {
    let s = store();
    let bytes = match key {
        ArtKey::Card { set, number, name } => s.images.image_bytes(set, number, name),
        ArtKey::Token { set, name, number } => s.images.token_image_bytes(set, name, *number),
        ArtKey::Back => s.images.card_back(),
    };
    let status = match bytes.as_deref().map(decode) {
        Some(Ok(a)) => Status::Ready(a),
        Some(Err(e)) => {
            tracing::warn!("card image {key:?}: {e}");
            Status::Missing
        }
        None => Status::Missing,
    };
    let ok = matches!(status, Status::Ready(_));
    if let Ok(mut cache) = s.cache.lock() {
        cache.insert(key.clone(), status);
    }
    ok
}

fn decode(bytes: &[u8]) -> Result<Art, image::ImageError> {
    let img = image::load_from_memory(bytes)?.into_rgba8();
    let small = fit(&img, SMALL_W);
    let tapped = image::imageops::rotate90(&small);
    Ok(Art { small: render(small), large: render(fit(&img, LARGE_W)), tapped: render(tapped) })
}

fn fit(img: &RgbaImage, w: u32) -> RgbaImage {
    if img.width() <= w {
        return img.clone();
    }
    let h = (img.height() as u64 * w as u64 / img.width().max(1) as u64).max(1) as u32;
    image::imageops::resize(img, w, h, FilterType::Triangle)
}

/// GPUI wants BGRA.
fn render(mut img: RgbaImage) -> Arc<RenderImage> {
    for px in img.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
}

static DB: OnceLock<Option<CardDb>> = OnceLock::new();

/// Blocking (~1 s in debug): load the card index once. Call off the UI thread.
pub fn load_db() -> Option<&'static CardDb> {
    DB.get_or_init(|| {
        let path = config().cards_index();
        match CardDb::load(&path) {
            Ok(db) => Some(db),
            Err(e) => {
                tracing::warn!("card index {}: {e}", path.display());
                None
            }
        }
    })
    .as_ref()
}

/// The card index, if [`load_db`] has finished.
pub fn db() -> Option<&'static CardDb> {
    DB.get().and_then(Option::as_ref)
}

/// Card data for a printing, falling back to any printing of the name.
pub fn info(set: &str, number: &str, name: &str) -> Option<&'static CardInfo> {
    let db = db()?;
    db.by_set_number(set, number).filter(|c| c.name == name || name.is_empty()).or_else(|| db.find(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert_eq!(ArtKey::of("M10", "189", "Llanowar Elves", false, "", 0, false), Some(ArtKey::Card { set: "M10".into(), number: "189".into(), name: "Llanowar Elves".into() }));
        assert_eq!(ArtKey::of("M10", "189", "Llanowar Elves", false, "", 0, true), Some(ArtKey::Back));
        assert_eq!(ArtKey::of("", "", "", false, "", 0, false), None);
        assert_eq!(ArtKey::of("M10", "", "Goblin Token", true, "Goblin", 2, false), Some(ArtKey::Token { set: "M10".into(), name: "Goblin".into(), number: 2 }));
    }

    /// Reads a real image from the Java client's folder; skipped when it isn't there.
    #[test]
    fn loads_real_art_when_present() {
        let key = ArtKey::Card { set: "M10".into(), number: "189".into(), name: "Llanowar Elves".into() };
        if !store().images.has_set("M10") {
            eprintln!("no M10 images in {}; skipped", store().images.dir().display());
            return;
        }
        assert!(claim(&key));
        assert!(!claim(&key), "claimed twice");
        assert!(load(&key), "Llanowar Elves M10 189 should decode");
        let a = ready(&key).unwrap();
        assert!(a.small.size(0).width.0 as u32 <= SMALL_W);
        assert!(a.large.size(0).width.0 as u32 <= LARGE_W);
        // The tapped variant is the small one turned sideways.
        assert_eq!(a.tapped.size(0).width, a.small.size(0).height);
        assert_eq!(a.tapped.size(0).height, a.small.size(0).width);
        assert!(a.tapped.size(0).width.0 > a.tapped.size(0).height.0, "tapped art is landscape");
    }
}

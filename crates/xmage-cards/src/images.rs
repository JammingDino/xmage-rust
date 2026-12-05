//! Card images from the Java client's image folder.
//!
//! Layout (Mage.Client `CardImageUtils`, "save images to zip" mode, the default):
//! * cards:  `<dir>/<SET>.zip` → `<SET>/<Name>.full.jpg`, or `<SET>/<Name>.<number>.full.jpg`
//!   when the set has several arts of the card ("various art"). In file names `//` becomes
//!   `-`, the characters `\ / : * ? " < > |` are dropped and `*`/`★` in numbers become `star`.
//! * tokens: `<dir>/TOK.zip` → `<SET>/<Name>[ <imageNumber>].full.jpg` (name without " Token").
//! * set `CON` is stored as `COX` (Windows reserved name).
//! * an unzipped `<dir>/<SET>/<file>` folder is used when present.
//! * card back: `<dir>/default/cardback.jpg`.
//!
//! Entry names are matched case-insensitively. Opened archives are cached.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use zip::ZipArchive;

struct Archive {
    zip: Mutex<ZipArchive<BufReader<File>>>,
    /// lower-cased entry name -> entry index
    entries: HashMap<String, usize>,
}

impl Archive {
    fn open(path: &Path) -> Option<Archive> {
        let zip = ZipArchive::new(BufReader::new(File::open(path).ok()?)).ok()?;
        let entries = (0..zip.len())
            .filter_map(|i| zip.name_for_index(i).map(|n| (n.replace('\\', "/").to_lowercase(), i)))
            .collect();
        Some(Archive { zip: Mutex::new(zip), entries })
    }

    fn read(&self, entry: &str) -> Option<Vec<u8>> {
        let i = *self.entries.get(&entry.to_lowercase())?;
        let mut zip = self.zip.lock().ok()?;
        let mut f = zip.by_index(i).ok()?;
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf).ok()?;
        Some(buf)
    }
}

/// Reads card and token images; safe to share between threads.
pub struct ImageStore {
    dir: PathBuf,
    /// archive file stem (upper-case) -> opened archive, `None` when missing/unreadable.
    archives: Mutex<HashMap<String, Option<Arc<Archive>>>>,
}

/// `CardImageUtils.prepareCardNameForFile`: `//` → `-`, drop characters invalid in Windows file names.
pub fn prepare_card_name_for_file(name: &str) -> String {
    name.replace("//", "-").chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect()
}

fn number_for_file(number: &str) -> String {
    number.replace('*', "star").replace('\u{2605}', "star")
}

fn set_for_file(set: &str) -> String {
    let s = set.to_uppercase();
    if s == "CON" {
        "COX".into()
    } else {
        s
    }
}

impl ImageStore {
    /// `dir` is the image root, e.g. the Java client's `plugins/images`.
    pub fn new(images_dir: impl Into<PathBuf>) -> ImageStore {
        ImageStore { dir: images_dir.into(), archives: Mutex::new(HashMap::new()) }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn archive(&self, stem: &str) -> Option<Arc<Archive>> {
        let mut map = self.archives.lock().ok()?;
        map.entry(stem.to_string())
            .or_insert_with(|| Archive::open(&self.dir.join(format!("{stem}.zip"))).map(Arc::new))
            .clone()
    }

    /// Read `<folder>/<file>` from `<archive>.zip`, or from the unzipped folder.
    fn read(&self, archive: &str, folder: &str, file: &str) -> Option<Vec<u8>> {
        let loose = if archive == folder {
            self.dir.join(folder).join(file)
        } else {
            self.dir.join(archive).join(folder).join(file)
        };
        if let Ok(b) = std::fs::read(&loose) {
            return Some(b);
        }
        self.archive(archive)?.read(&format!("{folder}/{file}"))
    }

    /// JPEG bytes for a card printing. Tries `<Name>.<number>.full.jpg` (various-art sets)
    /// and then `<Name>.full.jpg`, so callers don't need to know the set's art layout.
    pub fn image_bytes(&self, set: &str, number: &str, name: &str) -> Option<Vec<u8>> {
        let set = set_for_file(set);
        let name = prepare_card_name_for_file(name);
        if !number.is_empty() {
            let f = format!("{name}.{}.full.jpg", number_for_file(number));
            if let Some(b) = self.read(&set, &set, &f) {
                return Some(b);
            }
        }
        self.read(&set, &set, &format!("{name}.full.jpg"))
    }

    /// JPEG bytes for a token from `TOK.zip`. `image_number` 0 means "no number";
    /// falls back to the un-numbered and the first numbered image.
    pub fn token_image_bytes(&self, set: &str, name: &str, image_number: u32) -> Option<Vec<u8>> {
        let set = set_for_file(set);
        let name = prepare_card_name_for_file(name.strip_suffix(" Token").unwrap_or(name));
        let mut tries = Vec::new();
        if image_number != 0 {
            tries.push(format!("{name} {image_number}.full.jpg"));
        }
        tries.push(format!("{name}.full.jpg"));
        tries.push(format!("{name} 1.full.jpg"));
        tries.iter().find_map(|f| self.read("TOK", &set, f))
    }

    /// The default card back (`default/cardback.jpg`), if downloaded.
    pub fn card_back(&self) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join("default").join("cardback.jpg")).ok()
    }

    /// Whether `<SET>.zip` (or an unzipped `<SET>` folder) exists.
    pub fn has_set(&self, set: &str) -> bool {
        let set = set_for_file(set);
        self.dir.join(&set).is_dir() || self.archive(&set).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names() {
        assert_eq!(prepare_card_name_for_file("Fire // Ice"), "Fire - Ice");
        assert_eq!(prepare_card_name_for_file("Who/What/When"), "WhoWhatWhen");
        assert_eq!(number_for_file("1638*"), "1638star");
        assert_eq!(number_for_file("226\u{2605}"), "226star");
        assert_eq!(set_for_file("con"), "COX");
    }
}

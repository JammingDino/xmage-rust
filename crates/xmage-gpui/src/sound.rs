//! Game sounds: the Java client's `sounds/*.wav`, found next to the card
//! images it already points at (`<mage-client>/plugins/images` →
//! `<mage-client>/sounds`), played with Windows' `PlaySoundW`, so there is no
//! audio dependency. Off with `[table] sounds = false`; silent when the folder
//! is missing.

use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    GameStart,
    Summon,
    Died,
    AddArtifact,
    AddPermanent,
    Attack,
    Block,
    StackNew,
    Skip,
    Won,
    Lost,
}

impl Sound {
    fn file(self) -> &'static str {
        match self {
            Sound::GameStart => "OnGameStart.wav",
            Sound::Summon => "OnSummon.wav",
            Sound::Died => "OnSummon-.wav",
            Sound::AddArtifact => "OnAddArtifact.wav",
            Sound::AddPermanent => "OnAddPermanent.wav",
            Sound::Attack => "OnAttack.wav",
            Sound::Block => "OnBlock.wav",
            Sound::StackNew => "OnStackNew.wav",
            Sound::Skip => "OnSkipButton.wav",
            Sound::Won => "OnPlayerWon.wav",
            Sound::Lost => "OnPlayerLost.wav",
        }
    }
}

fn dir() -> Option<&'static PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let images = xmage_config::Config::load().card_images_dir();
        Some(images.parent()?.parent()?.join("sounds")).filter(|d| d.is_dir())
    })
    .as_ref()
}

/// Play `s` without waiting; a new sound cuts off the one still playing.
pub fn play(s: Sound) {
    if !crate::settings::shared().get().table.sounds {
        return;
    }
    if let Some(d) = dir() {
        play_file(&d.join(s.file()));
    }
}

#[cfg(windows)]
fn play_file(path: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u16, module: *mut core::ffi::c_void, flags: u32) -> i32;
    }
    const SND_ASYNC: u32 = 0x1;
    const SND_NODEFAULT: u32 = 0x2;
    const SND_FILENAME: u32 = 0x2_0000;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is a NUL-terminated path that outlives the call; with SND_ASYNC
    // PlaySoundW copies what it needs before returning.
    unsafe {
        PlaySoundW(wide.as_ptr(), std::ptr::null_mut(), SND_ASYNC | SND_NODEFAULT | SND_FILENAME);
    }
}

#[cfg(not(windows))]
fn play_file(_: &std::path::Path) {}

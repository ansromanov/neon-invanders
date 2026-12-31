//! Settings and the high score: a small text file at home, or local storage in a browser.

use crate::game::Difficulty;

#[derive(Clone, PartialEq, Debug)]
pub struct Save {
    pub high_score: u32,
    pub sound: bool,
    pub music: bool,
    /// 0 to 10.
    pub volume: u32,
    pub show_fps: bool,
    /// Particles, camera shake, flashes and shockwaves.
    pub effects: bool,
    pub difficulty: Difficulty,
}

impl Default for Save {
    fn default() -> Self {
        Self {
            high_score: 0,
            sound: true,
            music: true,
            volume: 7,
            show_fps: false,
            effects: true,
            difficulty: Difficulty::Normal,
        }
    }
}

impl Save {
    pub fn load() -> Self {
        read().map(|text| Self::parse(&text)).unwrap_or_default()
    }

    /// The game goes on when this fails, for example in a private browser window.
    pub fn store(&self) {
        if let Err(e) = write(&self.to_text()) {
            log::warn!("cannot save: {e}");
        }
    }

    fn to_text(&self) -> String {
        let Self { high_score, sound, music, volume, show_fps, effects, difficulty } = self;
        format!(
            "high_score={high_score}\nsound={sound}\nmusic={music}\nvolume={volume}\n\
             show_fps={show_fps}\neffects={effects}\ndifficulty={difficulty:?}\n"
        )
    }

    /// Unknown keys and broken values are skipped, so an old or damaged file still loads.
    fn parse(text: &str) -> Self {
        fn set<T: std::str::FromStr>(field: &mut T, value: &str) {
            if let Ok(value) = value.parse() {
                *field = value;
            }
        }
        let mut save = Self::default();
        for (key, value) in text.lines().filter_map(|line| line.trim().split_once('=')) {
            match key {
                "high_score" => set(&mut save.high_score, value),
                "sound" => set(&mut save.sound, value),
                "music" => set(&mut save.music, value),
                "volume" => set(&mut save.volume, value),
                "show_fps" => set(&mut save.show_fps, value),
                "effects" => set(&mut save.effects, value),
                "difficulty" => {
                    let all = [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard];
                    if let Some(d) = all.into_iter().find(|d| format!("{d:?}") == value) {
                        save.difficulty = d;
                    }
                }
                _ => {}
            }
        }
        save.volume = save.volume.min(10);
        save
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn path() -> Option<std::path::PathBuf> {
    Some(std::env::home_dir()?.join(".neon-invaders"))
}

#[cfg(not(target_arch = "wasm32"))]
fn read() -> Option<String> {
    std::fs::read_to_string(path()?).ok()
}

#[cfg(not(target_arch = "wasm32"))]
fn write(text: &str) -> Result<(), String> {
    let path = path().ok_or("no home directory")?;
    std::fs::write(path, text).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

#[cfg(target_arch = "wasm32")]
fn read() -> Option<String> {
    storage()?.get_item("neon-invaders").ok()?
}

#[cfg(target_arch = "wasm32")]
fn write(text: &str) -> Result<(), String> {
    let storage = storage().ok_or("no local storage")?;
    storage.set_item("neon-invaders", text).map_err(|e| format!("{e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let save = Save {
            high_score: 12345,
            sound: false,
            music: false,
            volume: 3,
            show_fps: true,
            effects: false,
            difficulty: Difficulty::Hard,
        };
        assert_eq!(Save::parse(&save.to_text()), save);
    }

    #[test]
    fn damaged_file_keeps_defaults() {
        let save = Save::parse("high_score=-5\nvolume=99\nnonsense\ndifficulty=Insane\n\u{0}=");
        assert_eq!(save, Save { volume: 10, ..Save::default() });
    }
}

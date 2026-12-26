//! Indonesian and English, side by side where the text is used.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub enum Lang {
    #[default]
    Auto,
    Id,
    En,
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    let value = match lang {
        Lang::Id => 1,
        Lang::En => 2,
        Lang::Auto => system(),
    };
    CURRENT.store(value, Ordering::Relaxed);
}

fn system() -> u8 {
    let name = std::env::var("ZINRUSTIN_LANG")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(sys_locale::get_locale)
        .unwrap_or_default()
        .to_lowercase();
    if name.starts_with("id") || name.starts_with("in-") || name.starts_with("in_") {
        1
    } else {
        2
    }
}

pub fn is_indonesian() -> bool {
    let mut value = CURRENT.load(Ordering::Relaxed);
    if value == 0 {
        value = system();
        CURRENT.store(value, Ordering::Relaxed);
    }
    value == 1
}

/// The Indonesian or the English text, by the chosen language.
pub fn tr(id: &'static str, en: &'static str) -> &'static str {
    if is_indonesian() {
        id
    } else {
        en
    }
}

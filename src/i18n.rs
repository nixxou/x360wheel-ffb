//! Langue de l'interface : anglais par défaut, français en option.
//!
//! Chaque texte est écrit dans les deux langues à l'endroit où il sert :
//! `tr!("English", "Français")`, ou `trf!("{n} wheels", "{n} volants")` pour un texte formaté.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Language {
    #[default]
    English,
    French,
}

static FRENCH: AtomicBool = AtomicBool::new(false);

pub fn set(lang: Language) {
    FRENCH.store(lang == Language::French, Ordering::Relaxed);
}

pub fn is_fr() -> bool {
    FRENCH.load(Ordering::Relaxed)
}

#[macro_export]
macro_rules! tr {
    ($en:expr, $fr:expr $(,)?) => {
        if $crate::i18n::is_fr() { $fr } else { $en }
    };
}

#[macro_export]
macro_rules! trf {
    ($en:literal, $fr:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_fr() { format!($fr $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}

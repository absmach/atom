//! What a UI can be made to look like: palettes, fonts and layouts to pick
//! from. The palettes and fonts are data, `looks/*.json`.

use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Colors {
    pub primary: String,
    pub accent: String,
    pub background: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Palette {
    pub label: String,
    pub colors: Colors,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Font {
    pub label: String,
    pub heading: String,
    pub body: String,
    /// As CSS has it, for whoever has not the font.
    pub stack: String,
}

pub static PALETTES: LazyLock<Vec<Palette>> =
    LazyLock::new(|| read(include_str!("looks/palettes.json")));
pub static FONTS: LazyLock<Vec<Font>> = LazyLock::new(|| read(include_str!("looks/fonts.json")));

fn read<T: serde::de::DeserializeOwned>(json: &str) -> Vec<T> {
    serde_json::from_str(json).expect("a catalogue of looks that Proton ships")
}

pub struct Layout {
    pub label: &'static str,
    /// When it fits, for whoever chooses.
    pub hint: &'static str,
    /// What to build, for whoever builds.
    pub says: &'static str,
}

/// How the app's screens are put together.
pub const LAYOUTS: [Layout; 9] = [
    Layout {
        label: "Sidebar",
        hint: "Tools and workspaces with many parts",
        says: "a navigation sidebar on the left and the working area beside it",
    },
    Layout {
        label: "Top navigation",
        hint: "A few main pages, linked across the top",
        says: "a bar of navigation across the top, with each page's content below it",
    },
    Layout {
        label: "Dashboard",
        hint: "Key numbers and recent activity first",
        says: "an overview first: a row of key figures the person may see, then what is recent, \
               each leading to its list",
    },
    Layout {
        label: "List and detail",
        hint: "Pick an item, see it beside the list",
        says: "a list on one side and the selected item's detail beside it",
    },
    Layout {
        label: "Cards",
        hint: "Browse items as a grid",
        says: "a searchable grid of cards, each opening its own page",
    },
    Layout {
        label: "Board",
        hint: "Work moving through stages",
        says: "a column for each stage, with cards that move between them, for what has a state \
               that changes",
    },
    Layout {
        label: "Calendar",
        hint: "Bookings, events and schedules",
        says: "a week or month calendar as the main view of what has a time, with the selected \
               day's entries beside it",
    },
    Layout {
        label: "Inbox",
        hint: "Messages and conversations",
        says: "three panes like an email client: folders or states, a list, and the open \
               conversation with a reply box",
    },
    Layout {
        label: "Feed",
        hint: "Posts or updates in one column",
        says: "one centred column, newest first, with a box to write at the top",
    },
];

/// How light a `#rrggbb` is, as WCAG has it; nothing for what is not one.
fn light(color: &str) -> Option<f64> {
    let hex = color.strip_prefix('#').filter(|h| h.len() == 6)?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |i: usize| {
        let c = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0)) / 255.;
        match c <= 0.04045 {
            true => c / 12.92,
            false => ((c + 0.055) / 1.055).powf(2.4),
        }
    };
    Some(0.2126 * part(0) + 0.7152 * part(2) + 0.0722 * part(4))
}

impl Colors {
    /// Whether they are colors, and the text can be read on the background.
    pub fn readable(&self) -> bool {
        let all = [&self.primary, &self.accent, &self.background, &self.text];
        let [Some(_), Some(_), Some(b), Some(t)] = all.map(|c| light(c)) else {
            return false;
        };
        (b.max(t) + 0.05) / (b.min(t) + 0.05) >= 4.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_palette_offered_can_be_read() {
        assert!(PALETTES.len() >= 12 && FONTS.len() >= 12);
        for p in PALETTES.iter() {
            assert!(p.colors.readable(), "{}", p.label);
        }
        let mut c = PALETTES[0].colors.clone();
        c.text = c.background.clone();
        assert!(!c.readable());
        c.text = "black".into();
        assert!(!c.readable());
    }
}

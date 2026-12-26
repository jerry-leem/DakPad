use crate::{document::Document, storage::Store};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Mutex, time::Instant};

#[derive(Clone, Copy, Default, Deserialize, Serialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    #[default]
    Yellow,
    Green,
    Blue,
    Pink,
    Purple,
    Gray,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Note {
    pub text: String,
    #[serde(skip)]
    pub disk: Option<Document>,
    #[serde(skip)]
    pub conflict: Option<Document>,
    #[serde(skip)]
    pub dirty: Option<Instant>,
    #[serde(skip)]
    pub composing: bool,
    #[serde(default)]
    pub color: Color,
    pub position: Option<(i32, i32)>,
    pub width: f64,
    pub height: f64,
    pub folded: bool,
    pub pinned: bool,
    pub visible: bool,
    #[serde(default)]
    pub content_hidden: bool,
    /// The note file is encrypted on disk (`.age`). The passphrase itself is
    /// never stored here; it lives only in `Store::passphrases` while unlocked.
    #[serde(default)]
    pub encrypted: bool,
    #[serde(skip, default = "opened")]
    pub opened: bool,
}

fn opened() -> bool {
    true
}

impl Default for Note {
    fn default() -> Self {
        Self {
            text: String::new(),
            disk: None,
            conflict: None,
            dirty: None,
            composing: false,
            color: Color::Yellow,
            position: None,
            width: 340.,
            height: 280.,
            folded: false,
            pinned: false,
            visible: true,
            content_hidden: false,
            encrypted: false,
            opened: true,
        }
    }
}

impl Note {
    pub fn readonly(&self) -> bool {
        self.conflict.is_some()
            || self
                .disk
                .as_ref()
                .is_some_and(|d| d.meta.is_null() || d.meta["readonly"].as_bool() == Some(true))
    }

    pub fn width(&self, side: f64) -> f64 {
        if self.folded {
            side
        } else {
            self.width
        }
    }

    pub fn height(&self, side: f64) -> f64 {
        if self.folded {
            side
        } else {
            self.height
        }
    }

    pub fn resize(&mut self, width: f64, height: f64) {
        if !self.folded && height >= 120. && width >= 220. {
            self.width = width;
            self.height = height;
        }
    }
}

pub struct Desktop {
    pub notes: Mutex<BTreeMap<String, Note>>,
    pub settings: Mutex<crate::settings::Settings>,
    pub wayland: bool,
    pub opening: Mutex<BTreeMap<String, Instant>>,
    pub store: Option<Mutex<Store>>,
}

impl Desktop {
    pub fn load(
        mut store: Option<Store>,
        settings: crate::settings::Settings,
    ) -> anyhow::Result<Self> {
        let mut notes = BTreeMap::new();
        if let Some(store) = &mut store {
            store.start(&mut notes)?;
        } else {
            for i in 0..30 {
                notes.insert(
                    format!("note-{i:02}"),
                    Note {
                        text: format!("DakPad {i:02}"),
                        folded: i >= 10,
                        ..Note::default()
                    },
                );
            }
        }
        Ok(Self {
            notes: Mutex::new(notes),
            settings: Mutex::new(settings),
            wayland: cfg!(target_os = "linux")
                && (std::env::var("GDK_BACKEND").is_ok_and(|b| b == "wayland")
                    || (std::env::var_os("WAYLAND_DISPLAY").is_some()
                        && std::env::var("GDK_BACKEND").as_deref() != Ok("x11"))),
            opening: Mutex::default(),
            store: store.map(Mutex::new),
        })
    }

    pub fn save(&self, only: Option<&str>) -> std::io::Result<()> {
        if let Some(store) = &self.store {
            let mut notes = self.notes.lock().unwrap();
            let store = store.lock().unwrap();
            for (id, note) in notes.iter_mut() {
                if only.is_some_and(|key| key != id) {
                    continue;
                }
                note.composing = false;
                store.flush(id, note).map_err(std::io::Error::other)?;
            }
        }
        Ok(())
    }
}

pub fn clamp_position(
    (x, y): (i32, i32),
    width: i32,
    height: i32,
    areas: &[(i32, i32, i32, i32)],
) -> Option<(i32, i32)> {
    let &(left, top, w, h) = areas
        .iter()
        .find(|&&(l, t, w, h)| x >= l && y >= t && x < l + w && y < t + h)
        .or_else(|| areas.first())?;
    Some((
        x.clamp(left, left + (w - width).max(0)),
        y.clamp(top, top + (h - height).max(0)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fold_preserves_expanded_size() {
        let mut note = Note::default();
        note.resize(410., 315.);
        note.folded = true;
        note.resize(410., 20.);
        assert_eq!((note.width(20.), note.height(20.)), (20., 20.));
        note.folded = false;
        note.resize(410., 20.);
        assert_eq!((note.width(20.), note.height(20.)), (410., 315.));
    }

    #[test]
    fn restore_tile_after_restart() {
        let note = Note {
            text: "가나다".into(),
            color: Color::Purple,
            folded: true,
            pinned: true,
            position: Some((-480, 45)),
            ..Note::default()
        };
        let restored: Note = serde_json::from_slice(&serde_json::to_vec(&note).unwrap()).unwrap();
        assert_eq!(restored.color, Color::Purple);
        assert_eq!(restored.position, note.position);
        assert_eq!(restored.text, note.text);
        assert!(restored.pinned && restored.folded);
    }

    #[test]
    fn restore_on_remaining_display() {
        let displays = [(0, 40, 1440, 860), (-1920, 0, 1920, 1080)];
        assert_eq!(
            clamp_position((-320, 20), 300, 250, &displays),
            Some((-320, 20))
        );
        assert_eq!(
            clamp_position((-320, 20), 300, 250, &displays[..1]),
            Some((0, 40))
        );
        assert_eq!(
            clamp_position((1700, 890), 300, 250, &displays[..1]),
            Some((1140, 650))
        );
    }
}

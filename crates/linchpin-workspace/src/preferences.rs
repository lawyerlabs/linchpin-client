//! App/task presentation values, persisted by Craft's existing settings store.
//! Craft owns platform paths, bounded reads, atomic saves, backups and concurrent merge.
use craft_settings::{Location, Settings, SettingsStore};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanePreferences {
    pub open: [bool; 2],
    /// Preferred widths in body-text units. None follows the resolved dock-column token.
    pub widths: [Option<f32>; 2],
}

impl Default for PanePreferences {
    fn default() -> Self {
        Self { open: [true, true], widths: [None, None] }
    }
}

impl PanePreferences {
    fn valid(self) -> bool {
        self.widths.into_iter().flatten().all(|width| width.is_finite() && (12.0..=80.0).contains(&width))
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct StoredPane {
    open: [bool; 2],
    /// TOML has no null array members; zero means follow the theme's default.
    widths: [f32; 2],
}
impl Default for StoredPane {
    fn default() -> Self {
        Self { open: [true, true], widths: [0.0, 0.0] }
    }
}
impl StoredPane {
    fn preferences(self) -> PanePreferences {
        PanePreferences { open: self.open, widths: self.widths.map(|width| (width != 0.0).then_some(width)) }
    }
}

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct LayoutFile {
    tasks: BTreeMap<String, StoredPane>,
}
impl Settings for LayoutFile {
    const APP_ID: &'static str = "linchpin-workspace";
    const SCHEMA_VERSION: u32 = 1;
}

pub struct LayoutStore {
    app: &'static str,
    store: SettingsStore<LayoutFile>,
    saved: BTreeMap<String, StoredPane>,
}

impl LayoutStore {
    /// Isolated location for tests/tools. Normal apps use load_for_app.
    pub fn load(directory: PathBuf) -> io::Result<Self> {
        Self::open("test", Location::Dir(directory))
    }

    fn open(app: &'static str, location: Location) -> io::Result<Self> {
        let (store, report) = SettingsStore::<LayoutFile>::open(location);
        if report.has_problems()
            || report.warning.is_some()
            || store.get().tasks.len() > 32
            || !store.get().tasks.values().all(|value| value.preferences().valid())
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "layout preferences unavailable"));
        }
        let saved = store.get().tasks.clone();
        Ok(Self { app, store, saved })
    }

    fn key(&self, task: &str) -> String {
        format!("{}/{}", self.app, task)
    }

    pub fn get(&self, task: &str) -> PanePreferences {
        self.store.get().tasks.get(&self.key(task)).copied().unwrap_or_default().preferences()
    }

    pub fn save(&mut self, task: &str, preferences: PanePreferences) -> io::Result<()> {
        if !preferences.valid() || task.len() > 64 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid layout preferences"));
        }
        let key = self.key(task);
        let value = StoredPane { open: preferences.open, widths: preferences.widths.map(|width| width.unwrap_or(0.0)) };
        if self.saved.get(&key) == Some(&value) {
            return Ok(());
        }
        self.store.update(|file| {
            file.tasks.insert(key.clone(), value);
        });
        self.store.flush().map_err(|_| io::Error::other("layout preferences could not be saved"))?;
        self.saved.insert(key, value);
        Ok(())
    }
}

pub fn load_for_app(app: &'static str) -> io::Result<LayoutStore> {
    LayoutStore::open(app, Location::Auto)
}

//! Local, best-effort audit of WAD writes. Never use it as the recovery record.
use super::restore::{RecordKey, RestoreRun};
use super::{AppliedModEntry, PatchedSlotBackup, ReplacedWadBackup};
use crate::files::{norm_path, write_atomic};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const FILE: &str = "wad_history.json";
const LIMIT: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Applied,
    Stock,
    Restored,
    Skipped,
    Pending,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Session {
    id: String,
    changed: BTreeSet<String>,
    restored: BTreeSet<String>,
    stock: BTreeSet<String>,
    skipped: BTreeSet<String>,
    pending: BTreeSet<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Event {
    at_unix: u64,
    mod_name: String,
    action: Action,
    pub(crate) files: BTreeSet<String>,
    // Store the full report on the first event so the history limit never splits it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<Session>,
}

pub(crate) fn read(dir: &Path) -> io::Result<Vec<Event>> {
    match std::fs::read(dir.join(FILE)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn label(value: &str) -> String {
    value.rsplit(['/', '\\']).next().unwrap_or_default().chars().filter(|c| !c.is_control()).take(160).collect()
}

// Preserve the WAD's identity under DATA/FINAL without recording local directories.
fn wad_label(value: &str) -> String {
    let path = value.replace('\\', "/");
    const PREFIX: &str = "DATA/FINAL/";
    if path.get(..PREFIX.len()).is_some_and(|p| p.eq_ignore_ascii_case(PREFIX)) {
        let rel = &path[PREFIX.len()..];
        if rel
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.contains(':') && !part.contains(char::is_control))
        {
            return rel.to_owned();
        }
    }
    label(value)
}

// The same file may have several records. Show the least successful outcome for each mod and WAD.
#[derive(Default)]
struct Changes(BTreeMap<(String, String), Action>);

impl Changes {
    fn add(&mut self, name: &str, file: &str, action: Action) {
        let file = wad_label(file);
        if file.to_ascii_lowercase().ends_with(".wad.client") {
            self.0.entry((label(name), file)).and_modify(|v| *v = (*v).max(action)).or_insert(action);
        }
    }

    fn save(self, dir: &Path, mut session: Option<Session>) {
        if self.0.is_empty() {
            return;
        }
        // All callers already serialize writes to the same installation.
        let append = || -> anyhow::Result<()> {
            let mut groups = BTreeMap::<_, BTreeSet<String>>::new();
            for ((name, file), action) in self.0 {
                groups.entry((name, action)).or_default().insert(file);
            }
            let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
            let at_unix = now.as_secs();
            if let Some(report) = &mut session {
                report.id = now.as_nanos().to_string();
            }
            let events: Vec<_> = groups
                .into_iter()
                .rev()
                .map(|((mod_name, action), files)| Event { at_unix, mod_name, action, files, session: session.take() })
                .chain(read(dir)?)
                .take(LIMIT)
                .collect();
            write_atomic(&dir.join(FILE), &serde_json::to_vec(&events)?)
        };
        if append().is_err() {
            crate::log::warn("Não foi possível atualizar o histórico local de alterações.");
        }
    }
}

#[test]
fn history_distinguishes_nested_wads_without_local_directories() {
    assert_eq!(wad_label(r"data\final\Champions\Briar.wad.client"), "Champions/Briar.wad.client");
    assert_eq!(wad_label("DATA/FINAL/Maps/Shipping/Map11.wad.client"), "Maps/Shipping/Map11.wad.client");
    assert_eq!(wad_label("DATA/FINAL/../private/a.wad.client"), "a.wad.client");
    assert_eq!(wad_label(r"C:\private\a.wad.client"), "a.wad.client");
}

pub(super) fn applied<'a>(dir: &Path, name: &str, files: impl Iterator<Item = &'a str>) {
    let mut changes = Changes::default();
    for file in files {
        changes.add(name, file, Action::Applied);
    }
    changes.save(dir, None);
}

pub(super) fn restoration(
    dir: &Path,
    mods: &[AppliedModEntry],
    wads: &[ReplacedWadBackup],
    slots: &[PatchedSlotBackup],
    run: &RestoreRun,
) {
    let mut changes = Changes::default();
    let mut report = Session::default();
    let mut outcomes = BTreeMap::new();
    let names: BTreeMap<_, _> = mods.iter().map(|m| (norm_path(&m.mod_path), m.mod_name.as_str())).collect();
    let mut record = |owner: &str, file: &str, key: RecordKey, pending: bool| {
        let name = match mods {
            [single] if owner.is_empty() => single.mod_name.as_str(),
            _ => names.get(&norm_path(owner)).copied().unwrap_or("Mod não identificado"),
        };
        let action = if pending {
            Action::Pending
        } else if run.skipped.contains(&key) {
            Action::Skipped
        } else if run.already_stock.contains(&key) {
            Action::Stock
        } else {
            Action::Restored
        };
        changes.add(name, file, action);
        let file = wad_label(file);
        if file.to_ascii_lowercase().ends_with(".wad.client") {
            let (label, result) = outcomes.entry(norm_path(&file)).or_insert((file, action));
            *result = (*result).max(action);
            // Quarantined WADs are both untouched and pending verification.
            if run.skipped.contains(&key) {
                report.skipped.insert(label.clone());
            }
        }
    };
    for (i, w) in wads.iter().enumerate() {
        let key = RecordKey::of_wad(w, i);
        if !w.owner_mod.is_empty() || w.piggyback.is_empty() {
            record(&w.owner_mod, &w.target_rel, key, run.keep_wads[i]);
        }
        for slot in &w.piggyback {
            record(&slot.owner_mod, &w.target_rel, key, run.keep_wads[i]);
        }
    }
    for (i, s) in slots.iter().enumerate() {
        record(&s.owner_mod, &s.target_rel, RecordKey::of_slot(s, i), run.keep_slots[i]);
    }
    for (file, action) in outcomes.into_values() {
        report.changed.insert(file.clone());
        match action {
            Action::Pending => report.pending.insert(file),
            Action::Skipped => report.skipped.insert(file),
            Action::Stock => report.stock.insert(file),
            Action::Restored => report.restored.insert(file),
            Action::Applied => unreachable!(),
        };
    }
    changes.save(dir, Some(report));
}

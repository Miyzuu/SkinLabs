//! Logical quarantine. Active state owns the backups. Never write to paths from this manifest.
use super::restore::{restore_records_checked, RecordKey, RestoreRun};
use super::{PatchedSlotBackup, ReplacedWadBackup};
use crate::files::write_atomic;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Default, Serialize, Deserialize)]
struct Quarantine {
    replaced_wads: Vec<ReplacedWadBackup>,
    patched_slots: Vec<PatchedSlotBackup>,
}

fn wad_id(w: &ReplacedWadBackup) -> (&str, &str, u64) {
    (&w.target_rel, &w.backup_path, w.seq)
}

fn slot_id(s: &PatchedSlotBackup) -> (&str, u64, &str, u64, u64) {
    (&s.target_rel, s.slot_offset, &s.backup_chunk_path, s.backup_offset, s.seq)
}

fn read(path: &Path) -> Result<Quarantine> {
    match fs::read(path) {
        Ok(data) => serde_json::from_slice(&data).context("Invalid quarantine.json. Backups preserved."),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Quarantine::default()),
        Err(e) => Err(e).context("Cannot read quarantine.json. Backups preserved."),
    }
}

/// What is in quarantine, to look at the game files only: they are never written from it.
pub(super) fn records(dir: &Path) -> Result<(Vec<ReplacedWadBackup>, Vec<PatchedSlotBackup>)> {
    let pending = read(&dir.join("quarantine.json"))?;
    Ok((pending.replaced_wads, pending.patched_slots))
}

pub(super) fn restore_records(
    dir: &Path,
    game: &Path,
    wads: &[ReplacedWadBackup],
    slots: &[PatchedSlotBackup],
) -> Result<RestoreRun> {
    let path = dir.join("quarantine.json");
    let mut pending = read(&path)?;

    // List indices change after partial removals. Match the original backup and its byte range.
    let mut previous = HashSet::new();
    if !pending.replaced_wads.is_empty() {
        let keys: HashMap<_, _> = wads.iter().enumerate().map(|(i, w)| (wad_id(w), RecordKey::of_wad(w, i))).collect();
        pending.replaced_wads.retain(|w| {
            let Some(key) = keys.get(&wad_id(w)) else { return true };
            previous.insert(*key);
            false
        });
    }
    if !pending.patched_slots.is_empty() {
        let keys: HashMap<_, _> =
            slots.iter().enumerate().map(|(i, s)| (slot_id(s), RecordKey::of_slot(s, i))).collect();
        pending.patched_slots.retain(|s| {
            let Some(key) = keys.get(&slot_id(s)) else { return true };
            previous.insert(*key);
            false
        });
    }
    let run = restore_records_checked(game, wads, slots, &previous);
    if previous.is_empty() && run.skipped.is_empty() {
        return Ok(run);
    }
    previous.extend(&run.skipped);
    for (i, w) in wads.iter().enumerate() {
        if run.keep_wads[i] && previous.contains(&RecordKey::of_wad(w, i)) {
            pending.replaced_wads.push(w.clone());
        }
    }
    for (i, s) in slots.iter().enumerate() {
        if run.keep_slots[i] && previous.contains(&RecordKey::of_slot(s, i)) {
            pending.patched_slots.push(s.clone());
        }
    }
    // Commit before allowing either caller to discard state or delete any backup.
    if pending.replaced_wads.is_empty() && pending.patched_slots.is_empty() {
        fs::remove_file(path)?;
    } else {
        write_atomic(&path, &serde_json::to_vec(&pending)?)?;
    }
    Ok(run)
}

//! Taking mods off the game again: all of them, or one from the middle of the stack.

use super::container::{read_at, sha256_bytes, wad_layout};
use super::quarantine::restore_records;
use super::restore::{RecordKey, RestoreRun};
use super::schema::{state_file, write_state};
use super::*;
use crate::files::norm_path;
use crate::formats::wad;
use anyhow::{bail, ensure, Context, Result};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Refuse to restore when the League folder the mods were applied to is gone (e.g. an unplugged
/// drive): every target would read as missing and every backup would be dropped.
fn ensure_game_reachable(state: &ActiveState, state_dir: &Path) -> Result<()> {
    if Path::new(&state.game_dir).join("DATA").join("FINAL").is_dir() {
        return Ok(());
    }
    bail!(
        "The League folder the mods were applied to ({}) cannot be found: nothing was restored and every backup in {} is kept. \
         Reconnect that folder, or repair the game in the Riot client and delete {}.",
        state.game_dir,
        state_dir.join("backups").display(),
        state_file(state_dir).display()
    )
}

/// Replace the mod list of `state` (and the legacy single-mod fields derived from it).
fn set_mods(state: &mut ActiveState, mods: Vec<AppliedModEntry>) {
    state.mod_name = joined_names(&mods);
    if let Some(first) = mods.first() {
        state.mod_path = first.mod_path.clone();
        state.champion = first.champion.clone();
        state.skin_id = first.skin_id;
    }
    state.applied_mods = mods;
}

/// The state after a full restore that failed for some records: only those records, and the mods
/// that own them (all mods when a record has no owner tag). Their apply records are dropped: they
/// are only partly on disk now, so the GUI never takes them for applied as planned.
fn keep_failed(mut state: ActiveState, run: &RestoreRun) -> ActiveState {
    let mut k = run.keep_wads.iter();
    state.replaced_wads.retain(|_| *k.next().unwrap_or(&false));
    let mut k = run.keep_slots.iter();
    state.patched_slots.retain(|_| *k.next().unwrap_or(&false));
    let owners: HashSet<String> = state
        .replaced_wads
        .iter()
        .map(|r| norm_path(&r.owner_mod))
        .chain(state.patched_slots.iter().map(|p| norm_path(&p.owner_mod)))
        .collect();
    let mods: Vec<AppliedModEntry> =
        state.mods_list().into_iter().filter(|m| owners.contains(&norm_path(&m.mod_path))).collect();
    if !owners.contains("") && !mods.is_empty() {
        set_mods(&mut state, mods);
    }
    state.applied_records.clear();
    let kept: HashSet<String> = state.mods_list().iter().map(|m| norm_path(&m.mod_path)).collect();
    state.skipped_files.retain(|k, _| kept.contains(k));
    state
}

/// Restore independent records and delete the state only on full success. Unknown contents
/// are left untouched. Unresolved records and their backups stay pending for verification.
pub fn restore_all(state_dir: &Path) -> Result<Vec<String>> {
    let Some(state) = load_state(state_dir)? else {
        println!("No restoration records found. Game integrity was not checked.");
        return Ok(Vec::new());
    };
    if is_league_running() {
        bail!("League of Legends.exe is currently running! Close the game before restoring.");
    }
    ensure_game_reachable(&state, state_dir)?;
    let st_path = state_file(state_dir);
    let run = restore_records(state_dir, Path::new(&state.game_dir), &state.replaced_wads, &state.patched_slots)?;
    history::restoration(state_dir, &state.mods_list(), &state.replaced_wads, &state.patched_slots, &run);
    if run.failures.is_empty() {
        fs::remove_file(&st_path)?;
        run.drop_obsolete(None);
    } else {
        let remaining = keep_failed(state, &run);
        write_state(&st_path, &remaining)?;
        run.drop_obsolete(Some(&remaining));
    }
    let res = run.result();
    match &res {
        Ok(_) => println!("Restoration finished for the recorded changes only."),
        Err(_) => println!("Restore incomplete: some files could not be restored (see the error)."),
    }
    res
}

/// After the user repaired League: restore what still can be, then set aside the records of files the
/// Riot Client replaced, which no backup fits any more. Refused while a file may still hold what a mod wrote,
/// or is damaged. The records and backups are moved to a folder of their own, never deleted.
/// `game_dir`, of the settings, is where to look when League moved, or when only the quarantine is left.
pub(crate) fn set_aside_after_repair(state_dir: &Path, game_dir: &str) -> Result<()> {
    let restored = restore_all(state_dir);
    let pending = [state_dir.join("quarantine.json"), state_file(state_dir)];
    if !pending.iter().any(|f| f.exists()) {
        return Ok(());
    }
    let (mut wads, mut slots) = super::quarantine::records(state_dir)?;
    let installed = |dir: &str| Path::new(dir).join("DATA").join("FINAL").is_dir();
    let mut game = game_dir.to_string();
    if let Some(state) = load_state(state_dir)? {
        if installed(&state.game_dir) {
            game = state.game_dir;
        }
        wads.extend(state.replaced_wads);
        slots.extend(state.patched_slots);
    }
    ensure!(installed(&game), "The League folder ({game}) cannot be found");
    ensure_not_ours(Path::new(&game), &wads, &slots).with_context(|| match restored {
        Err(e) => format!("{e:#}"),
        Ok(_) => "restore incomplete".into(),
    })?;
    let aside = state_dir.join(format!("reparado-{}", SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis()));
    fs::create_dir(&aside)?;
    // The state goes last: until then, everything can be tried again.
    for file in [state_dir.join("backups")].iter().chain(&pending).filter(|f| f.exists()) {
        fs::rename(file, aside.join(file.file_name().context("no name")?))
            .with_context(|| format!("cannot set aside {}", file.display()))?;
    }
    Ok(())
}

/// Every recorded file is a whole WAD again, without what a mod wrote. A write that was cut short matches no
/// checksum, but leaves the layout as it was: such a file was not replaced either. A file that is gone holds
/// nothing: a patch or another language of the game may do without it.
fn ensure_not_ours(game: &Path, wads: &[ReplacedWadBackup], slots: &[PatchedSlotBackup]) -> Result<()> {
    const UNKNOWN: &str = "cannot be verified: its record is of an older version. Repair League, then delete";
    let mut layouts: HashMap<&str, String> = HashMap::new();
    for rel in wads.iter().map(|r| &r.target_rel).chain(slots.iter().map(|p| &p.target_rel)) {
        if layouts.contains_key(rel.as_str()) {
            continue;
        }
        let path = game.join(rel);
        if !path.try_exists()? {
            continue;
        }
        let len = fs::metadata(&path)?.len();
        let toc = wad::read_toc(&path).with_context(|| format!("{rel} is damaged"))?;
        ensure!(toc.iter().all(|e| e.off as u64 + e.csz as u64 <= len), "{rel} is truncated");
        layouts.insert(rel, wad_layout(&path)?);
    }
    for rw in wads {
        let rel = &rw.target_rel;
        let Some(layout) = layouts.get(rel.as_str()) else { continue };
        let sha = sha256_file(&game.join(rel))?;
        if sha == rw.orig_sha256 {
            continue;
        }
        ensure!(!rw.ours_sha(&sha) && rw.built_layout != *layout, "{rel} still holds a mod");
        let known = !(rw.built_layout.is_empty() && rw.built_sha256.is_empty());
        ensure!(known, "{rel} {UNKNOWN} active_state.json and quarantine.json");
    }
    for ps in slots {
        let rel = &ps.target_rel;
        let Some(layout) = layouts.get(rel.as_str()) else { continue };
        let mut file = File::open(game.join(rel))?;
        let end = ps.slot_offset.checked_add(ps.slot_csz as u64).context("invalid slot range")?;
        if end > file.metadata()?.len() {
            continue;
        }
        let sha = sha256_bytes(&read_at(&mut file, ps.slot_offset, ps.slot_csz)?);
        ensure!(sha != ps.written_sha256, "{rel} still holds a mod");
        // Of a slot written twice, only the first backup is of the game.
        let same =
            |o: &&PatchedSlotBackup| norm_path(&o.target_rel) == norm_path(rel) && o.slot_offset == ps.slot_offset;
        if slots.iter().filter(same).any(|o| o.orig_chunk_sha256 == sha) {
            continue;
        }
        ensure!(ps.wad_layout != *layout, "{rel} still holds a part of a mod");
        let known = !(ps.wad_layout.is_empty() && ps.written_sha256.is_empty());
        ensure!(known, "{rel} {UNKNOWN} active_state.json and quarantine.json");
    }
    Ok(())
}

/// Whether a record of the mod `owns` matches was followed, on the same WAD, by another mod's
/// record that depends on its bytes: a container mounted over a WAD it patched in place, a slot
/// patched in a WAD whose container it mounted, or the same slot patched again. Such a mod cannot
/// be unwound alone (the later record's backup holds its bytes).
fn entangled_with_later_mods(state: &ActiveState, owns: &dyn Fn(&str) -> bool) -> bool {
    struct Record {
        key: RecordKey,
        /// `None`: the whole WAD.
        slot: Option<u64>,
        mine: bool,
    }
    let mut by_wad: HashMap<String, Vec<Record>> = HashMap::new();
    for (i, rw) in state.replaced_wads.iter().enumerate() {
        let record = Record { key: RecordKey::of_wad(rw, i), slot: None, mine: owns(&rw.owner_mod) };
        by_wad.entry(norm_path(&rw.target_rel)).or_default().push(record);
    }
    for (i, ps) in state.patched_slots.iter().enumerate() {
        let record = Record { key: RecordKey::of_slot(ps, i), slot: Some(ps.slot_offset), mine: owns(&ps.owner_mod) };
        by_wad.entry(norm_path(&ps.target_rel)).or_default().push(record);
    }
    by_wad.values().any(|recs| {
        recs.iter().filter(|a| a.mine).any(|a| {
            recs.iter().any(|b| !b.mine && b.key > a.key && (a.slot.is_none() || b.slot.is_none() || a.slot == b.slot))
        })
    })
}

/// Whether the mod `owns` matches can be taken off without touching the other mods: `state` says whose
/// every file is, and nothing applied later builds on what the mod wrote.
fn can_leave_alone(state: &ActiveState, owns: &dyn Fn(&str) -> bool) -> bool {
    // Older states do not name the owners.
    if state.patched_slots.iter().any(|p| p.owner_mod.is_empty())
        || state.replaced_wads.iter().any(|r| r.owner_mod.is_empty())
    {
        return false;
    }
    // Slots without a tag are the owner's in states that tagged guests only, and anyone's in older
    // ones. The owner of a container leaves on its own when nobody else has files in it for certain.
    let shared =
        |rw: &ReplacedWadBackup| rw.built_sha256.is_empty() || rw.piggyback.iter().any(|p| !owns(&p.owner_mod));
    if state.replaced_wads.iter().any(|rw| !rw.all_slots_tagged() && owns(&rw.owner_mod) && shared(rw)) {
        return false;
    }
    !entangled_with_later_mods(state, owns)
}

/// Take one mod off without touching the others: only its patched slots and the containers no other mod
/// has files in are restored. Returns whether it was removed (`false`: another mod depends on bytes it
/// wrote, or an older state does not say whose they are, so the caller has to restore everything and
/// apply the others again). Unresolved records and their mod stay listed until verified.
///
/// The mod is matched by path (by name only for legacy entries recorded without a path).
pub fn remove_mod(state_dir: &Path, mod_path: &str, mod_name: &str) -> Result<(bool, Vec<String>)> {
    let Some(mut state) = load_state(state_dir)? else {
        return Ok((true, Vec::new()));
    };
    if is_league_running() {
        bail!("League of Legends.exe is currently running! Close the game before modifying mods.");
    }
    let mods = state.mods_list();
    let path = norm_path(mod_path);
    let matches_mod = |m: &AppliedModEntry| -> bool {
        if m.mod_path.is_empty() {
            !mod_name.is_empty() && m.mod_name.eq_ignore_ascii_case(mod_name)
        } else {
            norm_path(&m.mod_path) == path
        }
    };
    let Some(target_entry) = mods.iter().find(|m| matches_mod(m)) else {
        return Ok((true, Vec::new()));
    };
    if mods.len() <= 1 {
        return Ok((true, restore_all(state_dir)?));
    }
    let target_owner_norm = norm_path(&target_entry.mod_path);
    let owns = |owner: &str| -> bool { !owner.is_empty() && norm_path(owner) == target_owner_norm };
    if !can_leave_alone(&state, &owns) {
        return Ok((false, Vec::new()));
    }
    ensure_game_reachable(&state, state_dir)?;

    // A container goes when no other mod has files in it (this mod's own slots are simply left:
    // nothing names them once its stock slots are restored).
    let goes = |rw: &ReplacedWadBackup| -> bool {
        // Slots without a tag: the owner's.
        if rw.piggyback.is_empty() || !rw.all_slots_tagged() {
            owns(&rw.owner_mod)
        } else {
            rw.piggyback.iter().all(|p| owns(&p.owner_mod))
        }
    };
    let leaving: Vec<bool> = state.replaced_wads.iter().map(goes).collect();
    let my_wads: Vec<ReplacedWadBackup> =
        state.replaced_wads.iter().zip(&leaving).filter(|(_, l)| **l).map(|(r, _)| r.clone()).collect();
    let my_slots: Vec<PatchedSlotBackup> = state.patched_slots.iter().filter(|p| owns(&p.owner_mod)).cloned().collect();
    let run = restore_records(state_dir, Path::new(&state.game_dir), &my_wads, &my_slots)?;
    history::restoration(state_dir, &mods, &my_wads, &my_slots, &run);
    let failed = !run.failures.is_empty();

    let mut leaving = leaving.into_iter();
    let mut keep = run.keep_wads.iter();
    state.replaced_wads.retain_mut(|rw| {
        if leaving.next() == Some(true) {
            return keep.next() == Some(&true);
        }
        if !failed {
            // The removed mod's slots in the containers that stay are no longer referenced (its
            // stock slots were restored above): free exactly those offsets.
            rw.forget_piggyback_of(owns);
        }
        true
    });
    let mut keep = run.keep_slots.iter();
    state.patched_slots.retain(|ps| !owns(&ps.owner_mod) || keep.next() == Some(&true));

    // A mod that could not be fully removed stays listed, without its apply record (it is only
    // partly on disk now).
    state.applied_records.remove(&target_owner_norm);
    if !failed {
        state.skipped_files.remove(&target_owner_norm);
        let left = mods.iter().filter(|m| !matches_mod(m)).cloned().collect();
        set_mods(&mut state, left);
    }
    let st_path = state_file(state_dir);
    if state.applied_mods.is_empty() && state.replaced_wads.is_empty() && state.patched_slots.is_empty() {
        fs::remove_file(&st_path)?;
    } else {
        write_state(&st_path, &state)?;
    }
    run.drop_obsolete(Some(&state));
    run.result().map(|w| (true, w))
}

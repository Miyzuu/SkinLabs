//! Writing backup records back over the game files, latest first.

use super::container::{read_at, sha256_bytes, sha256_file, wad_layout};
use super::schema::{remove_file_quiet, stack_prefix_of};
use super::*;
use crate::files::{norm_path, replace_via_temp, temp_sibling};
use crate::formats::wad;
use anyhow::{anyhow, bail, Context, Result};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// What a backup's target looks like on disk right now.
#[derive(Debug, Clone, PartialEq, Eq)]
enum OnDisk {
    /// Still exactly what Magnolia wrote: restoring the backup is safe.
    Ours,
    /// The mount WAD is missing (a swap that never completed): restored from the backup.
    Missing,
    /// Already the original bytes: nothing to write.
    AlreadyStock,
    /// Unknown content. Keep the record and backup pending verification.
    Changed(String),
}

/// Layout alone cannot distinguish a partial write from an external edit.
fn check_patched_slot(
    current: Option<&[u8]>,
    ps: &PatchedSlotBackup,
    layout_now: impl FnOnce() -> Option<String>,
) -> OnDisk {
    let Some(cur) = current else {
        return OnDisk::Changed("the slot is past the end of the file".into());
    };
    let sha = sha256_bytes(cur);
    if sha == ps.orig_chunk_sha256 {
        return OnDisk::AlreadyStock;
    }
    if sha != ps.written_sha256 {
        return OnDisk::Changed("cannot verify the written slot bytes".into());
    }
    if ps.wad_layout.is_empty() || layout_now().as_deref() != Some(ps.wad_layout.as_str()) {
        return OnDisk::Changed("cannot verify the original WAD layout".into());
    }
    OnDisk::Ours
}

/// Classify the current content of a replaced (hardlinked) mount WAD.
fn check_replaced_wad(game_dir: &Path, rw: &ReplacedWadBackup) -> Result<OnDisk> {
    let target = game_dir.join(&rw.target_rel);
    match fs::metadata(&target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(OnDisk::Missing),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", target.display())),
        Ok(_) => {}
    }
    let sha = sha256_file(&target)?;
    if rw.ours_sha(&sha) {
        return Ok(OnDisk::Ours);
    }
    if sha == rw.orig_sha256 {
        return Ok(OnDisk::AlreadyStock);
    }
    // The built file may be a hard link to the target, so it cannot verify a legacy record.
    Ok(OnDisk::Changed("the WAD is no longer the container Magnolia mounted".into()))
}

/// One backup record of a state, ordered by when it was made: by its commit sequence number; for records
/// of older states (no sequence number) by the `s<N>_` prefix of its backup file (it grows with every
/// apply), then mounts before slots (containers are swapped in before slots are written), then list order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct RecordKey {
    seq: u64,
    stack_idx: usize,
    /// A patched slot, else a replaced WAD.
    is_slot: bool,
    /// Its place in the list of patched slots or replaced WADs.
    index: usize,
}

impl RecordKey {
    fn new(seq: u64, backup_path: &str, is_slot: bool, index: usize) -> Self {
        let stack_idx = if seq > 0 { 0 } else { stack_prefix_of(backup_path).unwrap_or(0) };
        RecordKey { seq, stack_idx, is_slot, index }
    }

    pub(super) fn of_wad(rw: &ReplacedWadBackup, index: usize) -> Self {
        Self::new(rw.seq, &rw.backup_path, false, index)
    }

    pub(super) fn of_slot(ps: &PatchedSlotBackup, index: usize) -> Self {
        Self::new(ps.seq, &ps.backup_chunk_path, true, index)
    }
}

/// One stock WAD opened for restoring patched slots (kept open while consecutive slot records of
/// the restore order target it).
struct OpenWad {
    path: PathBuf,
    file: std::result::Result<File, String>,
    len: u64,
    /// Validated once per open WAD.
    toc_checked: bool,
    /// Its [`wad_layout`], once asked for (`None`: unreadable).
    layout: Option<Option<String>>,
    /// Records written back into this file (durable once [`OpenWad::finish`] succeeds).
    written: Vec<usize>,
}

impl OpenWad {
    fn open(path: PathBuf) -> OpenWad {
        let mut len = 0;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .and_then(|f| {
                len = f.metadata()?.len();
                Ok(f)
            })
            .map_err(|e| format!("cannot open {} for restoration: {e}", path.display()));
        OpenWad { path, file, len, toc_checked: false, layout: None, written: Vec::new() }
    }

    /// Restore one slot record if its target still holds what Magnolia wrote.
    /// Errors: the record could not be restored (its backup is kept).
    fn restore(&mut self, ps: &PatchedSlotBackup) -> Result<OnDisk> {
        let f = match &mut self.file {
            // Nothing to write back when the apply could not open it for writing either.
            Err(why) => match File::open(&self.path).and_then(|mut f| read_at(&mut f, ps.slot_offset, ps.slot_csz)) {
                Ok(cur) if sha256_bytes(&cur) == ps.orig_chunk_sha256 => return Ok(OnDisk::AlreadyStock),
                _ => bail!("{why}"),
            },
            Ok(f) => f,
        };
        let in_file = ps.slot_offset.checked_add(ps.slot_csz as u64).context("invalid slot range")? <= self.len;
        if !self.toc_checked {
            let toc = wad::read_toc(&self.path)
                .context("Unreadable WAD. Repair League in the Riot Client before retrying.")?;
            if toc.iter().any(|e| e.off as u64 + e.csz as u64 > self.len) {
                bail!("Truncated WAD. Repair League in the Riot Client before retrying.");
            }
            self.toc_checked = true;
        }
        let current = in_file.then(|| read_at(f, ps.slot_offset, ps.slot_csz)).transpose()?;
        let check = check_patched_slot(current.as_deref(), ps, || {
            self.layout.get_or_insert_with(|| wad_layout(&self.path).ok()).clone()
        });
        if matches!(check, OnDisk::Ours) {
            let orig =
                ps.read_backup().with_context(|| format!("cannot read the slot backup {}", ps.backup_chunk_path))?;
            if orig.len() != ps.slot_csz || sha256_bytes(&orig) != ps.orig_chunk_sha256 {
                bail!("the slot backup {} is damaged (SHA-256 mismatch)", ps.backup_chunk_path);
            }
            f.seek(SeekFrom::Start(ps.slot_offset))?;
            f.write_all(&orig)?;
            if sha256_bytes(&read_at(f, ps.slot_offset, ps.slot_csz)?) != ps.orig_chunk_sha256 {
                bail!("post-restore verification failed");
            }
        }
        Ok(check)
    }

    /// Flush what was written back. Returns the records written into this file.
    fn finish(self) -> (Vec<usize>, Result<()>) {
        let res = match (&self.file, self.written.is_empty()) {
            (Ok(f), false) => f.sync_all().with_context(|| format!("cannot flush {}", self.path.display())),
            _ => Ok(()),
        };
        (self.written, res)
    }
}

/// Write the backup of a replaced mount WAD back over it: copied under a temporary name in the
/// target's folder, verified against the recorded SHA-256, flushed, then renamed over the target
/// (which is never missing or half written, and a hardlinked container is never written through).
fn restore_replaced_wad(game_dir: &Path, rw: &ReplacedWadBackup) -> Result<()> {
    let target = game_dir.join(&rw.target_rel);
    let bak = Path::new(&rw.backup_path);
    replace_via_temp(&target, |tmp| {
        fs::copy(bak, tmp).with_context(|| format!("cannot read the WAD backup {}", bak.display()))?;
        let got = sha256_file(tmp)?;
        if got != rw.orig_sha256 {
            bail!("the WAD backup {} is damaged (SHA-256 {got}, recorded {})", bak.display(), rw.orig_sha256);
        }
        Ok(())
    })?;
    if sha256_file(&target)? != rw.orig_sha256 {
        bail!("post-restore SHA-256 verification failed for {}", target.display());
    }
    Ok(())
}

/// What [`restore_records`] did.
#[derive(Debug, Default)]
pub(super) struct RestoreRun {
    pub(super) warnings: Vec<String>,
    /// Unverified changes retained for quarantine.
    pub(super) skipped: HashSet<RecordKey>,
    pub(super) already_stock: HashSet<RecordKey>,
    /// Records that could not be restored (missing or damaged backup, I/O error): they stay in the
    /// state with their backups, and the next restore retries them.
    pub(super) failures: Vec<String>,
    /// Per input record: keep it in the state (it failed).
    pub(super) keep_wads: Vec<bool>,
    pub(super) keep_slots: Vec<bool>,
    /// Backup and built-container files of the handled records: deleted once the state no longer
    /// references them ([`RestoreRun::drop_obsolete`]).
    obsolete: Vec<String>,
}

impl RestoreRun {
    /// Use the entire remaining state, not just the records included in this run.
    /// Another mod or a failed record may still need a shared backup or built WAD.
    pub(super) fn drop_obsolete(&self, remaining: Option<&ActiveState>) {
        let mut needed = HashSet::new();
        if let Some(state) = remaining {
            for rw in &state.replaced_wads {
                needed.insert(norm_path(&rw.backup_path));
                needed.insert(norm_path(&rw.built_wad_path));
            }
            needed.extend(state.patched_slots.iter().map(|ps| norm_path(&ps.backup_chunk_path)));
        }
        self.obsolete.par_iter().filter(|p| !needed.contains(&norm_path(p))).for_each(|p| remove_file_quiet(p));
    }

    /// The error reporting the failures (the warnings are appended), or the warnings.
    pub(super) fn result(self) -> Result<Vec<String>> {
        if self.failures.is_empty() {
            return Ok(self.warnings);
        }
        let mut msg = format!(
            "{} file(s) could not be restored; they stay recorded with their backups and the next restore retries them (everything else was restored):\n  - {}",
            self.failures.len(),
            self.failures.join("\n  - ")
        );
        if !self.warnings.is_empty() {
            msg.push_str(&format!(
                "\nAlso left alone because the game changed them:\n  - {}",
                self.warnings.join("\n  - ")
            ));
        }
        Err(anyhow!(msg))
    }
}

/// What became of one backup record.
enum Outcome {
    /// Written back (the text says how the target was found).
    Restored(&'static str),
    AlreadyStock,
    /// Left alone, and why.
    Changed(String),
    /// Kept for the next restore, and why.
    Failed(String),
}

/// Restore the records of one WAD, in the order given.
fn restore_target(
    game_dir: &Path,
    wads: &[ReplacedWadBackup],
    slots: &[PatchedSlotBackup],
    records: &[RecordKey],
    quarantined: &HashSet<RecordKey>,
) -> Vec<Outcome> {
    let mut out: Vec<Outcome> = Vec::with_capacity(records.len());
    let mut open: Option<OpenWad> = None;
    // What was written back counts once it is on disk.
    let finish = |open: &mut Option<OpenWad>, out: &mut Vec<Outcome>| {
        let Some((written, Err(e))) = open.take().map(OpenWad::finish) else { return false };
        written.into_iter().for_each(|at| out[at] = Outcome::Failed(format!("{e:#}")));
        true
    };
    let mut failed_ranges: Vec<(u64, u64)> = Vec::new();
    for (at, r) in records.iter().enumerate() {
        // Never consume an older layer while a newer one still needs a retry.
        // Its backup can contain the older mod, not the original game bytes.
        let flush_failed = !r.is_slot && finish(&mut open, &mut out);
        if flush_failed || (!r.is_slot && !failed_ranges.is_empty()) {
            out.resize_with(records.len(), || Outcome::Failed("waiting for a newer backup of this WAD".into()));
            break;
        }
        if r.is_slot {
            let ps = &slots[r.index];
            let start = ps.slot_offset;
            let end = start.saturating_add(ps.slot_csz as u64);
            if failed_ranges.iter().any(|&(a, b)| start < b && a < end) {
                failed_ranges.push((start, end));
                out.push(Outcome::Failed("waiting for an overlapping backup".into()));
                continue;
            }
            let ow = open.get_or_insert_with(|| OpenWad::open(game_dir.join(&ps.target_rel)));
            out.push(match ow.restore(ps) {
                Ok(OnDisk::Ours | OnDisk::Missing) => {
                    ow.written.push(at);
                    Outcome::Restored("")
                }
                Ok(OnDisk::AlreadyStock) => Outcome::AlreadyStock,
                Ok(OnDisk::Changed(why)) => {
                    failed_ranges.push((start, end));
                    Outcome::Changed(format!("pending verification ({why})"))
                }
                Err(e) => {
                    failed_ranges.push((start, end));
                    Outcome::Failed(format!("{e:#}"))
                }
            });
            continue;
        }
        let rw = &wads[r.index];
        let res = check_replaced_wad(game_dir, rw).and_then(|c| match c {
            OnDisk::Missing if quarantined.contains(r) => {
                Ok(OnDisk::Changed("previously changed WAD is now missing".into()))
            }
            OnDisk::Ours | OnDisk::Missing => restore_replaced_wad(game_dir, rw).map(|_| c),
            other => Ok(other),
        });
        out.push(match res {
            Ok(OnDisk::AlreadyStock) => {
                // A mount interrupted before its last step leaves its temporary file.
                remove_file_quiet(&temp_sibling(&game_dir.join(&rw.target_rel)).to_string_lossy());
                Outcome::AlreadyStock
            }
            Ok(OnDisk::Changed(why)) => Outcome::Changed(format!("pending verification ({why})")),
            Ok(OnDisk::Missing) => Outcome::Restored(", it was missing"),
            Ok(OnDisk::Ours) => Outcome::Restored(""),
            Err(e) => Outcome::Failed(format!("{e:#}")),
        });
        if matches!(out.last(), Some(Outcome::Failed(_) | Outcome::Changed(_))) {
            out.resize_with(records.len(), || Outcome::Failed("waiting for a newer WAD backup".into()));
            break;
        }
    }
    finish(&mut open, &mut out);
    out
}

/// Restore the given backup records, replaced mount WADs and patched slots together, latest
/// first ([`RecordKey`]), so every backup is written back over exactly what its own step wrote
/// (a container mounted over a WAD an earlier mod patched is unwound before that patch). Each
/// target is written back only if it still holds what Magnolia wrote or the mount is missing.
/// Unknown contents are left alone and retained for verification. One record failing
/// defers older overlapping records. Independent WADs are restored side by side.
pub(super) fn restore_records_checked(
    game_dir: &Path,
    wads: &[ReplacedWadBackup],
    slots: &[PatchedSlotBackup],
    quarantined: &HashSet<RecordKey>,
) -> RestoreRun {
    let mut run =
        RestoreRun { keep_wads: vec![false; wads.len()], keep_slots: vec![false; slots.len()], ..Default::default() };
    let mut order: Vec<RecordKey> = wads.iter().enumerate().map(|(i, rw)| RecordKey::of_wad(rw, i)).collect();
    order.extend(slots.iter().enumerate().map(|(i, ps)| RecordKey::of_slot(ps, i)));
    order.sort_by_key(|r| Reverse(*r));

    let mut targets: BTreeMap<String, Vec<RecordKey>> = BTreeMap::new();
    for r in &order {
        let rel = if r.is_slot { &slots[r.index].target_rel } else { &wads[r.index].target_rel };
        targets.entry(norm_path(rel)).or_default().push(*r);
    }
    let per_target: Vec<_> = targets
        .into_values()
        .par_bridge()
        .map(|r| (restore_target(game_dir, wads, slots, &r, quarantined), r))
        .collect();
    let mut done: HashMap<RecordKey, Outcome> =
        per_target.into_iter().flat_map(|(out, r)| r.into_iter().zip(out)).collect();
    for r in order {
        let i = r.index;
        let (kind, what) = if r.is_slot {
            ("slot", format!("{} @{}", slots[i].target_rel, slots[i].slot_offset))
        } else {
            ("WAD ", wads[i].target_rel.clone())
        };
        let outcome = done.remove(&r).expect("every record is of one WAD");
        if matches!(outcome, Outcome::Changed(_)) {
            run.skipped.insert(r);
        }
        match outcome {
            Outcome::Restored(how) => println!("  RESTORED {kind} : {what} (SHA-256 verified{how})"),
            Outcome::AlreadyStock => {
                run.already_stock.insert(r);
                println!("  STOCK {kind}    : {what} (already original)");
            }
            Outcome::Changed(why) | Outcome::Failed(why) => {
                println!("  FAILED {kind}   : {what}: {why}");
                run.failures.push(format!("{what}: {why}"));
                if r.is_slot {
                    run.keep_slots[i] = true;
                } else {
                    run.keep_wads[i] = true;
                }
                continue;
            }
        }
        if r.is_slot {
            run.obsolete.push(slots[i].backup_chunk_path.clone());
        } else {
            run.obsolete.push(wads[i].backup_path.clone());
            run.obsolete.push(wads[i].built_wad_path.clone());
        }
    }
    run.obsolete.sort();
    run.obsolete.dedup();
    run
}

#[cfg(test)]
pub(super) fn restore_records(game_dir: &Path, wads: &[ReplacedWadBackup], slots: &[PatchedSlotBackup]) -> RestoreRun {
    restore_records_checked(game_dir, wads, slots, &HashSet::new())
}

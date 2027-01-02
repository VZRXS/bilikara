// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A new/unknown Unix mount ID is not a new authorization. Collect evidence
//! before exposing a single row or retiring any previous binding. This pass
//! reads metadata only and runs on the cancellable source worker.
use super::*;

pub(super) fn verified(
    work: &Work,
    checkpoint: &mut impl FnMut() -> Result<(), Reason>,
    publish: &mut impl FnMut(Batch) -> Result<(), Reason>,
) -> Result<Option<Work>, Reason> {
    checkpoint()?;
    let Some(grant) = work.grant.remounted(!work.previous.is_empty())? else {
        return Ok(None);
    };
    if grant.document.is_some() {
        // The same object under a grant that the system wrote anew.
        let mut fresh = work.clone();
        fresh.grant = Arc::new(grant);
        checkpoint()?;
        publish(Batch {
            changes: vec![Change::Rebind(fresh.grant.clone(), fresh.previous.clone())],
        })?;
        return Ok(Some(fresh));
    }
    // Compare the old and current handles, not just their path. Linux can
    // reuse both the mount ID and the root inode while renumbering children.
    #[cfg(target_os = "linux")]
    let (fat, selected) = (grant.key().fat(), work.reselected);
    #[cfg(not(target_os = "linux"))]
    let (fat, selected) = (false, false);
    let mut remounted = !work.grant.same_live_grant(&grant);
    if selected && remounted {
        // This picker result only authorized the handle it actually saw.
        return Err(Reason::SourceChanged);
    }
    let mut remaining = work
        .previous
        .values()
        .filter(|entry| entry.issue != Some(Reason::LocalMissing))
        .count();
    if !fat && remaining == 0 {
        return Err(Reason::SourceChanged);
    }
    let mut matched = false;
    let mut incompatible = false;
    let mut replacements = Vec::new();
    grant.walk(&mut *checkpoint, |item| {
        let Ok(candidate) = item else {
            return Ok(());
        };
        let Some(entry) = work
            .previous
            .get(&candidate.locator.relative)
            .filter(|e| e.issue != Some(Reason::LocalMissing))
        else {
            return Ok(());
        };
        remounted |= entry.version.object != work.grant.live_object(candidate.version.object);
        let parents_match = entry
            .locator
            .parents
            .iter()
            .zip(&candidate.locator.parents)
            .all(|(a, b)| a.rebinds(*b));
        remaining = remaining.checked_sub(1).ok_or(Reason::SourceChanged)?;
        #[cfg(target_os = "linux")]
        let parents_match = parents_match
            && (!fat
                || (grant.key().same_fat_volume(entry.version.object)
                    && grant.key().same_fat_volume(candidate.version.object)));
        if !parents_match || !entry.version.same_remounted_version(candidate.version) {
            if !fat {
                return Err(Reason::SourceChanged);
            }
            incompatible |= !parents_match || grant.kind == Kind::Files;
            if selected || parents_match {
                // A known path with a different version must go through
                // ordinary selection. It cannot vouch for this card.
                replacements.push(Arc::new(
                    entry.revised(entry.result, Some(Reason::SourceChanged)),
                ));
            }
            return Ok(());
        }
        matched = true;
        if entry.version != candidate.version || entry.locator != candidate.locator {
            let mut row = entry.revised(entry.result, entry.issue);
            row.version = candidate.version;
            row.locator = candidate.locator;
            replacements.push(Arc::new(row));
        }
        Ok(())
    })?;
    // Editing in place, adding a song or deleting the last song is an
    // ordinary scan, even on a machine that cannot obtain a volume serial.
    if fat && !remounted {
        return Ok(None);
    }
    // Cloned cards can share a serial. Automatic recovery requires a
    // complete match, and never guesses about an unaccounted old path.
    if !selected && (!matched || incompatible || remaining != 0) {
        return Err(Reason::SourceChanged);
    }
    if replacements.is_empty() && grant == *work.grant {
        return Ok(None);
    }
    let mut fresh = work.clone();
    fresh.grant = Arc::new(grant);
    let index = Arc::make_mut(&mut fresh.previous);
    for row in replacements {
        row.text(&fresh.grant);
        index.insert(row.locator.relative.clone(), row);
    }
    // Swap immutable views as a unit. A cancelled scan can never pair a
    // refreshed grant with half of the old mount's row identities.
    checkpoint()?;
    publish(Batch {
        changes: vec![Change::Rebind(fresh.grant.clone(), fresh.previous.clone())],
    })?;
    Ok(Some(fresh))
}

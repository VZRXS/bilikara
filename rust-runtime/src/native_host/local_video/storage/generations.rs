// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Two generations of the local registry. Never restore a revoked grant
//! or re-enable sharing by falling back from an unreadable current table.
use super::*;

pub(in crate::native_host::local_video) const PREVIOUS: &str = "local-videos.previous.json";
// An interrupted change of grants is rolled back, even if the process
// stopped between the two renames, or just before acknowledging the pick.
pub(in crate::native_host::local_video) const BEFORE_GRANT: &str = "local-videos.before-grant.json";
pub(in crate::native_host::local_video) const DAMAGED: &str = "local-videos.damaged";
pub(in crate::native_host::local_video) const ARCHIVE: &str = "local-videos-damaged-";

pub(in crate::native_host::local_video) fn load(dir: &Path) -> Result<Registry, Reason> {
    recover(dir).map(|(table, _)| table)
}

/// The second result schedules repair after Ready, even for an empty library.
pub(in crate::native_host::local_video) fn recover(dir: &Path) -> Result<(Registry, bool), Reason> {
    if dir.join(DAMAGED).try_exists().map_err(Reason::read)? {
        return Err(Reason::Damaged);
    }
    if let Some(before) = registry(&dir.join(BEFORE_GRANT))? {
        return Ok((before, true));
    }
    let primary = registry(&dir.join(TABLE));
    if let Ok(Some(table)) = primary {
        return Ok((table, false));
    }
    match registry(&dir.join(PREVIOUS)) {
        Ok(Some(table)) => Ok((table, true)),
        Ok(None) if matches!(primary, Ok(None)) => Ok((Registry::default(), false)),
        Ok(None) | Err(Reason::Damaged) if matches!(primary, Ok(None) | Err(Reason::Damaged)) => {
            Err(Reason::Damaged)
        }
        _ => Err(Reason::ReadFailed),
    }
}

fn stage(dir: &Path, table: &Registry) -> Result<Created, Reason> {
    create(
        dir.join(format!(".local-videos-{}.pending", id()?)),
        &encode(table, TABLE_LIMIT)?,
    )
}

fn install(dir: &Path, name: &str, mut pending: Created) -> Result<(), Reason> {
    let path = dir.join(name);
    regular_sidecar(&path).map_err(|_| Reason::WriteFailed)?;
    fs::rename(&pending.0, path).map_err(Reason::write)?;
    pending.1 = false;
    let _ = sync_directory(dir);
    Ok(())
}

fn archive(dir: &Path, path: &Path) -> Result<(), Reason> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Ok(meta) if meta.is_file() && !super::super::protection::redirect(&meta) => {}
        _ => return Err(Reason::WriteFailed),
    }
    let retired = dir.join(format!(
        "{ARCHIVE}{}-{}",
        id()?,
        path.file_name().unwrap().to_string_lossy()
    ));
    fs::rename(path, retired).map_err(Reason::write)?;
    let _ = sync_directory(dir);
    Ok(())
}

/// Persist the disabled state before moving *either* generation. An
/// interruption must not turn missing tables into a fresh installation.
pub(in crate::native_host::local_video) fn quarantine(dir: &Path) -> Result<(), Reason> {
    match load(dir) {
        Ok(_) => return Err(Reason::InvalidRequest),
        Err(Reason::Damaged) => {}
        Err(error) => return Err(error),
    }
    let marker = dir.join(DAMAGED);
    if !marker.try_exists().map_err(Reason::read)? {
        let mut created = create(marker, b"damaged\n")?;
        created.1 = false;
        sync_directory(dir).map_err(|_| Reason::WriteFailed)?;
    }
    for name in [TABLE, PREVIOUS, BEFORE_GRANT] {
        archive(dir, &dir.join(name))?;
    }
    Ok(())
}

pub(in crate::native_host::local_video) fn reset(dir: &Path) -> Result<(), Reason> {
    quarantine(dir)?;
    for child in fs::read_dir(dir).map_err(Reason::read)? {
        let child = child.map_err(Reason::read)?;
        if child
            .file_name()
            .to_str()
            .and_then(|n| n.strip_prefix(INDEX_PREFIX))
            .and_then(|s| s.strip_suffix(".json"))
            .is_some_and(valid_id)
        {
            archive(dir, &child.path())?;
        }
    }
    // A restart between the last rename and the marker removal must
    // never restore the fresh-installation sharing default.
    let empty = Registry {
        allow_lan: false,
        archived: true,
        ..Registry::default()
    };
    for name in [PREVIOUS, TABLE] {
        install(dir, name, stage(dir, &empty)?)?;
    }
    sync_directory(dir).map_err(|_| Reason::WriteFailed)?;
    archive(dir, &dir.join(DAMAGED))
}

pub(in crate::native_host::local_video) fn repair(
    dir: &Path,
    expected: &Registry,
) -> Result<(), Reason> {
    let (found, stale) = recover(dir)?;
    if &found != expected {
        return Ok(());
    }
    if !stale {
        // An older installation may have acknowledged a pick with an
        // out-of-date secondary. Seal those grants even for an offline
        // source that never gets to publish another scan.
        let mut mirror = found;
        match registry(&dir.join(PREVIOUS)) {
            Ok(Some(old)) => {
                if (!old.allow_lan || mirror.allow_lan)
                    && old.roots.len() == mirror.roots.len()
                    && old.roots.iter().zip(&mirror.roots).all(|(a, b)| {
                        a.root_id == b.root_id && a.private == b.private && a.grant == b.grant
                    })
                {
                    return Ok(());
                }
                mirror.allow_lan &= old.allow_lan;
            }
            Ok(None) => {}
            Err(Reason::Damaged) => archive(dir, &dir.join(PREVIOUS))?,
            Err(error) => return Err(error),
        }
        return install(dir, PREVIOUS, stage(dir, &mirror)?);
    }
    if registry(&dir.join(BEFORE_GRANT))?.is_some() {
        return restore_grants(dir, expected);
    }
    // A locked file or a future schema can be read through the other
    // generation, but must never be archived or overwritten.
    match registry(&dir.join(TABLE)) {
        Ok(None) | Err(Reason::Damaged) => {}
        _ => return Err(Reason::ReadFailed),
    }
    let pending = stage(dir, expected)?;
    archive(dir, &dir.join(TABLE))?;
    install(dir, TABLE, pending)
}

// The rollback copy stays authoritative until both renames are durable.
// Do not rely on a best-effort cleanup to hide an unconfirmed selection.
fn finish_grants(dir: &Path) -> Result<(), Reason> {
    sync_directory(dir).map_err(|_| Reason::WriteFailed)?;
    fs::remove_file(dir.join(BEFORE_GRANT)).map_err(Reason::write)?;
    let _ = sync_directory(dir);
    Ok(())
}

fn restore_grants(dir: &Path, current: &Registry) -> Result<(), Reason> {
    for name in [PREVIOUS, TABLE] {
        match registry(&dir.join(name)) {
            Ok(Some(table)) if &table == current => continue,
            Ok(_) | Err(Reason::Damaged) => install(dir, name, stage(dir, current)?)?,
            Err(error) => return Err(error),
        }
    }
    finish_grants(dir)
}

/// The committed grants are identical in both generations. Only the index
/// pointers and the more restrictive sharing preference can lag behind.
pub(super) fn publish(
    dir: &Path,
    current: &Registry,
    next: &Registry,
) -> Result<Vec<String>, Reason> {
    let (found, stale) = recover(dir).map_err(|_| Reason::ReadFailed)?;
    if &found != current {
        return Err(Reason::ReadFailed);
    }
    if stale {
        repair(dir, current)?;
    }
    let pending = stage(dir, next)?;
    let mut previous = next.clone();
    previous.allow_lan &= current.allow_lan;
    let old_roots: HashMap<_, _> = current.roots.iter().map(|r| (&r.root_id, r)).collect();
    let mut changing_grants = next.roots.len() != current.roots.len();
    for root in &mut previous.roots {
        if let Some(older) = old_roots.get(&root.root_id)
            && older.grant == root.grant
        {
            root.index_id.clone_from(&older.index_id);
        } else {
            changing_grants = true;
        }
    }
    let retained: HashMap<_, _> = next.roots.iter().map(|r| (&r.root_id, r)).collect();
    let backup = dir.join(PREVIOUS);
    let expired = match registry(&backup) {
        Ok(table) => table,
        Err(Reason::Damaged) => {
            archive(dir, &backup)?;
            None
        }
        Err(error) => return Err(error),
    };
    // Do not rotate a quarantined index back into the good generation.
    // Only changed references may need a fallback; keep large, unchanged
    // index files off this publication path.
    if let Some(older) = &expired {
        let old: HashMap<_, _> = older.roots.iter().map(|r| (&r.root_id, r)).collect();
        for root in &mut previous.roots {
            if root.index_id != retained[&root.root_id].index_id
                && let Some(key) = &root.index_id
                && !index_path(dir, key).try_exists().map_err(Reason::read)?
            {
                root.index_id = old
                    .get(&root.root_id)
                    .filter(|other| other.grant == root.grant && other.index_id != root.index_id)
                    .and_then(|other| other.index_id.clone());
            }
        }
    }
    let secondary = (expired.as_ref() != Some(&previous))
        .then(|| stage(dir, &previous))
        .transpose()?;
    if changing_grants {
        install(dir, BEFORE_GRANT, stage(dir, current)?)?;
    }
    let commit = || {
        if changing_grants {
            sync_directory(dir).map_err(|_| Reason::WriteFailed)?;
        }
        if let Some(staged) = secondary {
            install(dir, PREVIOUS, staged)?;
        }
        install(dir, TABLE, pending)?;
        if changing_grants {
            finish_grants(dir)?;
        }
        Ok(())
    };
    if let Err(error) = commit() {
        if changing_grants {
            let _ = restore_grants(dir, current);
        }
        return Err(error);
    }
    let protected: HashSet<_> = previous
        .roots
        .iter()
        .chain(&next.roots)
        .filter_map(|r| r.index_id.as_ref())
        .collect();
    Ok(expired
        .into_iter()
        .flat_map(|table| table.roots)
        .chain(current.roots.iter().cloned())
        .filter_map(|r| r.index_id)
        .filter(|key| !protected.contains(key))
        .collect())
}

#[derive(Default)]
pub(in crate::native_host::local_video) struct OlderIndexes {
    by_root: OnceLock<HashMap<String, Root>>,
}

impl OlderIndexes {
    pub(in crate::native_host::local_video) fn get(
        &self,
        dir: &Path,
        root: &Root,
    ) -> Option<Index> {
        let older = self
            .by_root
            .get_or_init(|| {
                registry(&dir.join(PREVIOUS))
                    .ok()
                    .flatten()
                    .into_iter()
                    .flat_map(|r| r.roots)
                    .map(|r| (r.root_id.clone(), r))
                    .collect()
            })
            .get(&root.root_id)?;
        if !older.grant.same_binding(&root.grant)
            || older.index_id == root.index_id
            || older.index_id.is_none()
        {
            return None;
        }
        load_index(dir, older).ok()
    }
}

pub(in crate::native_host::local_video) fn quarantine_index(dir: &Path, root: &Root) {
    if let Some(key) = &root.index_id {
        let _ = archive(dir, &index_path(dir, key));
    }
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Startup and offline repair use only the destination and private sidecars.
//! Never wait for an external grant on the Host startup path.
use super::*;
use crate::app_state::valid_authoritative_identity;
use std::ffi::OsStr;

pub(super) struct DataRoots(Vec<PathBuf>);

impl DataRoots {
    pub(super) fn new(data: &Path, targets: &[impl AsRef<Path>], op: Operation) -> Self {
        let mut roots = vec![data.to_owned()];
        if let Ok(real) = data.canonicalize() {
            roots.push(real);
        }
        if op == Operation::Import {
            // Only explicit transaction targets with their own checkpoint.
            // Never promote a directory found while walking the work tree.
            for target in targets {
                let root = target.as_ref();
                if !roots.iter().any(|p| p == root)
                    && fs::symlink_metadata(root).is_ok_and(|m| m.is_dir() && !redirect(&m))
                    && fs::symlink_metadata(root.join("host-state.json"))
                        .is_ok_and(|m| m.is_file() && !redirect(&m))
                {
                    roots.push(root.to_path_buf());
                }
            }
        }
        Self(roots)
    }

    pub(super) fn unknown_video(&self, path: &Path) -> bool {
        let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
            return false;
        };
        if !bilikara_rust::local_library::VIDEO_EXTENSIONS
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
        {
            return false;
        }
        if path.ends_with("cast-samples/sample-b.ts")
            && let Some(root) = path.parent()
            && crate::native_host::cast_session::self_test::samples::verified_sample(root)
        {
            return false;
        }
        // Exact immutable native artifact or mux output names only. An arbitrary
        // movie under "cache", even next to a known file, is never ours by default.
        !self
            .0
            .iter()
            .any(|root| path.strip_prefix(root).is_ok_and(known_cache))
    }
}

fn page(name: &str, prefix: &str, suffix: &str) -> bool {
    name.strip_prefix(prefix)
        .and_then(|s| s.strip_suffix(suffix))
        .is_some_and(|s| s.parse::<u32>().is_ok_and(|n| n > 0 && n.to_string() == s))
}

fn download_track(dir: &str, name: &str) -> bool {
    // cache_runtime starts generations at 1 and attempt sequence numbers
    // at 0. Durl replaces just the "raw" extension of ".<final name>.raw".
    let Some((generation, attempt)) = dir.strip_prefix("track-").and_then(|s| s.split_once('-'))
    else {
        return false;
    };
    generation
        .parse::<u64>()
        .is_ok_and(|n| n > 0 && n.to_string() == generation)
        && attempt
            .parse::<u64>()
            .is_ok_and(|n| n.to_string() == attempt)
        && (page(name, "video-p", ".mp4")
            || page(name, ".video-p", ".mp4.extracted.mp4")
            || page(name, ".audio-p", ".m4a.extracted.mp4"))
}

fn staged_video(dir: &str, name: &str) -> bool {
    // Downloaded pages and local splits both publish via "complete".
    // Only a local split writes a temporary .video-* group, always page 1.
    match dir {
        "complete" => page(name, "video-p", ".mp4"),
        _ if dir.starts_with(".video-") => {
            name == "video-p1.mp4"
                && dir
                    .strip_prefix(".video-")
                    .is_some_and(super::super::valid_id)
        }
        _ => download_track(dir, name),
    }
}

fn known_cache(relative: &Path) -> bool {
    let Some(names) = relative
        .iter()
        .map(OsStr::to_str)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    match names.as_slice() {
        [
            "cache" | "media",
            "artifacts" | ".staging" | ".retired",
            item,
            set,
            name,
        ] => {
            valid_authoritative_identity(item, 'i')
                && valid_authoritative_identity(set, 'a')
                && (*name == "video.mp4" || page(name, "video-p", ".mp4"))
        }
        // Startup recovery can retire an entire interrupted staging group.
        [
            "cache" | "media",
            ".staging" | ".retired",
            item,
            set,
            track,
            name,
        ] => {
            valid_authoritative_identity(item, 'i')
                && valid_authoritative_identity(set, 'a')
                && staged_video(track, name)
        }
        ["cache" | "media", ".cast", session, name] => {
            super::super::valid_id(session)
                && name.strip_suffix(".ts").is_some_and(super::super::valid_id)
        }
        _ => false,
    }
}

pub(super) fn conservative(data: &Path, targets: &[&Path], op: Operation) -> Result<(), Reason> {
    let known = DataRoots::new(data, targets, op);
    let mut pending = Vec::new();
    for target in targets {
        match fs::symlink_metadata(target) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return Err(Reason::ReadFailed),
            Ok(meta) if redirect(&meta) => return Err(Reason::ReadFailed),
            Ok(meta) if meta.is_dir() => pending.push(target.to_path_buf()),
            Ok(meta) if meta.is_file() && known.unknown_video(target) => {
                return Err(Reason::PossibleOriginal);
            }
            _ => {}
        }
    }
    walk(pending, None, |path, _, meta| {
        if meta.is_file() && known.unknown_video(path) {
            Err(Reason::PossibleOriginal)
        } else {
            Ok(())
        }
    })
}

/// Immutable decisions about already-existing cache jobs, kept for subsequent
/// reclamation passes in this Host lifetime. They never authorize a read.
#[derive(Default)]
pub(crate) struct Cleanup {
    denied: HashSet<PathBuf>,
}

impl Cleanup {
    fn deny(&mut self, path: &Path) {
        self.denied.insert(path.to_owned());
        // Directory recovery uses both a verbatim canonical path and the
        // ordinary drive/UNC spelling. Store both views of the already
        // matched object, without doing any more I/O in the cleanup loop.
        #[cfg(windows)]
        {
            use std::path::Prefix;
            let mut parts = path.components();
            let Some(Component::Prefix(prefix)) = parts.next() else {
                return;
            };
            let mut ordinary = match prefix.kind() {
                Prefix::VerbatimDisk(letter) => PathBuf::from(format!("{}:\\", char::from(letter))),
                Prefix::VerbatimUNC(server, share) => {
                    let mut unc = std::ffi::OsString::from(r"\\");
                    unc.push(server);
                    unc.push(r"\");
                    unc.push(share);
                    unc.push(r"\");
                    PathBuf::from(unc)
                }
                _ => return,
            };
            for part in parts {
                if let Component::Normal(name) = part {
                    ordinary.push(name);
                }
            }
            self.denied.insert(ordinary);
        }
    }

    pub(crate) fn enter(&self, path: &Path) -> bool {
        self.denied.iter().all(|p| !path.starts_with(p))
    }

    pub(crate) fn permits(&self, path: &Path) -> bool {
        self.denied
            .iter()
            .all(|p| !path.starts_with(p) && !p.starts_with(path))
    }

    fn examine(
        &mut self,
        known: Option<&DataRoots>,
        area: &Path,
        library: &mut Library,
        keys: &Originals,
    ) -> Result<(), Reason> {
        if !area.try_exists().map_err(Reason::read)? {
            return Ok(());
        }
        let boundary = Boundary::resolve(area)?;
        let mut conflicts = HashSet::new();
        for root in &library.registry.roots {
            if boundary.overlaps(&root.grant) {
                self.deny(area);
                self.deny(&boundary.location);
                conflicts.insert(root.root_id.clone());
            }
        }
        let mut protect = |path: &Path, object, meta: &fs::Metadata| {
            let mut owners = keys.owners(object, meta).peekable();
            if owners.peek().is_some()
                || (meta.is_file() && known.is_some_and(|roots| roots.unknown_video(path)))
            {
                conflicts.extend(owners.cloned());
                self.deny(path);
                if let Ok(tail) = path.strip_prefix(&boundary.location) {
                    self.deny(&area.join(tail));
                }
            }
            Ok(())
        };
        let result = if let Some(file) = boundary.file {
            let meta = fs::symlink_metadata(&boundary.location).map_err(Reason::read)?;
            protect(&boundary.location, file.object, &meta)
        } else {
            walk(vec![boundary.location.clone()], None, protect)
        };
        if result.is_err() {
            self.deny(&boundary.location);
        }
        for key in conflicts {
            library.disable(&key, Reason::Overlap);
        }
        result
    }
}

/// Build the cleanup exclusions before any migration, artifact recovery or
/// listener. A source can have been moved under a job since the last shutdown.
pub(crate) fn startup(data: &Path, installation: Option<&Path>) -> (Library, Cleanup) {
    let mut library = Library::open(data);
    let mut cleanup = Cleanup::default();
    if !library.damaged && !library.registry.archived && library.registry.roots.is_empty() {
        return (library, cleanup);
    }
    let mut keys = Originals::default();
    if !library.damaged {
        let managed = Managed::resolve(data, installation, false);
        let mut disabled = Vec::new();
        for (root, slot) in library.roots() {
            if !managed.as_ref().is_ok_and(|m| m.admit(&root.grant).is_ok()) {
                disabled.push(root.root_id.clone());
            }
            keys.grant(root);
            for entry in slot.index.values() {
                keys.row(root, entry.version);
            }
        }
        for key in disabled {
            library.disable(&key, Reason::Overlap);
        }
    }
    // Keep checking the legacy cache on later starts as well. Skipping a
    // migration leaves both cache names present until the conflict is fixed.
    let mut areas = vec![data.join("cache"), data.join("logs"), data.join("media")];
    if !library.damaged {
        // An installed update can leave a report next to a root that was
        // moved below this directory. The result consumer guards its own
        // mutation too, but the owner must see which grant was disabled.
        areas.push(crate::update_installer::native::reports(data));
        // Storage already deferred these occupied scratch names under its
        // own lock. Identify the affected grant for the owner's list without
        // traversing completed checkpoint backups.
        areas.extend(
            [
                "host-state.pending",
                "host-records/record.pending",
                "host-state.upgrade",
            ]
            .into_iter()
            .map(|name| data.join(name)),
        );
        if let Ok(copies) = fs::read_dir(data.join("upgrade-backups")) {
            areas.extend(
                copies
                    .flatten()
                    .filter(|entry| {
                        entry.file_name().to_str().is_some_and(|name| {
                            name.starts_with('.')
                                && (name.ends_with(".staging") || name.ends_with(".owner"))
                        })
                    })
                    .map(|entry| entry.path()),
            );
        }
    }
    let known = (library.damaged || library.registry.archived || library.incomplete)
        .then(|| DataRoots::new(data, &[] as &[&Path], Operation::Tree));
    for area in areas {
        if cleanup
            .examine(known.as_ref(), &area, &mut library, &keys)
            .is_err()
        {
            cleanup.deny(&area);
        }
    }
    (library, cleanup)
}

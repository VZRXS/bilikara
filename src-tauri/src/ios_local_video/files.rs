// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The lifetime of a Files grant, independent of UIKit and Foundation.
use super::{
    activity::{Activity, Preflight, Read},
    policy::{Answer, Choice},
};
use bilikara_runtime::native_host::{
    Picked,
    local_source::{Cancel, Document, Failure, LocalSource, Opened, Root},
};
use std::{
    cell::RefCell,
    fs::File,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

pub(super) type Lease = Box<dyn Send>;
pub(super) type Result<T> = std::result::Result<T, Failure>;
pub(super) const DOCUMENTS: &str = "documents:";

pub(super) fn relative(value: &str) -> Result<&str> {
    if value.len() <= 4096
        && (value == "."
            || value
                .split('/')
                .all(|part| !matches!(part, "" | "." | "..") && !part.contains(['\0', '\\'])))
    {
        Ok(value)
    } else {
        Err(Failure::PermissionLost)
    }
}

pub(super) fn join(base: &str, id: &str) -> String {
    match (base, id) {
        (".", _) => id.to_owned(),
        (_, ".") => base.to_owned(),
        _ => format!("{base}/{id}"),
    }
}

pub(super) enum Grant<'a> {
    Documents(&'a str),
    Bookmark(&'a str),
}

impl<'a> Grant<'a> {
    fn parse(token: &'a str) -> Result<Self> {
        if !(1..=8192).contains(&token.len()) {
            return Err(Failure::PermissionLost);
        }
        if let Some(path) = token.strip_prefix(DOCUMENTS) {
            return Ok(Self::Documents(relative(path)?));
        }
        // Foundation decodes and validates the bookmark itself.
        if token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        {
            Ok(Self::Bookmark(token))
        } else {
            Err(Failure::PermissionLost)
        }
    }
}

/// 'base' is either the exact object granted by the provider or this
/// installation's Documents directory. It is never a persisted path.
pub(super) struct Resolved {
    base: PathBuf,
    prefix: String,
    renewed: Option<String>,
    scope: Option<Lease>,
}

pub(super) struct Target<'a> {
    pub base: &'a Path,
    pub path: String,
    pub id: &'a str,
}

impl Target<'_> {
    // Lexical only. The descriptor walk still validates each lookup.
    pub fn joined_path(&self) -> PathBuf {
        if self.path == "." {
            self.base.to_owned()
        } else {
            self.base.join(&self.path)
        }
    }
}

// A reader may re-open the same original to verify its binding while the
// first descriptor is still live. Asking for a second coordinated read can
// deadlock behind a writer waiting for the first. Never share access across
// reader threads or requests. The weak entries keep no grant or path alive.
thread_local! {
    static OPEN: RefCell<Vec<Weak<Content>>> = const { RefCell::new(Vec::new()) };
}

struct Content {
    path: PathBuf,
    read: Read,
    // The guards are Send-only. No reader touches them through a shared
    // reference. The last descriptor to close ends coordination, then scope.
    _guards: Mutex<(Lease, Option<Lease>)>,
}

impl Content {
    fn current(target: &Target<'_>, read: &Read) -> Result<Option<Arc<Self>>> {
        let held = OPEN.with_borrow(|open| {
            let path = target.joined_path();
            open.iter()
                .filter_map(Weak::upgrade)
                .find(|access| access.read.same_request(read) && access.path == path)
        });
        if let Some(access) = &held {
            access.read.check()?;
        }
        Ok(held)
    }

    fn start(
        target: &Target<'_>,
        read: Read,
        coordination: Lease,
        scope: Option<Lease>,
    ) -> Arc<Self> {
        let access = Arc::new(Self {
            path: target.joined_path(),
            read,
            _guards: Mutex::new((coordination, scope)),
        });
        OPEN.with_borrow_mut(|open| {
            open.retain(|slot| slot.strong_count() != 0);
            open.push(Arc::downgrade(&access));
        });
        access
    }
}

impl Resolved {
    pub fn documents(base: PathBuf, prefix: &str) -> Self {
        Self {
            base,
            prefix: prefix.to_owned(),
            renewed: None,
            scope: None,
        }
    }

    pub fn external<T: Send + 'static>(
        base: PathBuf,
        scope: T,
        stale: bool,
        renew: bool,
        replace: impl FnOnce(&T) -> Result<String>,
    ) -> Result<Self> {
        let renewed = if stale && renew {
            let token = replace(&scope)?;
            if !matches!(Grant::parse(&token)?, Grant::Bookmark(_)) {
                return Err(Failure::PermissionLost);
            }
            Some(token)
        } else {
            None
        };
        Ok(Self {
            base,
            prefix: ".".into(),
            renewed,
            scope: Some(Box::new(scope)),
        })
    }

    fn target<'a>(&'a self, id: &'a str) -> Result<Target<'a>> {
        Ok(Target {
            base: &self.base,
            path: join(&self.prefix, relative(id)?),
            id,
        })
    }
}

pub(super) trait System: Send + Sync {
    type Url;
    fn token(&self, url: &Self::Url, read: &Read) -> Result<String>;
    fn resolve(&self, grant: Grant<'_>, renew: bool, read: &Read) -> Result<Resolved>;
    fn coordinate(&self, target: &Target<'_>, content: bool, read: &Read) -> Result<Lease>;
    fn preflight_info(&self, target: &Target<'_>, read: &Read) -> Result<Document>;
    fn info(&self, target: &Target<'_>) -> Result<Document>;
    fn list(&self, target: &Target<'_>, read: &Read) -> Result<Vec<Document>>;
    fn open(&self, target: &Target<'_>) -> Result<File>;
    fn exclude(&self, path: &Path) -> bool;
}

pub(super) struct Files<S> {
    pub system: S,
    pub activity: Arc<Activity>,
}

// The fixed values in files.h are independent of both Rust enum order and
// the page's vocabulary. An unknown status never grants access.
pub(super) const SUCCESS: i32 = 0;
pub(super) fn failure(value: i32) -> Failure {
    const CANCELLED: i32 = 1;
    const OFFLINE: i32 = 2;
    const PERMISSION_LOST: i32 = 3;
    const UNSEEKABLE: i32 = 4;
    const NOT_DOWNLOADED: i32 = 5;
    const MISSING: i32 = 6;
    const READ_FAILED: i32 = 7;
    match value {
        CANCELLED => Failure::Cancelled,
        OFFLINE => Failure::Offline,
        PERMISSION_LOST => Failure::PermissionLost,
        UNSEEKABLE => Failure::Unseekable,
        NOT_DOWNLOADED => Failure::NotDownloaded,
        MISSING => Failure::Missing,
        READ_FAILED => Failure::Read,
        _ => Failure::Read,
    }
}

pub(super) fn code(error: Failure) -> &'static str {
    match error {
        Failure::Cancelled => "busy",
        Failure::Offline => "offline",
        Failure::PermissionLost => "permission_lost",
        Failure::Missing => "local_missing",
        Failure::NotDownloaded => "not_downloaded",
        Failure::Unseekable => "unseekable",
        Failure::TooMany => "too_many_files",
        Failure::Read => "read_failed",
    }
}

impl<S: System> Files<S> {
    pub fn pick(
        self: &Arc<Self>,
        preflight: Preflight,
        choice: &Choice,
        urls: Vec<S::Url>,
        retired: &Cancel,
        handoff: impl FnOnce(Picked) -> Answer,
    ) -> Answer
    where
        S: 'static,
        S::Url: Send + 'static,
    {
        if urls.len() != 1 {
            return Err("invalid_file");
        }
        let files = self.clone();
        let picked = preflight.query(retired, move |read| {
            files.prepare(&urls[0], read).map_err(code)
        })?;
        if picked.document.directory
            != (choice.kind == bilikara_runtime::native_host::Selection::Tree)
        {
            return Err("invalid_file");
        }
        handoff(picked)
    }

    fn prepare(&self, url: &S::Url, read: &Read) -> Result<Picked> {
        read.check()?;
        let token = self.system.token(url, read)?;
        read.check()?;
        // Resolve the saved representation, not just the transient URL.
        let grant = self.system.resolve(Grant::parse(&token)?, true, read)?;
        read.check()?;
        let document = self.system.preflight_info(&grant.target(".")?, read)?;
        read.check()?;
        Ok(Picked {
            token: grant.renewed.unwrap_or(token),
            document,
        })
    }

    fn inspect(&self, token: &str, id: &str, renew: bool, read: &Read) -> Result<Root> {
        relative(id)?;
        let grant = self.system.resolve(Grant::parse(token)?, renew, read)?;
        read.check()?;
        let target = grant.target(id)?;
        let _coordination: Lease = match Content::current(&target, read)? {
            Some(access) => Box::new(access),
            None => self.system.coordinate(&target, false, read)?,
        };
        read.check()?;
        let document = self.system.info(&target)?;
        read.check()?;
        Ok(Root {
            document,
            renewed: grant.renewed,
        })
    }
}

impl<S: System> LocalSource for Files<S> {
    fn root(&self, token: &str, cancel: &Cancel) -> Result<Root> {
        self.inspect(token, ".", true, &self.activity.begin(cancel)?)
    }

    fn stat(&self, token: &str, id: &str, cancel: &Cancel) -> Result<Document> {
        Ok(self
            .inspect(token, id, false, &self.activity.begin(cancel)?)?
            .document)
    }

    fn children(
        &self,
        token: &str,
        directory: &str,
        cancel: &Cancel,
        visit: &mut dyn FnMut(Document) -> ControlFlow<()>,
    ) -> Result<()> {
        relative(directory)?;
        let read = self.activity.begin(cancel)?;
        let rows = {
            let grant = self.system.resolve(Grant::parse(token)?, false, &read)?;
            read.check()?;
            let target = grant.target(directory)?;
            let _coordination = self.system.coordinate(&target, false, &read)?;
            read.check()?;
            self.system.list(&target, &read)?
        };
        for row in rows {
            read.check()?;
            if visit(row).is_break() {
                break;
            }
        }
        read.check()
    }

    fn open(&self, token: &str, id: &str, cancel: &Cancel) -> Result<Opened> {
        relative(id)?;
        let read = self.activity.begin(cancel)?;
        let mut grant = self.system.resolve(Grant::parse(token)?, false, &read)?;
        read.check()?;
        let mut scope = grant.scope.take();
        let target = grant.target(id)?;
        let held = Content::current(&target, &read)?;
        // Check placeholders before asking a provider for content. A direct
        // open must obey this too, even if the preceding stat was readable.
        let info = {
            let _metadata = if held.is_none() {
                Some(self.system.coordinate(&target, false, &read)?)
            } else {
                None
            };
            read.check()?;
            self.system.info(&target)?
        };
        if let Some(issue) = info.issue {
            return Err(issue);
        }
        if info.directory {
            return Err(Failure::Unseekable);
        }
        read.check()?;
        let access = match held {
            Some(access) => access,
            None => {
                let coordination = self.system.coordinate(&target, true, &read)?;
                Content::start(&target, read, coordination, scope.take())
            }
        };
        // Every recheck still resolves the grant, walks the path and opens
        // its own read-only descriptor. Only coordination is reused.
        access.read.check()?;
        let file = self.system.open(&target)?;
        access.read.check()?;
        // Opened, then Source, drop the file before the shared access and
        // any extra scope acquired for this binding check.
        Ok(Opened {
            file,
            offset: 0,
            // This is the entire file. The Runtime takes its length from
            // the descriptor, not a possibly earlier metadata sample.
            length: None,
            lease: Some(Box::new((access, scope))),
        })
    }

    fn retain(&self, _: &[String]) {
        // iOS keeps no process-wide grants. Only the Runtime owns bookmarks.
    }

    fn exclude_from_backup(&self, path: &Path) -> bool {
        self.system.exclude(path)
    }
}

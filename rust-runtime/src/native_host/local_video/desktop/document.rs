// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Grants of a mobile system. A document is found by its ID; the relative
//! path only holds the names that a person sees.
use super::*;
use crate::native_host::local_video::source::{self, Document, Source, platform};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const TOKEN_LIMIT: usize = 8 << 10;
const ID_LIMIT: usize = 4 << 10;
const NAME_LIMIT: usize = 255;
const DEPTH: usize = 64;

/// Private like the path of a desktop grant: no Debug, never in an answer.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native_host::local_video) struct Binding {
    pub token: String,
    id: String,
}

impl Binding {
    fn valid(&self) -> bool {
        (1..=TOKEN_LIMIT).contains(&self.token.len()) && valid_id(&self.id)
    }
}

fn valid_id(id: &str) -> bool {
    (1..=ID_LIMIT).contains(&id.len())
}

fn digest(identity: &str) -> [u8; 32] {
    Sha256::new_with_prefix(b"bilikara-local-document\0")
        .chain_update(identity.as_bytes())
        .finalize()
        .into()
}

fn object(document: &Document) -> Object {
    Object::document(&document.identity)
}

impl Object {
    pub(in crate::native_host::local_video) fn document(identity: &str) -> Self {
        let hash = digest(identity);
        Self {
            volume: u64::from_le_bytes(hash[..8].try_into().unwrap()),
            id: hash[8..24].try_into().unwrap(),
        }
    }
}

fn version(document: &Document, size: u64) -> Version {
    let modified = document.modified_ms.and_then(|ms| {
        let delta = std::time::Duration::from_millis(ms.unsigned_abs());
        if ms < 0 {
            UNIX_EPOCH.checked_sub(delta)
        } else {
            UNIX_EPOCH.checked_add(delta)
        }
    });
    Version {
        object: object(document),
        size,
        modified: modified.map(stamp),
        created: None,
    }
}

/// One path component on every system that runs the tests.
fn clean(name: &str) -> String {
    let mut text: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    if text.len() > NAME_LIMIT {
        // Keep the end, which has the extension.
        let from = (text.len() - NAME_LIMIT..)
            .find(|i| text.is_char_boundary(*i))
            .unwrap();
        text.drain(..from);
    }
    if matches!(text.as_str(), "" | "." | "..") {
        text = "_".into();
    }
    text
}

/// The folder that keeps videos of one name apart. Nobody sees it.
fn separator(name: &str) -> bool {
    name.strip_prefix('~')
        .is_some_and(|hex| hex.len() == 16 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn directory(document: &Document, kind: Kind) -> Result<(), Reason> {
    if document.directory == (kind == Kind::Tree) {
        Ok(())
    } else {
        Err(Reason::SourceChanged)
    }
}

impl Grant {
    /// The trial a picked entry must pass before anything is saved.
    pub(in crate::native_host::local_video) fn trial_document(
        kind: Kind,
        token: String,
        picked: Document,
    ) -> Result<Self, Reason> {
        let path = NativePath(clean(&picked.name).into());
        let grant = Self {
            document: Some(Binding {
                token,
                id: picked.id.clone(),
            }),
            ..Self::opened(kind, path, vec![object(&picked)])
        };
        if !grant.valid() {
            return Err(Reason::InvalidRequest);
        }
        grant.check()?;
        if kind == Kind::Tree {
            let binding = grant.document.as_ref().unwrap();
            platform()?.children(&binding.token, &binding.id, &source::cancel(), &mut |_| {
                ControlFlow::Break(())
            })?;
        } else {
            let mut file = grant.open(&Locator::whole())?;
            file.read(&mut [0_u8; 1]).map_err(Reason::read)?;
            file.rewind().map_err(|_| Reason::Unseekable)?;
        }
        Ok(grant)
    }

    pub(super) fn valid_document(&self, binding: &Binding) -> bool {
        binding.valid()
            && self.chain.len() == 1
            && parts(&self.path.0, false).is_ok_and(|(_, names)| names.len() == 1)
    }

    pub(super) fn accepts_document(&self, locator: &Locator) -> bool {
        match self.kind {
            Kind::Files => *locator == Locator::whole(),
            Kind::Tree => {
                locator.document.as_deref().is_some_and(valid_id)
                    && parts(&locator.relative.0, false).is_ok_and(|(_, names)| !names.is_empty())
            }
        }
    }

    /// The directory whose name is shown beside a video.
    pub(super) fn document_folder(relative: &Path) -> Option<&Path> {
        let parent = relative.parent()?;
        if parent
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(separator)
        {
            parent.parent()
        } else {
            Some(parent)
        }
    }

    fn document_root(&self, binding: &Binding) -> Result<source::Root, Reason> {
        let root = platform()?
            .root(&binding.token, &source::cancel())
            .map_err(|e| match e.into() {
                Reason::LocalMissing => Reason::Offline,
                other => other,
            })?;
        directory(&root.document, self.kind)?;
        if object(&root.document) != self.key() {
            return Err(Reason::SourceChanged);
        }
        Ok(root)
    }

    /// Whether the grant still leads to the selected object. Opens nothing.
    pub(in crate::native_host::local_video) fn check(&self) -> Result<(), Reason> {
        match &self.document {
            Some(binding) => self.document_root(binding).map(drop),
            None => self.root().map(drop),
        }
    }

    #[cfg(unix)]
    pub(super) fn renewed(&self, binding: &Binding) -> Result<Option<Self>, Reason> {
        let Some(token) = self.document_root(binding)?.renewed else {
            return Ok(None);
        };
        let mut grant = self.clone();
        grant.document = Some(Binding {
            token,
            id: binding.id.clone(),
        });
        Ok((grant.valid() && grant != *self).then_some(grant))
    }

    pub(super) fn open_document(
        &self,
        binding: &Binding,
        locator: &Locator,
    ) -> Result<Source, Reason> {
        let platform = platform()?;
        let cancel = source::cancel();
        let id = locator.document.as_deref().unwrap_or(&binding.id);
        let found = platform.stat(&binding.token, id, &cancel)?;
        directory(&found, Kind::Files)?;
        if self.kind == Kind::Files && object(&found) != self.key() {
            return Err(Reason::SourceChanged);
        }
        if let Some(issue) = found.issue {
            return Err(issue.into());
        }
        let opened = platform.open(&binding.token, id, &cancel)?;
        Source::document(opened, |length| version(&found, length))
    }

    /// Some systems do not tell a size before the video is open.
    fn candidate(
        &self,
        binding: &Binding,
        document: &Document,
        locator: Locator,
    ) -> Result<Candidate, Reason> {
        if let Some(issue) = document.issue {
            return Err(issue.into());
        }
        let version = match document.size {
            Some(size) => version(document, size),
            None => self.open_document(binding, &locator)?.version()?,
        };
        Ok(Candidate { locator, version })
    }

    pub(super) fn walk_documents(
        &self,
        binding: &Binding,
        mut checkpoint: impl FnMut() -> Result<(), Reason>,
        mut visit: impl FnMut(Result<Candidate, (NativePath, Reason)>) -> Result<(), Reason>,
        mut pictures: Option<&mut super::super::cover::Pictures>,
    ) -> Result<(), Reason> {
        checkpoint()?;
        let root = self.document_root(binding)?.document;
        if self.kind == Kind::Files {
            let item = self.candidate(binding, &root, Locator::whole())?;
            return visit(Ok(item));
        }
        let platform = platform()?;
        let cancel = source::cancel();
        let mut known = HashSet::from([self.key()]);
        let mut pending = vec![(PathBuf::new(), Vec::new(), root.id)];
        while let Some((relative, parents, id)) = pending.pop() {
            checkpoint()?;
            let mut children = Vec::new();
            let mut stopped = Ok(());
            let listed = platform.children(&binding.token, &id, &cancel, &mut |child| {
                stopped = checkpoint();
                if stopped.is_err() {
                    return ControlFlow::Break(());
                }
                let name = clean(&child.name);
                if ignored(OsStr::new(&name)) {
                    // Neither a video nor its picture.
                } else if child.directory || video_candidate(&name) {
                    children.push((name, child));
                } else if picture(OsStr::new(&name))
                    && valid_id(&child.id)
                    && let Some(images) = pictures.as_deref_mut()
                {
                    images.observe(relative.join(&name), Some(child.id));
                }
                ControlFlow::Continue(())
            });
            stopped?;
            if let Err(error) = listed {
                let reason = error.into();
                if parents.is_empty() {
                    return Err(match reason {
                        Reason::LocalMissing => Reason::Offline,
                        other => other,
                    });
                }
                visit(Err((NativePath(relative), reason)))?;
                continue;
            }
            // Several documents of one folder can share a name. Every path
            // then depends on the object alone, not on the order of a listing.
            let mut names = HashMap::<_, usize>::new();
            for (name, _) in &children {
                *names.entry(name.clone()).or_default() += 1;
            }
            for (name, child) in children {
                checkpoint()?;
                let key = object(&child);
                let mut path = relative.clone();
                if names[&name] > 1 {
                    let hash = digest(&child.identity);
                    path.push(format!(
                        "~{:016x}",
                        u64::from_be_bytes(hash[..8].try_into().unwrap())
                    ));
                }
                path.push(&name);
                if !child.directory {
                    let locator = Locator {
                        relative: NativePath(path.clone()),
                        parents: parents.clone(),
                        document: Some(child.id.clone()),
                    };
                    let item = if valid_id(&child.id) {
                        self.candidate(binding, &child, locator)
                    } else {
                        Err(Reason::ReadFailed)
                    };
                    visit(item.map_err(|reason| (NativePath(path), reason)))?;
                } else if parents.len() == DEPTH || !known.insert(key) {
                    visit(Err((NativePath(path), Reason::Overlap)))?;
                } else {
                    let mut next = parents.clone();
                    next.push(key);
                    pending.push((path, next, child.id));
                }
            }
        }
        checkpoint()?;
        self.check()
    }
}

impl Locator {
    /// The one object of a grant for a single video.
    pub(in crate::native_host::local_video) fn whole() -> Self {
        Self {
            relative: NativePath(PathBuf::new()),
            parents: vec![],
            document: None,
        }
    }
}

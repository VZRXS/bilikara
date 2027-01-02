// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A system selection is not a library grant until the Host exchanges it.
//! The private shell retires the document even if its trial is still running.
use super::{
    desktop::{Grant, Locator},
    library::Registration,
    *,
};
use crate::app_state::AppState;
use std::time::Instant;

const LIFETIME: Duration = Duration::from_secs(300);
const CAPACITY: usize = 16;
// Keep successful receipts for retries and private-file retention. Bound
// the whole table separately from the outstanding picker budget.
const RECEIPTS: usize = 256;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    File,
    Folder,
}

impl From<Kind> for desktop::Kind {
    fn from(value: Kind) -> Self {
        match value {
            Kind::File => Self::Files,
            Kind::Folder => Self::Tree,
        }
    }
}

#[derive(Clone)]
pub(super) enum Input {
    Path(NativePath),
    Document(Picked),
}

pub(super) fn code(reason: &str) -> &'static str {
    match reason {
        "permission_lost" | "permission" => "permission",
        "local_missing" | "file_gone" => "file_gone",
        "invalid_request" | "invalid_file" | "source_changed" | "unseekable"
        | "unsupported_format" => "invalid_file",
        "too_many_files" => "too_many_files",
        "overlap" => "overlap",
        "busy" => "busy",
        _ => "unavailable",
    }
}

fn failure(e: ApiError) -> ApiError {
    let name = code(&e.code);
    ApiError::new(
        match name {
            "busy" => 429,
            "file_gone" => 404,
            "unavailable" => 503,
            _ => 422,
        },
        name,
        name,
    )
}

#[derive(Clone, PartialEq, Eq)]
struct Owner {
    generation: u64,
    epoch: String,
    token: String,
    page: u64,
}

impl Owner {
    fn current(app: &mut AppState) -> Result<Self, Reason> {
        let generation = app.local_session_generation().ok_or(Reason::Forbidden)?;
        let page = app.local_library()?.offers.page;
        let session = app.native();
        Ok(Self {
            generation,
            epoch: session.state_epoch.clone(),
            token: session.host_token.clone(),
            page,
        })
    }
}

/// Serialize promotions only. Neither the library writer nor AppState may
/// span an OS permission request. Recheck the offer on both sides of it.
pub(super) fn persist_selection(
    id: &str,
    revision: Option<u64>,
    authorize: impl FnOnce(&mut AppState) -> Result<(), ApiError>,
    publish: impl FnOnce() -> Result<Value, ApiError>,
) -> Result<Value, ApiError> {
    static PROMOTIONS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _promotion = PROMOTIONS.lock().map_err(|_| Reason::BackendFailure)?;
    let kind = if revision.is_some() {
        desktop::Kind::Tree
    } else {
        desktop::Kind::Files
    };
    let token = with_app(|app| {
        authorize(app)?;
        let owner = Owner::current(app)?;
        let library = app.local_library()?;
        let offer = library
            .offers
            .entries
            .get(id)
            .filter(|o| o.owner == owner && o.kind == kind && o.expires > Instant::now())
            .ok_or_else(|| ApiError::new(422, "invalid_file", "invalid_file"))?;
        let prepared = match &offer.state {
            State::Pending(prepared) => prepared,
            State::Committed(_) => return Ok(None),
            State::Failed(error) => return Err(error.clone()),
        };
        if revision.is_some_and(|v| library.folder_revision != v) {
            return Err(ApiError::new(409, "library_changed", "library_changed"));
        }
        Ok(prepared
            .grants
            .first()
            .and_then(|g| g.document.as_ref())
            .map(|d| d.token.clone()))
    })?;
    let Some(token) = token else { return publish() };
    let result = if source::platform().is_ok_and(|source| source.persist(&token).is_ok()) {
        publish()
    } else {
        Err(ApiError::new(403, "permission", "permission"))
    };
    if let Err(error) = &result {
        let _ = with_app(|app| {
            if let Some(offer) = app.local_library()?.offers.entries.get_mut(id) {
                offer.state = State::Failed(error.clone());
            }
            Ok(())
        });
    }
    close_unused();
    result
}

/// Both the writer and AppState are held. A lost reply can be replayed
/// without reapplying the mutation, even after its revision has advanced.
pub(super) fn exchange(
    app: &mut AppState,
    id: &str,
    kind: desktop::Kind,
    commit: impl FnOnce(&mut AppState, Registration) -> Result<Value, ApiError>,
) -> Result<Value, ApiError> {
    let invalid = || ApiError::new(422, "invalid_file", "invalid_file");
    let owner = Owner::current(app)?;
    let offer = app
        .local_library()?
        .offers
        .entries
        .get(id)
        .filter(|o| o.owner == owner && o.expires > Instant::now() && o.kind == kind)
        .ok_or_else(invalid)?;
    let prepared = match &offer.state {
        State::Pending(prepared) => prepared.clone(),
        State::Committed(reply) => return Ok(reply.clone()),
        State::Failed(error) => return Err(error.clone()),
    };
    let result = commit(app, prepared)?;
    app.local_library()?
        .offers
        .entries
        .get_mut(id)
        .expect("exchange holds AppState")
        .state = State::Committed(result.clone());
    Ok(result)
}

enum State {
    Pending(Registration),
    Committed(Value),
    Failed(ApiError),
}

struct Offer {
    owner: Owner,
    expires: Instant,
    kind: desktop::Kind,
    state: State,
}

#[derive(Default)]
pub(super) struct Offers {
    page: u64,
    entries: std::collections::HashMap<String, Offer>,
    watching: bool,
}

impl Offers {
    fn make_room(&mut self) -> bool {
        if self
            .entries
            .values()
            .filter(|o| matches!(o.state, State::Pending(_)))
            .count()
            >= CAPACITY
        {
            return false;
        }
        if self.entries.len() < RECEIPTS {
            return true;
        }
        let oldest = self
            .entries
            .iter()
            .filter(|(_, o)| matches!(o.state, State::Failed(_)))
            .min_by_key(|(_, o)| o.expires)
            .map(|(id, _)| id.clone());
        let Some(id) = oldest else { return false };
        self.entries.remove(&id);
        true
    }

    pub(super) fn tokens(&self) -> impl Iterator<Item = String> + '_ {
        self.entries
            .values()
            .filter_map(|e| match &e.state {
                State::Pending(registration) => Some(registration),
                State::Committed(_) | State::Failed(_) => None,
            })
            .flat_map(|registration| registration.grants.iter())
            .filter_map(|g| g.document.as_ref().map(|d| d.token.clone()))
    }

    fn prune(&mut self, owner: &Owner, now: Instant) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|_, e| &e.owner == owner && now < e.expires);
        before != self.entries.len()
    }
}

pub(super) fn retire() {
    let changed = with_app(|app| {
        let offers = &mut app.local_library()?.offers;
        offers.page += 1;
        let changed = !offers.entries.is_empty();
        offers.entries.clear();
        Ok(changed)
    });
    if matches!(changed, Ok(true)) {
        close_unused();
    }
}

// A shell can be idle for the entire lifetime. Do not depend on another
// picker interaction or on the short-lived runtime of a phone command.
pub(super) fn ensure(offers: &mut Offers, context: &HostContext) -> Result<(), Reason> {
    if !offers.watching {
        let stop = context.stop.clone();
        let dir = context.directory.clone();
        std::thread::Builder::new()
            .name("local-video-expiry".into())
            .spawn(move || watch(stop, dir))
            .map_err(|_| Reason::BackendFailure)?;
        offers.watching = true;
    }
    Ok(())
}

fn held_files(app: &mut AppState) -> Result<std::collections::HashSet<String>, Reason> {
    let owner = Owner::current(app)?;
    let mut keep = app.queued_local_files();
    for offer in app.local_library()?.offers.entries.values() {
        if offer.owner == owner
            && offer.expires > Instant::now()
            && let State::Committed(reply) = &offer.state
            && let Some(file) = reply["file_id"].as_str()
        {
            keep.insert(file.to_owned());
        }
    }
    Ok(keep)
}

pub(super) fn may_request(app: &mut AppState, file: &str, host: bool) -> Result<bool, Reason> {
    if !app.local_library()?.is_private(file) {
        return Ok(true);
    }
    Ok(host && held_files(app)?.contains(file))
}

pub(super) fn sweep(app: &mut AppState, dir: &std::path::Path) -> Result<bool, Reason> {
    if !app.local_library()?.has_private() {
        return Ok(false);
    }
    let mut keep = held_files(app)?;
    app.retain_backup_files(&mut keep);
    let library = app.local_library()?;
    let writer = library.writer.clone();
    // A concurrent save wins. Never wait while holding AppState.
    let Ok(_guard) = writer.try_lock() else {
        return Ok(false);
    };
    library.release_private(dir, &keep)
}

fn watch(stop: Arc<AtomicBool>, dir: std::path::PathBuf) {
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_secs(1));
        let Ok((changed, more)) = with_app(|app| {
            if stop.load(Ordering::Acquire) {
                return Ok((false, false));
            }
            let owner = Owner::current(app)?;
            let mut changed = app.local_library()?.offers.prune(&owner, Instant::now());
            if sweep(app, &dir).unwrap_or(false) {
                changed = true;
                app.native().revision += 1;
                let _ = super::worker::ensure(app.local_library()?, dir.clone(), stop.clone());
            }
            let library = app.local_library()?;
            let (released, reading) = library.reap_bookmarks();
            changed |= released;
            library.offers.watching =
                reading || library.has_private() || !library.offers.entries.is_empty();
            Ok((changed, library.offers.watching))
        }) else {
            return;
        };
        if changed {
            close_unused();
        }
        if !more {
            return;
        }
    }
}

fn prepare(
    grant: Grant,
    previous: &[Arc<Grant>],
    cancel: &AtomicBool,
) -> Result<(Registration, Value), Reason> {
    use bilikara_rust::local_library::{display_text, valid_label, video_candidate};
    let leaf = grant
        .path
        .0
        .file_name()
        .ok_or(Reason::InvalidRequest)?
        .to_string_lossy();
    let name = display_text(&leaf);
    if name.trim().is_empty() || !valid_label(&name) {
        return Err(Reason::InvalidRequest);
    }
    let mut value = json!({"name":name,"grant":id()?});
    let mut file_version = None;
    if grant.kind == desktop::Kind::Files {
        if !video_candidate(&name) {
            return Err(Reason::InvalidRequest);
        }
        let version = grant.live_version(&grant.open(&Locator::whole())?)?;
        file_version = Some(version);
        let size = version.size;
        if size > (1 << 53) - 1 {
            return Err(Reason::InvalidRequest);
        }
        value["size"] = json!(size);
    }
    let mut registration = Registration::checked(vec![grant], previous, cancel)?;
    registration.file_version = file_version;
    Ok((registration, value))
}

pub(super) async fn offer(
    context: Arc<HostContext>,
    kind: desktop::Kind,
    input: Input,
) -> Result<Value, ApiError> {
    issue(context, kind, input).await.map_err(failure)
}

async fn issue(
    context: Arc<HostContext>,
    kind: desktop::Kind,
    input: Input,
) -> Result<Value, ApiError> {
    let (owner, trial, previous) = state_task(move |app| {
        let owner = Owner::current(app)?;
        let library = app.local_library()?;
        if library.damaged || owner.token.is_empty() || owner.epoch.is_empty() {
            return Err(Reason::Forbidden.into());
        }
        let previous = if kind == desktop::Kind::Tree {
            library.fat_folders()
        } else {
            Vec::new()
        };
        Ok((owner, Trial::begin(library.trial.clone())?, previous))
    })
    .await?;
    let (registration, value) =
        match input {
            Input::Path(path) => {
                let data = context.directory.clone();
                let installation = context
                    .desktop_installation
                    .as_ref()
                    .map(|v| v.root.clone());
                external(context.stop.clone(), false, move |cancel| {
                    let mut grants = protection::Managed::new(&data, installation.as_deref())?
                        .trial(kind, vec![path], &cancel)?;
                    prepare(
                        grants.pop().ok_or(Reason::InvalidRequest)?,
                        &previous,
                        &cancel,
                    )
                })
                .await?
            }
            Input::Document(picked) => {
                attended(&context.stop, || {
                    let p = picked.clone();
                    let begun = source::departures();
                    external(context.stop.clone(), false, move |cancel| {
                        let grant = Grant::trial_document(kind, p.token, p.document)?;
                        // The App left the screen during that read. Nothing more is
                        // opened then, and the whole trial runs again after the return.
                        if cancel.load(Ordering::Acquire) || source::departures() != begun {
                            return Err(Reason::Offline);
                        }
                        prepare(grant, &[], &cancel)
                    })
                })
                .await?
            }
        };
    drop(trial);
    state_task(move |app| {
        if context.stop.load(Ordering::Acquire) || Owner::current(app)? != owner {
            return Err(Reason::InvalidRequest.into());
        }
        let offers = &mut app.local_library()?.offers;
        offers.prune(&owner, Instant::now());
        if !offers.make_room() {
            return Err(ApiError::new(429, "busy", "busy"));
        }
        ensure(offers, &context)?;
        offers.entries.insert(
            value["grant"].as_str().unwrap().to_owned(),
            Offer {
                owner,
                kind,
                state: State::Pending(registration),
                expires: Instant::now() + LIFETIME,
            },
        );
        Ok(value)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_expire_at_five_minutes_and_never_follow_a_new_session_or_page() {
        let owner = Owner {
            generation: 1,
            epoch: "epoch".into(),
            token: "host".into(),
            page: 1,
        };
        let now = Instant::now();
        for change in ["token", "epoch", "page", "generation", "time"] {
            let mut offers = Offers::default();
            offers.entries.insert(
                "opaque".into(),
                Offer {
                    owner: owner.clone(),
                    expires: now + LIFETIME,
                    kind: desktop::Kind::Tree,
                    state: State::Pending(Registration::default()),
                },
            );
            assert!(!offers.prune(&owner, now + Duration::from_secs(299)));
            let mut other = owner.clone();
            let mut later = now;
            match change {
                "token" => other.token.push('x'),
                "epoch" => other.epoch.push('x'),
                "page" => other.page += 1,
                "generation" => other.generation += 1,
                _ => later += Duration::from_secs(300),
            }
            assert!(offers.prune(&other, later));
            assert!(offers.entries.is_empty());
        }
    }

    #[test]
    fn redemption_rejects_unpruned_expired_and_other_session_offers_at_both_checks() {
        let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let shutdown = || {
            crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
        };
        shutdown();
        let dir = std::env::temp_dir().join(id().unwrap());
        std::fs::create_dir(&dir).unwrap();
        let seed = serde_json::from_value(json!({
            "session_started_at":1.0,"session_played_file":"test.json","updated_at":1.0
        }))
        .unwrap();
        assert!(crate::initialize_native_host(&dir, seed).error().is_none());
        with_app(|app| {
            app.local_video = Some(Library::open(&dir));
            let owner = Owner::current(app)?;
            for key in ["expired", "other", "valid"] {
                let mut owner = owner.clone();
                if key == "other" {
                    owner.generation += 1;
                }
                let expires = if key == "expired" {
                    Instant::now()
                } else {
                    Instant::now() + LIFETIME
                };
                app.local_library()?.offers.entries.insert(
                    key.into(),
                    Offer {
                        owner,
                        expires,
                        kind: desktop::Kind::Files,
                        state: State::Pending(Registration::default()),
                    },
                );
            }
            Ok(())
        })
        .unwrap();
        for key in ["expired", "other", "valid"] {
            // Exercise each fence independently. No watcher or pruning runs.
            let before = persist_selection(key, None, |_| Ok(()), || Ok(json!(true)));
            let after =
                with_app(|app| exchange(app, key, desktop::Kind::Files, |_, _| Ok(json!(true))));
            for result in [before, after] {
                if key == "valid" {
                    assert_eq!(result.unwrap(), true);
                } else {
                    assert_eq!(result.unwrap_err().code, "invalid_file", "{key}");
                }
            }
        }
        shutdown();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn receipts_do_not_consume_picker_slots_and_only_failures_can_be_evicted() {
        let mut offers = Offers::default();
        let now = Instant::now();
        for i in 0..RECEIPTS {
            assert!(offers.make_room());
            offers.entries.insert(
                i.to_string(),
                Offer {
                    owner: Owner {
                        generation: 1,
                        epoch: "epoch".into(),
                        token: "host".into(),
                        page: 1,
                    },
                    expires: now + LIFETIME + Duration::from_secs(i as u64),
                    kind: desktop::Kind::Files,
                    state: State::Committed(json!({"file_id":i.to_string()})),
                },
            );
        }
        assert!(!offers.make_room());
        for id in ["2", "1"] {
            offers.entries.get_mut(id).unwrap().state =
                State::Failed(Reason::PermissionLost.into());
        }
        assert!(offers.make_room());
        assert!(!offers.entries.contains_key("1"));
        assert!(offers.entries.contains_key("0") && offers.entries.contains_key("2"));
        assert_eq!(offers.entries.len(), RECEIPTS - 1);
        for i in 3..3 + CAPACITY {
            offers.entries.get_mut(&i.to_string()).unwrap().state =
                State::Pending(Registration::default());
        }
        assert!(!offers.make_room());
    }

    #[test]
    fn offer_wire_accepts_one_encoded_path_and_no_extra_fields() {
        let path = super::super::test_path(std::path::Path::new("."));
        for kind in ["file", "folder"] {
            let mut request = json!({"op":"offer","path":path,"kind":kind});
            assert!(matches!(
                serde_json::from_value::<Command>(request.clone()),
                Ok(Command::Offer { .. })
            ));
            request["paths"] = json!([]);
            assert!(serde_json::from_value::<Command>(request).is_err());
        }
        assert!(serde_json::from_value::<Command>(json!({"op":"retire_offers"})).is_ok());
    }
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Bounded manual additions owned by AppState. One foreground job can overlap
//! a nonblocking startup refresh; source single-flight is shared by both lanes.
use super::*;
use crate::app_state::native_session::text;
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct SourceJob {
    // A source queued before opt-out or while off may start after re-enabling.
    // Its local pull can still run, but its entries must not be backfilled.
    #[serde(skip)]
    local_only: bool,
    uid: String,
    folder_ids: Option<Vec<String>>,
    folder_titles: BTreeMap<String, String>,
}

impl SourceJob {
    fn same_source(&self, other: &Self) -> bool {
        self.uid == other.uid && self.folder_ids == other.folder_ids
    }

    fn retain_after_removal(&mut self, removed: &Value) -> bool {
        if removed["uid"] != self.uid {
            return true;
        }
        if removed["source"] == "uid" {
            return self.folder_ids.is_some();
        }
        let Some(ids) = &mut self.folder_ids else {
            return true;
        };
        ids.retain(|id| removed["folder_id"] != *id);
        self.folder_titles.retain(|id, _| ids.contains(id));
        !ids.is_empty()
    }
}

#[derive(Default, Debug)]
pub(crate) struct SourceQueue {
    pending: VecDeque<SourceJob>,
    active: Option<SourceJob>,
    completed_uids: u64,
    completed_favorites: u64,
    failed: VecDeque<SourceJob>,
}

impl SourceQueue {
    pub(crate) fn snapshot(&self) -> Value {
        json!({"pending":self.pending,"active":self.active,"failed":self.failed,
            "completed":{"uids":self.completed_uids,"favorites":self.completed_favorites}})
    }
    pub(crate) fn revoke_uploads(&mut self) {
        for job in &mut self.pending {
            job.local_only = true;
        }
    }
    pub(crate) fn clear(&mut self) {
        self.pending.clear();
        self.failed.clear();
    }
    pub(super) fn remove_source(&mut self, removed: &Value) {
        for jobs in [&mut self.pending, &mut self.failed] {
            jobs.retain_mut(|job| job.retain_after_removal(removed));
        }
        // This is queue/UI metadata. The worker remains serialized by its
        // TaskLease and library_source_active until it actually retires.
        if self
            .active
            .as_mut()
            .is_some_and(|job| !job.retain_after_removal(removed))
        {
            self.active = None;
        }
    }
    fn finish_active(&mut self, remember_failure: bool) {
        // Use the remaining selection, never the worker's captured old job.
        // Otherwise a late failure could reintroduce a deleted retry entry.
        if let Some(job) = self.active.take()
            && remember_failure
        {
            self.failed.push_back(job);
            while self.failed.len() > 100 {
                self.failed.pop_front();
            }
        }
    }
    pub(super) fn remember_refresh_result(&mut self, value: &Value) {
        let summary = value.get("refresh_summary").unwrap_or(value);
        for source in summary["uids"].as_array().into_iter().flatten() {
            self.failed
                .retain(|job| job.folder_ids.is_some() || source["uid"] != job.uid);
        }
        if summary["favlist_errors"].is_array() {
            self.failed.retain(|job| job.folder_ids.is_none());
        }
        for key in ["errors", "favlist_errors"] {
            for source in summary[key].as_array().into_iter().flatten() {
                let Some(uid) = source["uid"].as_str() else {
                    continue;
                };
                let job = SourceJob {
                    local_only: false,
                    uid: uid.into(),
                    folder_ids: source["folder_id"].as_str().map(|id| vec![id.into()]),
                    folder_titles: BTreeMap::new(),
                };
                self.failed.retain(|previous| !previous.same_source(&job));
                self.failed.push_back(job);
            }
        }
        while self.failed.len() > 100 {
            self.failed.pop_front();
        }
    }
    fn enqueue(&mut self, job: SourceJob) -> Result<Value, ApiError> {
        let duplicate = self.active.as_ref().is_some_and(|v| v.same_source(&job))
            || self.pending.iter().any(|v| v.same_source(&job));
        if duplicate {
            for existing in self.active.iter_mut().chain(self.pending.iter_mut()) {
                if existing.same_source(&job) {
                    existing.folder_titles.extend(job.folder_titles.clone());
                }
            }
        }
        if !duplicate {
            if let Some(pending) = self
                .pending
                .iter_mut()
                .find(|v| v.uid == job.uid && v.folder_ids.is_some() && job.folder_ids.is_some())
            {
                let mut ids = pending.folder_ids.clone().unwrap();
                ids.extend(job.folder_ids.as_ref().unwrap().iter().cloned());
                ids.sort();
                ids.dedup();
                if ids.len() <= 100 {
                    let duplicate = pending.folder_ids.as_ref() == Some(&ids);
                    pending.local_only |= job.local_only;
                    pending.folder_ids = Some(ids);
                    pending.folder_titles.extend(job.folder_titles.clone());
                    return Ok(json!({"queued":true,"duplicate":duplicate,"uid":job.uid}));
                }
            }
            if self.pending.len() >= 100 {
                return Err(ApiError::new(
                    429,
                    "source_queue_full",
                    "来源队列已满，请稍后重试",
                ));
            }
            self.pending.push_back(job.clone());
        }
        Ok(
            json!({"queued":true,"duplicate":duplicate,"uid":job.uid,"position":self.pending.iter().position(|v| v.same_source(&job)).map(|n|n+1).unwrap_or(0)}),
        )
    }
}

pub(super) fn enqueue(identity: &Identity, path: &str, body: &Value) -> Result<Value, ApiError> {
    enqueue_for(identity, path, body, None)
}
pub(in crate::native_host) fn enqueue_restored(
    identity: &Identity,
    path: &str,
    body: &Value,
    generation: u64,
) -> Result<Value, ApiError> {
    enqueue_for(identity, path, body, Some(generation))
}
fn enqueue_for(
    identity: &Identity,
    path: &str,
    body: &Value,
    generation: Option<u64>,
) -> Result<Value, ApiError> {
    let uid = crate::gatcha_repository::required_uid(&text(body, "uid")?)
        .map_err(|e| ApiError::invalid(e.message))?;
    let folders = if path.ends_with("/favlist") {
        let mut ids: Vec<String> = body["folder_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        ids.sort();
        ids.dedup();
        Some(ids)
    } else {
        None
    };
    let mut folder_titles = BTreeMap::new();
    if let Some(titles) = body.get("folder_titles") {
        let titles = titles
            .as_object()
            .ok_or_else(|| ApiError::invalid("Invalid folder titles"))?;
        if titles.len() > 100 {
            return Err(ApiError::invalid("Too many folder titles"));
        }
        for (id, title) in titles {
            let title = title
                .as_str()
                .ok_or_else(|| ApiError::invalid("Invalid folder title"))?;
            if !folders.as_ref().is_some_and(|ids| ids.contains(id)) || title.chars().count() > 200
            {
                return Err(ApiError::invalid("Invalid folder title"));
            }
            folder_titles.insert(id.clone(), title.trim().to_owned());
        }
    }
    with_app(|app| {
        if let Some(g) = generation {
            let s = app.sync_store()?;
            if !s.enabled() || s.generation != g {
                return Err(ApiError::invalid("Account changed"));
            }
        }
        app.native_requester(identity, "")?;
        let session = app.native();
        if folders.is_none() && session.cookie.is_empty() {
            return Err(ApiError::new(
                400,
                "missing_cookie",
                "请先在 Host 设置中登录 Bilibili",
            ));
        }
        let response = session.library_queue.enqueue(SourceJob {
            local_only: !session.upload.settings.enabled,
            uid,
            folder_ids: folders,
            folder_titles,
        })?;
        session.revision += 1;
        Ok(response)
    })
}

pub(super) fn run_next(context: &HostContext) -> bool {
    let work = with_app(|app| {
        let generation = app
            .sync_store()
            .ok()
            .filter(|s| s.enabled())
            .map(|s| s.generation);
        let session = app.native();
        let Some(job) = session.library_queue.pending.front().cloned() else {
            return Ok(None);
        };
        if session.library_source_active
            || (session.library_refresh_active && !session.library_refresh_parallel)
        {
            return Ok(None);
        }
        // Missing credentials produce a terminal failure, not an immortal queue.
        let mut lease = TaskLease::start(session, true, "queued_source", false, true)?;
        lease.sync_generation = generation;
        lease.stop = Some(context.stop.clone());
        session.library_queue.pending.pop_front();
        session.library_queue.active = Some(job.clone());
        session
            .library_queue
            .failed
            .retain(|v| !v.same_source(&job));
        let permit = if job.local_only {
            Arc::default()
        } else {
            session.upload.permit.clone()
        };
        Ok(Some((job, session.cookie.clone(), lease, permit)))
    });
    let Ok(Some((job, cookie, lease, permit))) = work else {
        return false;
    };
    let path = if job.folder_ids.is_some() {
        "/api/gatcha/favlist"
    } else {
        "/api/gatcha/uids/add"
    };
    let body = json!({"uid":job.uid,"folder_ids":job.folder_ids});
    let control = lease.control(context);
    let mut result = network_operation(path, &body, &cookie).and_then(|operation| {
        crate::gatcha_repository::execute_gatcha_controlled(
            &GatchaRepositoryRequest {
                schema_version: 1,
                paths: paths(&context.directory),
                default_uids: default_uids(),
                operation,
            },
            &control,
        )
        .map_err(|e| ApiError::new(400, &e.kind, e.message))
    });
    let failed = result.is_err() || result.as_ref().is_ok_and(partial_refresh);
    if let Ok(value) = &mut result {
        let _ = catalog_append::source_result(
            &context.directory,
            value,
            job.folder_ids.is_some(),
            permit,
            &control,
        );
    }
    if control.check().is_ok() {
        publish_favorites_timestamp(&context.directory);
    }
    let _ = with_app(|app| {
        // Retire queue state before releasing the lease. A credential change
        // must not reinsert an old failure after clearing the queue.
        if lease.stopped()
            || !lease.owns(app.native(), lease.ticket.as_ref().expect("source ticket"))
        {
            return Ok(());
        }
        let cancelled = control.check().is_err();
        let capture = if !cancelled
            && lease.sync_generation.is_some_and(|g| {
                app.sync_store()
                    .is_ok_and(|s| s.generation == g && s.enabled())
            })
            && let Ok(value) = &result
        {
            super::super::user_sync::imported(app, value, job.folder_ids.is_some())
        } else {
            Ok(())
        };
        let queue = &mut app.native().library_queue;
        if job.folder_ids.is_some() {
            queue.completed_favorites += 1;
        } else {
            queue.completed_uids += 1;
        }
        queue.finish_active((failed || capture.is_err()) && !cancelled);
        app.native().revision += 1;
        Ok(())
    });
    let _ = lease.finish(&result);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn titles_travel_with_jobs_without_changing_source_identity() {
        let mut q = SourceQueue::default();
        let mut job = SourceJob {
            local_only: false,
            uid: "1".into(),
            folder_ids: Some(vec!["2".into()]),
            folder_titles: BTreeMap::new(),
        };
        q.enqueue(job.clone()).unwrap();
        job.folder_titles.insert("2".into(), "🎤 收藏".into());
        assert_eq!(q.enqueue(job.clone()).unwrap()["duplicate"], true);
        assert_eq!(q.snapshot()["pending"][0]["folder_titles"]["2"], "🎤 收藏");
        q.active = q.pending.pop_front();
        assert_eq!(q.enqueue(job).unwrap()["duplicate"], true);
        assert!(q.pending.is_empty());
        assert_eq!(q.snapshot()["active"]["folder_titles"]["2"], "🎤 收藏");
        let next = SourceJob {
            local_only: false,
            uid: "1".into(),
            folder_ids: Some(vec!["3".into()]),
            folder_titles: BTreeMap::from([("3".into(), "Three".into())]),
        };
        q.enqueue(next).unwrap();
        let more = SourceJob {
            local_only: false,
            uid: "1".into(),
            folder_ids: Some(vec!["4".into()]),
            folder_titles: BTreeMap::from([("4".into(), "Four".into())]),
        };
        q.enqueue(more).unwrap();
        assert_eq!(q.pending[0].folder_titles.len(), 2);
    }
    #[test]
    fn refresh_failures_survive_unrelated_jobs_until_the_source_succeeds() {
        let mut q = SourceQueue::default();
        q.remember_refresh_result(
            &json!({"refresh_summary":{"uids":[{"uid":"1"}],"errors":[{"uid":"2"}]}}),
        );
        q.remember_refresh_result(&json!({"uid":"3"}));
        assert_eq!(q.failed[0].uid, "2");
        q.remember_refresh_result(&json!({"refresh_summary":{"uids":[{"uid":"2"}],"errors":[]}}));
        assert!(q.failed.is_empty());
    }
    #[test]
    fn favorite_jobs_merge_pending_selections_and_detect_subset_duplicates() {
        let mut q = SourceQueue::default();
        let job = |ids: &[&str]| SourceJob {
            local_only: false,
            uid: "1".into(),
            folder_ids: Some(ids.iter().map(|v| (*v).into()).collect()),
            folder_titles: BTreeMap::new(),
        };
        q.enqueue(job(&["1", "2"])).unwrap();
        assert_eq!(q.enqueue(job(&["2", "3"])).unwrap()["duplicate"], false);
        assert_eq!(q.pending.len(), 1);
        assert_eq!(q.pending[0], job(&["1", "2", "3"]));
        assert_eq!(q.enqueue(job(&["2"])).unwrap()["duplicate"], true);
    }
    #[test]
    fn queue_deduplicates_pending_and_active_and_preserves_fifo() {
        let mut q = SourceQueue::default();
        let first = SourceJob {
            local_only: false,
            uid: "1".into(),
            folder_ids: None,
            folder_titles: BTreeMap::new(),
        };
        let second = SourceJob {
            local_only: false,
            uid: "2".into(),
            folder_ids: None,
            folder_titles: BTreeMap::new(),
        };
        assert_eq!(q.enqueue(first.clone()).unwrap()["position"], 1);
        assert_eq!(q.enqueue(first.clone()).unwrap()["duplicate"], true);
        assert_eq!(q.enqueue(second.clone()).unwrap()["position"], 2);
        q.active = q.pending.pop_front();
        assert_eq!(q.enqueue(first).unwrap()["duplicate"], true);
        assert_eq!(q.pending.pop_front(), Some(second));
        q.clear();
        assert!(q.pending.is_empty());
    }
    #[test]
    fn removal_cancels_only_the_matching_pending_and_failed_source() {
        let mut q = SourceQueue::default();
        let up = SourceJob {
            local_only: false,
            uid: "42".into(),
            folder_ids: None,
            folder_titles: BTreeMap::new(),
        };
        let favorites = SourceJob {
            local_only: false,
            uid: "42".into(),
            folder_ids: Some(vec!["10".into(), "11".into()]),
            folder_titles: BTreeMap::from([
                ("10".into(), "Ten".into()),
                ("11".into(), "Eleven".into()),
            ]),
        };
        q.pending.extend([up.clone(), favorites.clone()]);
        q.failed.extend([up, favorites]);
        q.remove_source(&json!({"source":"uid","uid":"42"}));
        assert_eq!(q.pending.len(), 1);
        assert_eq!(q.failed.len(), 1);
        q.remove_source(&json!({"source":"favlist","uid":"43","folder_id":"10"}));
        assert_eq!(q.pending[0].folder_ids.as_ref().unwrap().len(), 2);
        q.remove_source(&json!({"source":"favlist","uid":"42","folder_id":"10"}));
        assert_eq!(q.pending[0].folder_ids, Some(vec!["11".into()]));
        assert_eq!(
            q.failed[0].folder_titles,
            BTreeMap::from([("11".into(), "Eleven".into())])
        );
        q.remove_source(&json!({"source":"favlist","uid":"42","folder_id":"11"}));
        assert!(q.pending.is_empty());
        assert!(q.failed.is_empty());
    }
    #[test]
    fn deleting_a_pulling_source_removes_its_active_placeholder() {
        let mut q = SourceQueue {
            active: Some(SourceJob {
                local_only: false,
                uid: "42".into(),
                folder_ids: Some(vec!["10".into(), "11".into()]),
                folder_titles: BTreeMap::from([
                    ("10".into(), "Ten".into()),
                    ("11".into(), "Eleven".into()),
                ]),
            }),
            ..Default::default()
        };
        q.remove_source(&json!({"source":"favlist","uid":"43","folder_id":"10"}));
        assert_eq!(q.snapshot()["active"]["folder_ids"], json!(["10", "11"]));
        q.remove_source(&json!({"source":"favlist","uid":"42","folder_id":"10"}));
        assert_eq!(q.snapshot()["active"]["folder_ids"], json!(["11"]));
        assert_eq!(
            q.snapshot()["active"]["folder_titles"],
            json!({"11":"Eleven"})
        );
        q.remove_source(&json!({"source":"favlist","uid":"42","folder_id":"11"}));
        assert!(q.snapshot()["active"].is_null());
    }
    #[test]
    fn late_pull_failure_keeps_only_remaining_folders_and_preserves_queued_readd() {
        let mut q = SourceQueue::default();
        let folders = SourceJob {
            local_only: false,
            uid: "42".into(),
            folder_ids: Some(vec!["10".into(), "11".into()]),
            folder_titles: BTreeMap::from([
                ("10".into(), "Ten".into()),
                ("11".into(), "Eleven".into()),
            ]),
        };
        q.active = Some(folders.clone());
        q.remove_source(&json!({"source":"favlist","uid":"42","folder_id":"10"}));
        q.finish_active(true);
        assert_eq!(q.snapshot()["failed"][0]["folder_ids"], json!(["11"]));
        assert_eq!(
            q.snapshot()["failed"][0]["folder_titles"],
            json!({"11":"Eleven"})
        );

        let up = SourceJob {
            folder_ids: None,
            folder_titles: BTreeMap::new(),
            ..folders
        };
        q.active = Some(up.clone());
        q.remove_source(&json!({"source":"uid","uid":"42"}));
        assert!(q.snapshot()["active"].is_null());
        assert_eq!(q.enqueue(up.clone()).unwrap()["duplicate"], false);
        q.finish_active(true);
        assert_eq!(q.pending.front(), Some(&up));
        assert_eq!(q.failed.len(), 1);
        assert!(q.failed[0].folder_ids.is_some());
    }
    #[test]
    fn deleting_active_queue_metadata_keeps_the_pull_lease_exclusive() {
        let mut session = crate::app_state::native_session::NativeSession::default();
        let mut lease = TaskLease::start(&mut session, true, "queued_source", false, true).unwrap();
        // This lease belongs to this local session, not the global test AppState.
        lease.complete = true;
        session.library_queue.active = Some(SourceJob {
            local_only: false,
            uid: "42".into(),
            folder_ids: None,
            folder_titles: BTreeMap::new(),
        });
        session
            .library_queue
            .remove_source(&json!({"source":"uid","uid":"42"}));
        assert!(session.library_queue.snapshot()["active"].is_null());
        assert!(session.library_source_active);
        assert!(lease.owns(&session, lease.ticket.as_ref().unwrap()));
        assert!(lease.ticket.as_ref().unwrap().1.check().is_ok());
        assert!(TaskLease::start(&mut session, true, "queued_source", false, true).is_err());
    }
    #[test]
    fn catalog_upload_revocation_keeps_the_local_work_only() {
        let mut q = SourceQueue::default();
        let job = |id: &str| SourceJob {
            uid: "1".into(),
            folder_ids: Some(vec![id.into()]),
            folder_titles: BTreeMap::new(),
            local_only: false,
        };
        q.enqueue(job("1")).unwrap();
        q.revoke_uploads();
        q.enqueue(job("2")).unwrap();
        assert_eq!(q.pending.len(), 1);
        assert!(q.pending.front().unwrap().local_only);
        assert!(q.snapshot()["pending"][0].get("local_only").is_none());
    }
    #[test]
    fn queue_is_bounded_without_dropping_existing_work() {
        let mut q = SourceQueue::default();
        for uid in 1..=100 {
            q.enqueue(SourceJob {
                local_only: false,
                uid: uid.to_string(),
                folder_ids: None,
                folder_titles: BTreeMap::new(),
            })
            .unwrap();
        }
        assert!(
            q.enqueue(SourceJob {
                local_only: false,
                uid: "101".into(),
                folder_ids: None,
                folder_titles: BTreeMap::new(),
            })
            .is_err()
        );
        assert_eq!(q.pending.len(), 100);
    }
}

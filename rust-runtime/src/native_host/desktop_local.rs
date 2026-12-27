// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Parent-shell-only media lease. Desktop retains one AppState in its Host
//! child and the shell can open only the exact claimed artifacts.
pub(super) struct LeaseSlot<T> {
    active: Option<(u64, T)>,
    retired_through: u64,
}

impl<T> Default for LeaseSlot<T> {
    fn default() -> Self {
        Self {
            active: None,
            retired_through: 0,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Admission<'a, T> {
    New,
    Retry(&'a T),
    Busy,
    Retired,
}

impl<T> LeaseSlot<T> {
    fn admission(&self, id: u64) -> Admission<'_, T> {
        match &self.active {
            Some((active, lease)) if id == *active => Admission::Retry(lease),
            _ if id <= self.retired_through => Admission::Retired,
            Some(_) => Admission::Busy,
            None => Admission::New,
        }
    }

    fn install(&mut self, id: u64, lease: T) {
        self.active = Some((id, lease));
    }

    fn release(&mut self, id: u64) {
        // A cancellation may arrive before the original acquire. Fence that
        // request without dropping the pins owned by a different live lease.
        self.retired_through = self.retired_through.max(id);
        if self
            .active
            .as_ref()
            .is_some_and(|(active, _)| *active == id)
        {
            drop(self.active.take());
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod host {
    use super::super::{
        ApiError, HostContext,
        android_local::{PinnedInputs, Program},
    };
    use super::Admission;
    use crate::experimental_libav::LocalPcm;
    use serde::Deserialize;
    use serde_json::{Value, json};
    use std::path::PathBuf;

    pub(in super::super) struct Lease {
        inputs: PinnedInputs,
        companion: PathBuf,
    }

    impl Lease {
        fn projection(&self, id: u64) -> Value {
            json!({"lease":id,"video":self.inputs.video,"audio":self.inputs.audio,"companion":self.companion})
        }
    }

    #[derive(Deserialize)]
    #[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
    enum Request {
        Status,
        Acquire {
            lease: u64,
            client_id: String,
            program: Program,
        },
        Valid {
            lease: u64,
        },
        Release {
            lease: u64,
        },
    }

    pub(in super::super) fn request(context: &HostContext, body: Value) -> Result<Value, ApiError> {
        let request: Request = serde_json::from_value(body)
            .map_err(|_| ApiError::invalid("Invalid native local media operation"))?;
        let companion = crate::media_routing::local_playback_companion();
        let mut slot = context
            .local_media
            .lock()
            .map_err(|_| ApiError::invalid("Local media lease unavailable"))?;
        match request {
            Request::Status => Ok(json!({"available":companion.is_some_and(LocalPcm::available)})),
            Request::Acquire {
                lease,
                client_id,
                program,
            } => {
                let stale = || ApiError::new(409, "stale_program", "Playback changed");
                match slot.admission(lease) {
                    Admission::Retry(current) => {
                        if !current.inputs.matches(&client_id, &program) || !current.inputs.valid()
                        {
                            return Err(stale());
                        }
                        return Ok(current.projection(lease));
                    }
                    Admission::Retired => return Err(stale()),
                    Admission::Busy => {
                        return Err(ApiError::new(
                            409,
                            "media_busy",
                            "Native media lease still active",
                        ));
                    }
                    Admission::New => {}
                }
                if client_id.is_empty() || client_id.len() > 128 {
                    return Err(ApiError::invalid("Invalid native media client"));
                }
                let companion = companion
                    .filter(|path| LocalPcm::available(path))
                    .ok_or_else(|| {
                        ApiError::new(503, "native_local_unavailable", "Native media unavailable")
                    })?;
                let inputs = PinnedInputs::open(&context.cache_root, client_id, program)
                    .ok_or_else(stale)?;
                let current = Lease {
                    inputs,
                    companion: companion.to_owned(),
                };
                let result = current.projection(lease);
                slot.install(lease, current);
                Ok(result)
            }
            Request::Valid { lease } => Ok(json!({"valid":matches!(slot.admission(lease),
                Admission::Retry(current) if current.inputs.valid())})),
            Request::Release { lease } => {
                slot.release(lease);
                Ok(json!({"released":true}))
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) use host::{Lease, request};

#[cfg(test)]
mod tests {
    use super::{Admission, LeaseSlot};
    use std::cell::Cell;

    struct Pin<'a>(&'a Cell<u8>);

    impl Drop for Pin<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn desktop_media_acquire_retries_reuse_the_same_pins_until_exact_release() {
        let drops = Cell::new(0);
        let mut slot = LeaseSlot::default();
        assert!(matches!(slot.admission(4), Admission::New));
        slot.install(4, Pin(&drops));
        assert!(matches!(slot.admission(4), Admission::Retry(_)));
        assert!(matches!(slot.admission(5), Admission::Busy));
        slot.release(3);
        slot.release(5);
        assert!(matches!(slot.admission(4), Admission::Retry(_)));
        assert_eq!(drops.get(), 0);
        slot.release(4);
        slot.release(4);
        assert_eq!(drops.get(), 1);
        assert!(matches!(slot.admission(4), Admission::Retired));
        assert!(matches!(slot.admission(5), Admission::Retired));
        assert!(matches!(slot.admission(6), Admission::New));
    }

    #[test]
    fn desktop_media_release_before_acquire_fences_delayed_requests() {
        let mut slot = LeaseSlot::<()>::default();
        slot.release(1);
        assert_eq!(slot.admission(1), Admission::Retired);
        assert_eq!(slot.admission(2), Admission::New);
        slot.install(2, ());
        slot.release(1);
        assert_eq!(slot.admission(2), Admission::Retry(&()));
    }
}

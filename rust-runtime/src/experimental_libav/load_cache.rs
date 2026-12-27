// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Process-local negative cache for trusted companion loading, not media errors.
use super::ProbeError;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::SystemTime,
};

// Keep native failure classification until the cache decision. The public
// ProbeError and the Host's error codes retain their existing shape.
#[derive(Debug)]
pub(super) enum LoadError {
    Probe(ProbeError),
    #[cfg(windows)]
    Windows {
        step: Step,
        win32_error: u32,
    },
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(super) enum Step {
    Metadata,
    LocalPath,
    VendorDirectory,
    CreateToolhelp32Snapshot,
    Module32FirstW,
    Module32NextW,
    ModuleName,
    GetModuleFileNameW,
    ModulePath,
    ForeignModule,
    LoadLibraryExW,
    GetProcAddress,
}

impl From<ProbeError> for LoadError {
    fn from(error: ProbeError) -> Self {
        Self::Probe(error)
    }
}

impl From<LoadError> for ProbeError {
    fn from(error: LoadError) -> Self {
        match error {
            LoadError::Probe(error) => error,
            #[cfg(windows)]
            LoadError::Windows { step, win32_error } => {
                Self::Unavailable(format!("{step:?} {win32_error}"))
            }
        }
    }
}

#[cfg(windows)]
impl LoadError {
    pub(super) fn windows(step: Step, win32_error: u32) -> Self {
        Self::Windows { step, win32_error }
    }

    pub(super) fn io(step: Step, error: std::io::Error) -> Self {
        Self::windows(step, error.raw_os_error().unwrap_or_default() as u32)
    }

    fn cacheable(&self) -> bool {
        use windows_sys::Win32::Foundation::{
            ERROR_BAD_EXE_FORMAT, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_PROC_NOT_FOUND,
        };
        match self {
            Self::Probe(error) => matches!(error, ProbeError::NegotiationFailed(_)),
            Self::Windows { step, win32_error } => matches!(
                (*step, *win32_error),
                (Step::LocalPath | Step::ForeignModule, _)
                    | (Step::Metadata, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
                    | (Step::LoadLibraryExW, ERROR_BAD_EXE_FORMAT)
                    | (Step::GetProcAddress, ERROR_PROC_NOT_FOUND)
            ),
        }
    }
}

// Separate from the cache lock: diagnostics must not wait for a DLL load.
#[cfg(all(windows, feature = "native-host"))]
static LAST_FAILURE: Mutex<Option<(Step, u32)>> = Mutex::new(None);

#[cfg(all(windows, feature = "native-host"))]
pub(crate) fn last_windows_failure() -> Option<serde_json::Value> {
    let (step, win32_error) = (*LAST_FAILURE.lock().unwrap_or_else(|p| p.into_inner()))?;
    Some(serde_json::json!({ "step": step, "win32_error": win32_error }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FileIdentity {
    Unavailable(std::io::ErrorKind),
    Present {
        regular: bool,
        bytes: u64,
        modified: Option<SystemTime>,
        created: Option<SystemTime>,
    },
}

impl FileIdentity {
    fn read(path: &Path) -> Self {
        match std::fs::metadata(path) {
            Ok(metadata) => Self::Present {
                regular: metadata.is_file(),
                bytes: metadata.len(),
                modified: metadata.modified().ok(),
                created: metadata.created().ok(),
            },
            Err(error) => Self::Unavailable(error.kind()),
        }
    }
}

#[derive(Default)]
struct Failures {
    cached: HashMap<PathBuf, (FileIdentity, ProbeError)>,
    #[cfg(windows)]
    retry_after: Option<(PathBuf, std::time::Instant)>,
}

impl Failures {
    fn load<T>(
        &mut self,
        path: &Path,
        attempt: impl FnOnce() -> Result<T, LoadError>,
    ) -> Result<T, ProbeError> {
        let identity = FileIdentity::read(path);
        if let Some((previous, error)) = self.cached.get(path)
            && previous == &identity
        {
            return Err(error.clone());
        }
        self.cached.remove(path);
        // Never spin or retry inside one request. Pace the next caller for
        // this companion without retaining the transient error as a result.
        #[cfg(windows)]
        if let Some((previous, deadline)) = &self.retry_after
            && previous == path
        {
            std::thread::sleep(deadline.saturating_duration_since(std::time::Instant::now()));
            self.retry_after = None;
        }
        attempt().map_err(|failure| {
            #[cfg(windows)]
            if !failure.cacheable() {
                self.retry_after = Some((
                    path.to_owned(),
                    std::time::Instant::now() + std::time::Duration::from_millis(25),
                ));
                return failure.into();
            }
            let error = ProbeError::from(failure);
            self.cached
                .insert(path.to_owned(), (identity, error.clone()));
            error
        })
    }
}

pub(super) fn load<T>(
    path: &Path,
    attempt: impl FnOnce() -> Result<T, LoadError>,
) -> Result<T, ProbeError> {
    static FAILURES: OnceLock<Mutex<Failures>> = OnceLock::new();
    #[cfg(all(windows, feature = "native-host"))]
    let attempt = || {
        attempt().inspect_err(|error| {
            if let LoadError::Windows { step, win32_error } = error {
                *LAST_FAILURE.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some((*step, *win32_error));
            }
        })
    };
    // Serialize negotiation so concurrent callers cannot retry the same failure.
    // Successful handles retain their existing caller-owned lifetime.
    FAILURES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .load(path, attempt)
}

/// De-duplicate an unavailable event across startup and subsequent worker wakes.
#[derive(Default)]
#[cfg(any(feature = "native-host", test))]
pub(crate) struct FailureNotices {
    last: Option<Option<(PathBuf, FileIdentity)>>,
}

#[cfg(any(feature = "native-host", test))]
impl FailureNotices {
    pub(crate) fn changed(&mut self, path: Option<&Path>) -> bool {
        let current = path.map(|path| (path.to_owned(), FileIdentity::read(path)));
        if self.last.as_ref() == Some(&current) {
            return false;
        }
        self.last = Some(current);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn transient_windows_failure_retries_without_a_file_change() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let mut failures = Failures::default();
        assert_eq!(
            failures.load::<()>(&path, || Err(LoadError::windows(
                Step::GetModuleFileNameW,
                126
            ))),
            Err(ProbeError::Unavailable("GetModuleFileNameW 126".into()))
        );
        assert!(failures.cached.is_empty());
        assert!(failures.retry_after.is_some());
        assert_eq!(failures.load(&path, || Ok(7)), Ok(7));
        assert!(failures.retry_after.is_none());
    }

    #[cfg(all(windows, feature = "native-host"))]
    #[test]
    fn windows_diagnostics_retain_only_the_step_and_error_number() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("private-companion.dll");
        let _ = load::<()>(&path, || {
            Err(LoadError::windows(Step::GetModuleFileNameW, 126))
        });
        assert_eq!(
            crate::app_state::AppState::default().native_diagnostics()["last_companion_load_failure"],
            serde_json::json!({"step": "GetModuleFileNameW", "win32_error": 126})
        );
    }

    #[cfg(windows)]
    #[test]
    fn deterministic_failures_are_cached_but_missing_dependencies_can_recover() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        for failure in [
            LoadError::windows(Step::ForeignModule, 0),
            LoadError::windows(Step::Metadata, 2),
            LoadError::windows(Step::GetProcAddress, 127),
            ProbeError::NegotiationFailed(super::super::NegotiationFailure::Abi).into(),
        ] {
            let mut failures = Failures::default();
            let first = failures.load::<()>(&path, || Err(failure)).unwrap_err();
            assert_eq!(failures.load(&path, || Ok(())), Err(first));
        }
        let mut failures = Failures::default();
        assert!(
            failures
                .load::<()>(&path, || Err(LoadError::windows(Step::LoadLibraryExW, 126)))
                .is_err()
        );
        assert_eq!(failures.load(&path, || Ok(())), Ok(()));
    }

    #[test]
    fn failure_is_reused_until_file_appears_changes_or_disappears() {
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.tmp")
            .join(format!("load-cache-{}", u64::from_le_bytes(nonce)));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("companion");
        let mut failures = Failures::default();
        let mut notices = FailureNotices::default();
        let expected = ProbeError::NegotiationFailed(super::super::NegotiationFailure::Abi);
        for contents in [None, Some("invalid"), Some("different invalid bytes"), None] {
            if let Some(contents) = contents {
                std::fs::write(&path, contents).unwrap();
            } else if path.exists() {
                std::fs::remove_file(&path).unwrap();
            }
            assert!(notices.changed(Some(&path)));
            assert_eq!(
                failures.load::<()>(&path, || Err(expected.clone().into())),
                Err(expected.clone())
            );
            for _ in 0..3 {
                assert!(!notices.changed(Some(&path)));
                assert_eq!(
                    failures.load::<()>(&path, || panic!("cached failure must not reload")),
                    Err(expected.clone())
                );
            }
        }
        std::fs::write(&path, "repaired fixture").unwrap();
        assert!(failures.load(&path, || Ok(7)).is_ok());
        assert_eq!(failures.load(&path, || Ok(8)).unwrap(), 8);
        assert!(notices.changed(None));
        assert!(!notices.changed(None));
        std::fs::remove_dir_all(root).unwrap();
    }
}

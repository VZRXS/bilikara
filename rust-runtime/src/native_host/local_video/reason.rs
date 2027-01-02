// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Only these codes can cross a local-video boundary. In particular no
//! platform message, input, parser error or storage details are forwarded.
use super::super::ApiError;
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    InvalidRequest,
    Forbidden,
    HostOnly,
    LanDisabled,
    LocalMissing,
    SourceChanged,
    Writing,
    Overlap,
    PossibleOriginal,
    Unseekable,
    TooManyFiles,
    UnsupportedFormat,
    UnsupportedCodec,
    UnsupportedLayout,
    Damaged,
    NoAudio,
    Decoder,
    Offline,
    ReadTimeout,
    PermissionLost,
    NotDownloaded,
    MissingComponent,
    ReadFailed,
    WriteFailed,
    SpaceUnknown,
    StorageRestartRequired,
    BackendFailure,
    NoSpace,
}

impl Reason {
    pub(super) fn temporary_read(self) -> bool {
        matches!(
            self,
            Self::ReadFailed | Self::ReadTimeout | Self::BackendFailure
        )
    }

    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::Forbidden => "forbidden",
            Self::HostOnly => "host_only",
            Self::LanDisabled => "lan_disabled",
            Self::LocalMissing => "local_missing",
            Self::SourceChanged => "source_changed",
            Self::Writing => "writing",
            Self::Overlap => "overlap",
            Self::PossibleOriginal => "possible_original",
            Self::Unseekable => "unseekable",
            Self::TooManyFiles => "too_many_files",
            Self::UnsupportedFormat => "unsupported_format",
            Self::UnsupportedCodec => "unsupported_codec",
            Self::UnsupportedLayout => "unsupported_layout",
            Self::Damaged => "damaged",
            Self::NoAudio => "no_audio",
            Self::Decoder => "decoder",
            Self::Offline => "offline",
            Self::ReadTimeout => "read_timeout",
            Self::PermissionLost => "permission_lost",
            Self::NotDownloaded => "not_downloaded",
            Self::MissingComponent => "missing_component",
            Self::ReadFailed => "read_failed",
            Self::WriteFailed => "write_failed",
            Self::SpaceUnknown => "space_unknown",
            Self::StorageRestartRequired => "storage_restart_required",
            Self::BackendFailure => "backend_failure",
            Self::NoSpace => "no_space",
        }
    }

    fn status(self) -> u16 {
        match self {
            Self::InvalidRequest => 400,
            Self::Forbidden | Self::HostOnly | Self::LanDisabled => 403,
            Self::LocalMissing => 404,
            Self::SourceChanged | Self::Writing => 409,
            Self::Overlap
            | Self::PossibleOriginal
            | Self::Unseekable
            | Self::TooManyFiles
            | Self::UnsupportedFormat
            | Self::UnsupportedCodec
            | Self::UnsupportedLayout
            | Self::Damaged
            | Self::NoAudio
            | Self::Decoder => 422,
            Self::Offline
            | Self::ReadTimeout
            | Self::PermissionLost
            | Self::NotDownloaded
            | Self::MissingComponent => 503,
            Self::ReadFailed
            | Self::WriteFailed
            | Self::SpaceUnknown
            | Self::StorageRestartRequired
            | Self::BackendFailure => 500,
            Self::NoSpace => 507,
        }
    }

    pub(super) fn read(error: io::Error) -> Self {
        use io::ErrorKind::*;
        #[cfg(windows)]
        if let Some(code) = error.raw_os_error() {
            use windows_sys::Win32::Foundation::*;
            match code as u32 {
                ERROR_INVALID_DRIVE
                | ERROR_NOT_READY
                | ERROR_BAD_NETPATH
                | ERROR_DEV_NOT_EXIST
                | ERROR_UNEXP_NET_ERR
                | ERROR_NETNAME_DELETED
                | ERROR_BAD_NET_NAME
                | ERROR_DEVICE_UNREACHABLE
                | ERROR_DEVICE_NOT_CONNECTED
                | ERROR_CONNECTION_UNAVAIL
                | ERROR_NETWORK_UNREACHABLE
                | ERROR_HOST_UNREACHABLE
                | ERROR_NOT_CONNECTED => return Self::Offline,
                ERROR_SEM_TIMEOUT | ERROR_TIMEOUT => return Self::ReadTimeout,
                ERROR_CLOUD_FILE_PROVIDER_NOT_RUNNING
                | ERROR_CLOUD_FILE_NETWORK_UNAVAILABLE
                | ERROR_FILE_OFFLINE => return Self::NotDownloaded,
                ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION => return Self::Writing,
                ERROR_CANT_ACCESS_FILE
                | ERROR_CANT_RESOLVE_FILENAME
                | ERROR_NOT_A_REPARSE_POINT
                | ERROR_INVALID_REPARSE_DATA => return Self::PermissionLost,
                _ => {}
            }
        }
        #[cfg(unix)]
        match error.raw_os_error() {
            Some(libc::ELOOP) => return Self::PermissionLost,
            // Only the cloud has it (`desktop/unix/cloud.rs`).
            #[cfg(target_os = "macos")]
            Some(libc::EDEADLK) => return Self::NotDownloaded,
            Some(libc::ENODEV | libc::ENXIO | libc::ESTALE | libc::ENOTCONN) => {
                return Self::Offline;
            }
            _ => {}
        }
        match error.kind() {
            NotFound => Self::LocalMissing,
            NotADirectory | IsADirectory => Self::SourceChanged,
            TimedOut => Self::ReadTimeout,
            NetworkUnreachable | HostUnreachable | NotConnected | ConnectionAborted => {
                Self::Offline
            }
            PermissionDenied => Self::PermissionLost,
            _ => Self::ReadFailed,
        }
    }

    pub(crate) fn write(error: io::Error) -> Self {
        if matches!(
            error.kind(),
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
        ) {
            Self::NoSpace
        } else {
            Self::WriteFailed
        }
    }
}

impl From<Reason> for ApiError {
    fn from(reason: Reason) -> Self {
        Self::new(reason.status(), reason.code(), reason.code())
    }
}

#[test]
fn lost_devices_and_stale_mounts_are_not_missing_files() {
    let timeout = Reason::read(io::ErrorKind::TimedOut.into());
    assert_eq!((timeout.status(), timeout.code()), (503, "read_timeout"));
    let read = |code: i32| Reason::read(io::Error::from_raw_os_error(code));
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::*;
        for code in [
            ERROR_INVALID_DRIVE,
            ERROR_DEV_NOT_EXIST,
            ERROR_BAD_NETPATH,
            ERROR_NOT_READY,
            ERROR_NOT_CONNECTED,
            ERROR_NETWORK_UNREACHABLE,
            ERROR_DEVICE_NOT_CONNECTED,
        ] {
            assert_eq!(read(code as i32), Reason::Offline);
        }
        assert_eq!(read(ERROR_FILE_OFFLINE as i32), Reason::NotDownloaded);
        assert_eq!(read(ERROR_SHARING_VIOLATION as i32), Reason::Writing);
        assert_eq!(read(ERROR_SEM_TIMEOUT as i32), Reason::ReadTimeout);
        assert_eq!(read(ERROR_FILE_NOT_FOUND as i32), Reason::LocalMissing);
    }
    #[cfg(unix)]
    {
        for code in [libc::ENODEV, libc::ENXIO, libc::ESTALE, libc::ENOTCONN] {
            assert_eq!(read(code), Reason::Offline);
        }
        assert_eq!(read(libc::ELOOP), Reason::PermissionLost);
        assert_eq!(read(libc::ENOENT), Reason::LocalMissing);
    }
}

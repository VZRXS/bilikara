// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Shared by the indexer and the cache. The caller owns the input grant and
//! cancellation, and never holds the application lock during media I/O.
use super::Reason;
use crate::experimental_libav::{LibavMetadataProbe, local_video::LocalError};
use bilikara_rust::local_video::Unsupported;

pub(crate) fn load() -> Option<LibavMetadataProbe> {
    let path = crate::media_routing::output_companion()?;
    // SAFETY: only the Host's configured, same-build companion or signed
    // framework can supply this path. The local-video ABI is optional.
    let probe = unsafe { LibavMetadataProbe::load(path) }.ok()?;
    probe.local_video_available().then_some(probe)
}

pub(crate) fn unsupported(cause: Unsupported) -> Reason {
    match cause {
        Unsupported::Container | Unsupported::NoVideo => Reason::UnsupportedFormat,
        Unsupported::VideoCodec | Unsupported::VideoBitDepth => Reason::UnsupportedCodec,
        Unsupported::NoUsableAudio => Reason::NoAudio,
    }
}

/// Callers discard cancellation before reporting an error. A split with
/// evidence of an exhausted disk budget can refine SizeLimit to NoSpace.
pub(crate) fn error(cause: LocalError) -> Reason {
    match cause {
        LocalError::Unavailable => Reason::MissingComponent,
        LocalError::InvalidRequest => Reason::InvalidRequest,
        LocalError::UnsupportedFormat => Reason::UnsupportedFormat,
        LocalError::UnsupportedCodec => Reason::UnsupportedCodec,
        LocalError::UnsupportedLayout | LocalError::SizeLimit => Reason::UnsupportedLayout,
        LocalError::InvalidMedia => Reason::Damaged,
        LocalError::Read => Reason::ReadFailed,
        LocalError::Write => Reason::WriteFailed,
        LocalError::Cancelled | LocalError::BackendFailure => Reason::BackendFailure,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_rejections_are_distinct_from_missing_components_and_io() {
        assert_eq!(unsupported(Unsupported::NoVideo), Reason::UnsupportedFormat);
        assert_eq!(unsupported(Unsupported::NoUsableAudio), Reason::NoAudio);
        assert_eq!(
            unsupported(Unsupported::VideoBitDepth),
            Reason::UnsupportedCodec
        );
        assert_eq!(error(LocalError::Unavailable), Reason::MissingComponent);
        assert_eq!(error(LocalError::InvalidMedia), Reason::Damaged);
        assert_eq!(error(LocalError::Read), Reason::ReadFailed);
        assert_eq!(error(LocalError::Write), Reason::WriteFailed);
        assert_eq!(error(LocalError::SizeLimit), Reason::UnsupportedLayout);
    }
}

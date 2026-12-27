// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Component choice for a platform codec pipeline (the composited cast).
//!
//! Input is what the platform's codec list reports, output is a bounded
//! order and, after a typed failure, the next decoder/encoder pair to try.
//! A component name or a successful configuration never counts as evidence of
//! hardware: without a platform flag the acceleration stays unknown.

/// Candidates kept per role.
pub const MAX_CANDIDATES: usize = 4;
/// Pipelines started for one stream, including a repeat of the same pair.
pub const MAX_ATTEMPTS: usize = 6;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodecCandidate {
    pub name: String,
    /// The component behind an alias; one component is tried once.
    pub canonical: Option<String>,
    /// Platform flags; `None` where the system does not report them.
    pub hardware: Option<bool>,
    pub software_only: Option<bool>,
    pub vendor: Option<bool>,
    /// The platform says this component handles the actual format.
    pub supports_format: bool,
    /// Decodes to, or encodes from, a surface.
    pub surface: bool,
    /// Secure or tunneled only: its frames never reach a texture.
    pub restricted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Acceleration {
    Hardware,
    Software,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidence {
    /// The platform's own codec flags.
    PlatformFlag,
    /// A known software component name; never used to claim hardware.
    ComponentName,
    None,
}

/// What is known about a component's acceleration, and from where.
pub fn acceleration(candidate: &CodecCandidate) -> (Acceleration, Evidence) {
    match (candidate.hardware, candidate.software_only) {
        (Some(true), _) => return (Acceleration::Hardware, Evidence::PlatformFlag),
        (_, Some(true)) => return (Acceleration::Software, Evidence::PlatformFlag),
        // Neither: a hybrid the platform itself does not classify.
        (Some(false), Some(false)) => return (Acceleration::Unknown, Evidence::PlatformFlag),
        _ => {}
    }
    let name = candidate.name.to_ascii_lowercase();
    if name.starts_with("omx.google.")
        || name.starts_with("c2.android.")
        || name.starts_with("c2.google.")
    {
        (Acceleration::Software, Evidence::ComponentName)
    } else {
        (Acceleration::Unknown, Evidence::None)
    }
}

/// Indices to try, best first. Hardware precedes unknown and software, and
/// the platform's own order breaks ties. Components that deny the format stay
/// last instead of disappearing: some devices under-report what they accept.
/// `suspects` failed earlier in this output and move behind their peers.
pub fn rank(candidates: &[CodecCandidate], suspects: &[String]) -> Vec<usize> {
    let mut seen: Vec<String> = Vec::new();
    let mut order: Vec<usize> = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if candidate.name.is_empty() || !candidate.surface || candidate.restricted {
            continue;
        }
        let identity = candidate
            .canonical
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or(&candidate.name)
            .to_ascii_lowercase();
        if seen.contains(&identity) {
            continue;
        }
        seen.push(identity);
        order.push(index);
    }
    order.sort_by_key(|index| {
        let candidate = &candidates[*index];
        (
            suspects.contains(&candidate.name),
            !candidate.supports_format,
            match acceleration(candidate).0 {
                Acceleration::Hardware => 0,
                Acceleration::Unknown => 1,
                Acceleration::Software => 2,
            },
            *index,
        )
    });
    order.truncate(MAX_CANDIDATES);
    order
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecSide {
    Decoder,
    Encoder,
    /// The graphics context, or a failure that names no component.
    Pipeline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecFault {
    /// Creating, configuring or starting the component was refused.
    Rejected,
    /// No free codec instance or memory: may pass once others are released.
    Resources,
    /// No playable output in time, or output stopped.
    Timeout,
    /// The graphics context is gone; a new one may work.
    ContextLost,
    /// Its output cannot continue the already published stream.
    Incompatible,
    /// The media itself: no other component helps.
    Source,
}

/// One started pair, by position in the ranked lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attempt {
    /// `None` for generated pictures, which need no decoder.
    pub decoder: Option<usize>,
    pub encoder: usize,
    pub side: CodecSide,
    pub fault: CodecFault,
}

/// The pair to start next, or `None` when no further attempt is justified.
///
/// A shortage or lost context repeats the same pair once, after the caller
/// released it. Every other failure removes the component it names, or only
/// this pair when it names none. Decoders change before encoders, because a
/// software decoder frees a hardware instance the encoder may be missing.
pub fn next_pair(
    decoders: Option<usize>,
    encoders: usize,
    attempts: &[Attempt],
) -> Option<(Option<usize>, usize)> {
    if attempts.len() >= MAX_ATTEMPTS {
        return None;
    }
    let transient = |fault| matches!(fault, CodecFault::Resources | CodecFault::ContextLost);
    let failures = |decoder: Option<usize>, encoder: usize| {
        attempts
            .iter()
            .filter(|a| a.decoder == decoder && a.encoder == encoder)
            .count()
    };
    if let Some(last) = attempts.last() {
        if last.fault == CodecFault::Source {
            return None;
        }
        if transient(last.fault) && failures(last.decoder, last.encoder) == 1 {
            return Some((last.decoder, last.encoder));
        }
    }
    let excluded = |side, index| {
        attempts.iter().any(|a| {
            a.side == side
                && !transient(a.fault)
                && match side {
                    CodecSide::Decoder => a.decoder == index,
                    _ => Some(a.encoder) == index,
                }
        })
    };
    let choices: Vec<Option<usize>> = match decoders {
        None => vec![None],
        Some(count) => (0..count).map(Some).collect(),
    };
    (0..encoders)
        .filter(|encoder| !excluded(CodecSide::Encoder, Some(*encoder)))
        .flat_map(|encoder| choices.iter().map(move |decoder| (*decoder, encoder)))
        .find(|(decoder, encoder)| {
            !(decoder.is_some() && excluded(CodecSide::Decoder, *decoder))
                && failures(*decoder, *encoder) == 0
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codec(name: &str, hardware: Option<bool>) -> CodecCandidate {
        CodecCandidate {
            name: name.into(),
            hardware,
            software_only: hardware.map(|hardware| !hardware),
            supports_format: true,
            surface: true,
            ..Default::default()
        }
    }
    fn names(candidates: &[CodecCandidate], suspects: &[String]) -> Vec<String> {
        rank(candidates, suspects)
            .into_iter()
            .map(|index| candidates[index].name.clone())
            .collect()
    }
    fn failed(
        decoder: Option<usize>,
        encoder: usize,
        side: CodecSide,
        fault: CodecFault,
    ) -> Attempt {
        Attempt {
            decoder,
            encoder,
            side,
            fault,
        }
    }

    #[test]
    fn hardware_comes_first_and_only_platform_flags_prove_it() {
        let list = [
            codec("c2.android.avc.encoder", Some(false)),
            codec("c2.vendor.avc.encoder", Some(true)),
        ];
        assert_eq!(
            names(&list, &[]),
            ["c2.vendor.avc.encoder", "c2.android.avc.encoder"]
        );
        assert_eq!(
            acceleration(&list[1]),
            (Acceleration::Hardware, Evidence::PlatformFlag)
        );
        // Before Android 10 there are no flags: a vendor-looking name stays
        // unknown, while Google's software components are recognizable.
        assert_eq!(
            acceleration(&codec("OMX.qcom.video.encoder.avc", None)),
            (Acceleration::Unknown, Evidence::None)
        );
        assert_eq!(
            acceleration(&codec("OMX.google.h264.encoder", None)),
            (Acceleration::Software, Evidence::ComponentName)
        );
        let mut hybrid = codec("c2.vendor.hybrid", Some(false));
        hybrid.software_only = Some(false);
        assert_eq!(
            acceleration(&hybrid),
            (Acceleration::Unknown, Evidence::PlatformFlag)
        );
    }

    #[test]
    fn aliases_restricted_and_surfaceless_components_are_removed() {
        let mut alias = codec("OMX.vendor.avc.encoder", Some(true));
        alias.canonical = Some("c2.vendor.avc.encoder".into());
        let mut canonical = codec("c2.vendor.avc.encoder", Some(true));
        canonical.canonical = Some("C2.vendor.avc.encoder".into());
        let mut secure = codec("c2.vendor.avc.decoder.secure", Some(true));
        secure.restricted = true;
        let mut buffers = codec("c2.vendor.buffers", Some(true));
        buffers.surface = false;
        let list = [
            alias,
            canonical,
            secure,
            buffers,
            codec("c2.android.avc.encoder", Some(false)),
            CodecCandidate::default(),
        ];
        assert_eq!(
            names(&list, &[]),
            ["OMX.vendor.avc.encoder", "c2.android.avc.encoder"]
        );
    }

    #[test]
    fn an_unreported_format_or_an_earlier_failure_only_lowers_the_rank() {
        let mut denies = codec("c2.vendor.denies", Some(true));
        denies.supports_format = false;
        let list = [
            denies,
            codec("c2.vendor.first", Some(true)),
            codec("c2.vendor.second", Some(true)),
            codec("c2.android.avc.decoder", Some(false)),
        ];
        assert_eq!(
            names(&list, &["c2.vendor.first".into()]),
            [
                "c2.vendor.second",
                "c2.android.avc.decoder",
                "c2.vendor.denies",
                "c2.vendor.first",
            ]
        );
        let many: Vec<_> = (0..9)
            .map(|n| codec(&format!("c{n}"), Some(true)))
            .collect();
        assert_eq!(rank(&many, &[]).len(), MAX_CANDIDATES);
        assert!(rank(&[], &[]).is_empty());
    }

    #[test]
    fn a_refused_encoder_moves_on_without_blaming_the_decoder() {
        use CodecFault::*;
        use CodecSide::*;
        assert_eq!(next_pair(Some(2), 2, &[]), Some((Some(0), 0)));
        let first = failed(Some(0), 0, Encoder, Rejected);
        assert_eq!(next_pair(Some(2), 2, &[first]), Some((Some(0), 1)));
        let second = failed(Some(0), 1, Encoder, Rejected);
        assert_eq!(next_pair(Some(2), 2, &[first, second]), None);
        // A generated picture needs no decoder.
        assert_eq!(next_pair(None, 2, &[]), Some((None, 0)));
        assert_eq!(
            next_pair(None, 2, &[failed(None, 0, Encoder, Timeout)]),
            Some((None, 1))
        );
        assert_eq!(next_pair(Some(0), 2, &[]), None, "no decoder at all");
        assert_eq!(next_pair(Some(1), 0, &[]), None, "no encoder at all");
    }

    #[test]
    fn a_shortage_repeats_once_then_changes_the_decoder_first() {
        use CodecFault::*;
        use CodecSide::*;
        let short = failed(Some(0), 0, Encoder, Resources);
        assert_eq!(next_pair(Some(2), 2, &[short]), Some((Some(0), 0)));
        assert_eq!(next_pair(Some(2), 2, &[short, short]), Some((Some(1), 0)));
        let software = failed(Some(1), 0, Encoder, Resources);
        assert_eq!(
            next_pair(Some(2), 2, &[short, short, software, software]),
            Some((Some(0), 1))
        );
        let lost = failed(Some(0), 0, Pipeline, ContextLost);
        assert_eq!(next_pair(Some(1), 1, &[lost]), Some((Some(0), 0)));
        assert_eq!(next_pair(Some(1), 1, &[lost, lost]), None);
    }

    #[test]
    fn unnamed_failures_exclude_one_pair_and_media_failures_stop() {
        use CodecFault::*;
        use CodecSide::*;
        let unnamed = failed(Some(0), 0, Pipeline, Timeout);
        assert_eq!(next_pair(Some(2), 1, &[unnamed]), Some((Some(1), 0)));
        assert_eq!(
            next_pair(Some(4), 4, &[failed(Some(0), 0, Decoder, Source)]),
            None
        );
        let decoder = failed(Some(0), 0, Decoder, Incompatible);
        assert_eq!(next_pair(Some(2), 2, &[decoder]), Some((Some(1), 0)));
    }

    #[test]
    fn every_failure_sequence_ends_within_the_attempt_limit() {
        use CodecFault::*;
        for fault in [Rejected, Resources, Timeout, ContextLost, Incompatible] {
            for side in [CodecSide::Decoder, CodecSide::Encoder, CodecSide::Pipeline] {
                let mut attempts = Vec::new();
                while let Some((decoder, encoder)) = next_pair(Some(4), 4, &attempts) {
                    attempts.push(failed(decoder, encoder, side, fault));
                    assert!(attempts.len() <= MAX_ATTEMPTS);
                }
                assert!(!attempts.is_empty());
            }
        }
    }
}

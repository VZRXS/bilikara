// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Typed failures of the composited video pipeline.
use bilikara_rust::codec_selection::{CodecFault, CodecSide};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// The media itself cannot be read or decoded; the pipeline is fine.
    Source,
    /// Creating, configuring or starting a component was refused.
    Initialization,
    /// No free codec instance or memory.
    Resources,
    /// Started, but no playable first picture in time.
    FirstFrameTimeout,
    /// Output stopped while the program was running.
    Stalled,
    GpuContextLost,
    /// Works, but slower than the song plays.
    Overloaded,
    /// The output no longer matches the parameters already published.
    IncompatibleParameters,
    Backend,
    Cancelled,
}
impl FailureKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Initialization => "initialization",
            Self::Resources => "resources",
            Self::FirstFrameTimeout => "first_frame_timeout",
            Self::Stalled => "stalled",
            Self::GpuContextLost => "gpu_context_lost",
            Self::Overloaded => "overloaded",
            Self::IncompatibleParameters => "incompatible_parameters",
            Self::Backend => "backend",
            Self::Cancelled => "cancelled",
        }
    }
    fn from_code(code: &str) -> Option<Self> {
        [
            Self::Source,
            Self::Initialization,
            Self::Resources,
            Self::FirstFrameTimeout,
            Self::Stalled,
            Self::GpuContextLost,
            Self::Overloaded,
            Self::IncompatibleParameters,
            Self::Backend,
            Self::Cancelled,
        ]
        .into_iter()
        .find(|kind| kind.code() == code)
    }
    pub(crate) fn fault(self) -> CodecFault {
        match self {
            Self::Source => CodecFault::Source,
            Self::Resources => CodecFault::Resources,
            Self::FirstFrameTimeout | Self::Stalled => CodecFault::Timeout,
            Self::GpuContextLost => CodecFault::ContextLost,
            Self::IncompatibleParameters => CodecFault::Incompatible,
            Self::Initialization | Self::Backend | Self::Overloaded | Self::Cancelled => {
                CodecFault::Rejected
            }
        }
    }
    /// Why the composited picture was refused, for the Host's explanation.
    /// `None` keeps the generic failure: the media or the user ended it.
    pub(crate) fn refusal(self) -> Option<&'static str> {
        match self {
            Self::Initialization | Self::IncompatibleParameters | Self::Backend => {
                Some("composite_encoder_failed")
            }
            Self::Resources => Some("composite_resources"),
            Self::FirstFrameTimeout | Self::Stalled => Some("composite_timeout"),
            Self::GpuContextLost => Some("composite_gpu"),
            Self::Overloaded => Some("composite_overload"),
            Self::Source | Self::Cancelled => None,
        }
    }
}

pub(crate) fn side_code(side: CodecSide) -> &'static str {
    match side {
        CodecSide::Decoder => "decoder",
        CodecSide::Encoder => "encoder",
        CodecSide::Pipeline => "pipeline",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    pub side: CodecSide,
    /// The component the platform named, already sanitized.
    pub component: Option<String>,
    /// Local log text only; never exported.
    pub detail: String,
}
impl Failure {
    pub fn new(kind: FailureKind, side: CodecSide, detail: impl Into<String>) -> Self {
        Self {
            kind,
            side,
            component: None,
            detail: detail.into(),
        }
    }
    pub fn cancelled() -> Self {
        Self::new(FailureKind::Cancelled, CodecSide::Pipeline, "cancelled")
    }
    /// A platform bridge failure: `codec-failure|kind|side|component|detail`
    /// anywhere in the exception text. Anything else is an unnamed backend
    /// failure, never a claim about a component.
    pub fn parse(text: &str) -> Self {
        let parsed = text.split_once("codec-failure|").and_then(|(_, rest)| {
            let mut fields = rest.splitn(4, '|');
            let kind = FailureKind::from_code(fields.next()?)?;
            let side = match fields.next()? {
                "decoder" => CodecSide::Decoder,
                "encoder" => CodecSide::Encoder,
                "pipeline" => CodecSide::Pipeline,
                _ => return None,
            };
            let component = fields.next()?;
            Some(Self {
                kind,
                side,
                component: (!component.is_empty()).then(|| component_name(component)),
                detail: fields.next()?.chars().take(300).collect(),
            })
        });
        parsed.unwrap_or_else(|| {
            Self::new(
                FailureKind::Backend,
                CodecSide::Pipeline,
                text.chars().take(300).collect::<String>(),
            )
        })
    }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} ({}{}{}): {}",
            self.kind.code(),
            side_code(self.side),
            if self.component.is_some() { " " } else { "" },
            self.component.as_deref().unwrap_or_default(),
            self.detail
        )
    }
}

/// Codec component names are vendor text in an exported report: keep only
/// the shape real component names have.
pub fn component_name(name: &str) -> String {
    if (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        name.to_owned()
    } else {
        "unrecognized".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_failures_are_typed_and_foreign_text_claims_nothing() {
        let failure = Failure::parse(
            "java.lang.IllegalStateException: codec-failure|resources|encoder|c2.vendor.avc.encoder|1100|busy",
        );
        assert_eq!(failure.kind, FailureKind::Resources);
        assert_eq!(failure.side, CodecSide::Encoder);
        assert_eq!(failure.component.as_deref(), Some("c2.vendor.avc.encoder"));
        assert_eq!(failure.detail, "1100|busy");
        for text in [
            "java.lang.NullPointerException",
            "codec-failure|melted|encoder|x|y",
            "codec-failure|stalled|nowhere|x|y",
            "codec-failure|stalled",
        ] {
            let failure = Failure::parse(text);
            assert_eq!(failure.kind, FailureKind::Backend, "{text}");
            assert_eq!(failure.side, CodecSide::Pipeline);
            assert_eq!(failure.component, None);
        }
        assert_eq!(component_name("/data/user/0/x"), "unrecognized");
        assert_eq!(component_name(&"a".repeat(65)), "unrecognized");
    }
}

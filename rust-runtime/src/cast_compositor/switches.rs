//! Internal switches for transcode paths that no device has confirmed yet.
//! Rust reads them once per published output; the companion only sees what
//! the request allows.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Switches {
    /// Offer NV12 to Windows' hardware H.264 encoder.
    pub mf_nv12: bool,
}
impl Switches {
    pub fn read() -> Self {
        Self {
            mf_nv12: std::env::var_os("BILIKARA_CAST_MF_NV12").is_some_and(|v| v == "on"),
        }
    }
    /// `BmL2Request.allow`.
    pub(crate) fn wire(self) -> u32 {
        u32::from(self.mf_nv12)
    }
}

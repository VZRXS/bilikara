// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Shared HTTP transport setup. Desktop keeps the platform trust store. Android
//! uses Mozilla's compiled root certificates, so networking does not depend on
//! a JVM/class-loader initialization hook. Chain, hostname and expiry validation
//! remain enabled; updating the app also updates this locked trust-store package.
#[cfg(test)]
pub(crate) static TEST_ROOT: std::sync::OnceLock<reqwest::Certificate> = std::sync::OnceLock::new();

pub(crate) fn builder() -> reqwest::blocking::ClientBuilder {
    let builder = reqwest::blocking::Client::builder();
    #[cfg(test)]
    let builder = if let Some(cert) = TEST_ROOT.get() {
        builder.tls_certs_only([cert.clone()])
    } else {
        builder
    };
    #[cfg(target_os = "android")]
    let builder =
        builder.tls_certs_only(webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().map(|der| {
            reqwest::Certificate::from_der(der.as_ref())
                .expect("compiled Mozilla root certificate must be valid DER")
        }));
    builder
}

pub(crate) fn async_builder() -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder();
    #[cfg(target_os = "android")]
    let builder =
        builder.tls_certs_only(webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().map(|der| {
            reqwest::Certificate::from_der(der.as_ref())
                .expect("compiled Mozilla root certificate must be valid DER")
        }));
    builder
}

#[cfg(feature = "native-host")]
pub(crate) fn release_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5
            || (attempt
                .previous()
                .first()
                .is_some_and(|url| url.scheme() == "https")
                && attempt.url().scheme() != "https")
        {
            attempt.error("release redirect rejected")
        } else {
            attempt.follow()
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn client_builds_without_platform_initialization() {
        super::builder().build().expect("HTTP client");
    }
}

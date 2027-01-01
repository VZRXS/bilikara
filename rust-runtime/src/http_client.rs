// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Shared HTTP transport setup. Desktop keeps the platform trust store. Android
//! uses Mozilla's compiled root certificates, so networking does not depend on
//! a JVM/class-loader initialization hook. Chain, hostname and expiry validation
//! remain enabled; updating the app also updates this locked trust-store package.
#[cfg(test)]
pub(crate) static TEST_ROOT: std::sync::OnceLock<reqwest::Certificate> = std::sync::OnceLock::new();

const CREDENTIALS: [&str; 3] = ["cookie", "authorization", "proxy-authorization"];

pub(crate) fn credential_header(name: &str) -> bool {
    CREDENTIALS
        .iter()
        .any(|key| name.trim().eq_ignore_ascii_case(key))
}

pub(crate) fn has_credentials<'a>(url: &str, mut names: impl Iterator<Item = &'a str>) -> bool {
    names.any(credential_header)
        || reqwest::Url::parse(url.trim())
            .is_ok_and(|url| !url.username().is_empty() || url.password().is_some())
}

pub(crate) fn remove_credentials(headers: &mut reqwest::header::HeaderMap) {
    for name in CREDENTIALS {
        headers.remove(name);
    }
}

pub(crate) fn credential_redirects(policy: reqwest::redirect::Policy) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        // reqwest 0.13.4 strips credentials on a change of origin, including
        // HTTPS -> HTTP. tower-http 0.6.11 clones the *initial* headers on
        // every hop. A same-origin HTTP hop after a downgrade would restore
        // them, and the policy cannot edit that request. Refuse just that hop.
        let next = attempt.url();
        let previous = attempt.previous();
        if next.scheme() == "http"
            && previous.first().is_some_and(|url| url.scheme() == "https")
            && previous
                .last()
                .is_some_and(|url| url.origin() == next.origin())
        {
            return attempt.error("unsafe HTTP redirect after HTTPS downgrade");
        }
        policy.redirect(attempt)
    })
}

// Keep credentials out of client defaults, which reqwest adds after build().
pub(crate) fn build_request(
    builder: reqwest::blocking::RequestBuilder,
) -> Result<reqwest::blocking::Request, reqwest::Error> {
    let mut request = builder.build()?;
    if request.url().scheme() != "https" {
        remove_credentials(request.headers_mut());
    }
    Ok(request)
}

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

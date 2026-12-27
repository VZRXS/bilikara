// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Which account services take the account statistics of v2. The list says who
//! may be asked at all. A reply of v1 says whether that service takes them
//! now, and only decides whether the next start may upgrade the library.
use super::*;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

/// Compared as a whole with what `valid_root` makes of an address: scheme and
/// host in lower case, no default port, no slash at the end. A service that was
/// named once stays: libraries that were upgraded for it depend on it.
const SERVICES: &[&str] = &["https://sync.kevinx96.icu"];
const HEADER: &str = "x-bilikara-stats";
const VERSION: &str = "v2.2";
const FILE: &str = "stats-service.json";

/// What the service of the last start declared.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Declared {
    schema_version: u32,
    service: String,
    stats: String,
}

#[cfg(test)]
pub(super) static ONLY_NAMED: AtomicBool = AtomicBool::new(false);

/// `root` comes from `root()`, which admits HTTP only for the loopback of a
/// debug build. That is how a Host is tried with a service on this machine.
pub(in crate::native_host) fn listed(root: &str) -> bool {
    #[cfg(test)]
    if ONLY_NAMED.load(Ordering::Acquire) {
        return SERVICES.contains(&root);
    }
    SERVICES.contains(&root) || (cfg!(debug_assertions) && root.starts_with("http://"))
}

/// Once a library is upgraded it uses a listed service for good, whatever that
/// service declares or answers. No other address gets any of its records.
pub(in crate::native_host) fn admit(app: &mut AppState) {
    let root = app.sync_store().map(|s| s.root.clone());
    if let Ok(root) = root
        && listed(&root)
    {
        app.admit_stats(root);
    }
}

/// The service that declared the new statistics, if the file can be used.
fn declared(directory: &Path) -> Option<String> {
    let path = directory.join(FILE);
    crate::native_host_storage::regular_sidecar(&path).ok()?;
    let mut bytes = Vec::new();
    let file = fs::File::open(path).ok()?;
    file.take(4097).read_to_end(&mut bytes).ok()?;
    let saved: Declared = serde_json::from_slice(&bytes).ok()?;
    (bytes.len() <= 4096 && saved.schema_version == 1 && saved.stats == VERSION)
        .then_some(saved.service)
}

/// The saved login whose library this start may upgrade. Reads files of this
/// Host only. Storage checks the account itself, once it holds the lock.
pub(in crate::native_host) fn upgrade_account(directory: &Path, desktop: bool) -> Option<String> {
    let service = declared(directory)?;
    let saved = preferences::load(directory, desktop).ok()?;
    if !listed(&service) || root(&saved.user_sync_base_url, desktop) != service {
        return None;
    }
    let cookie = if desktop {
        login::load_desktop(directory)
    } else {
        login::load(directory)
    };
    extract(&cookie.ok()?, None).ok()?
}

pub(super) fn declares(headers: &reqwest::header::HeaderMap) -> bool {
    let mut values = headers.get_all(HEADER).iter();
    values.next().is_some_and(|v| v == VERSION) && values.next().is_none()
}

/// After a complete v1 read. A failed one says nothing about the service, and
/// an upgraded library no longer asks.
pub(super) fn heard(g: u64, declares: bool) {
    let host = with_app(|app| {
        let s = app.sync_store()?;
        check(s, g)?;
        let old = app.stats_v2_store().is_none() && listed(&s.root);
        let directory = app.storage_directory().filter(|_| old);
        Ok(directory.map(|d| (d.to_owned(), s.root.clone())))
    });
    let Ok(Some((directory, service))) = host else {
        return;
    };
    if (declared(&directory).as_ref() == Some(&service)) == declares {
        return;
    }
    let path = directory.join(FILE);
    let saved = if declares {
        serde_json::to_vec(&Declared {
            schema_version: 1,
            service,
            stats: VERSION.into(),
        })
        .map_err(std::io::Error::from)
        .and_then(|bytes| crate::native_host_storage::publish_sidecar(&directory, &path, &bytes))
    } else {
        fs::remove_file(path)
    };
    if saved.is_err() {
        eprintln!("[account-stats] the declaration of the service was not saved");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue};

    const LOCAL: &str = "http://127.0.0.1:9";
    const OFFICIAL: &str = preferences::RELEASE_USER_SYNC_BASE_URL;

    #[test]
    fn only_the_exact_declaration_counts() {
        let with = |values: &[&'static str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append("X-Bilikara-Stats", HeaderValue::from_static(value));
            }
            declares(&headers)
        };
        assert!(with(&["v2.2"]));
        for values in [
            &[][..],
            &[""],
            &["v2"],
            &["V2.2"],
            &["v2.2, v3"],
            &["v2.3"],
            &["v2.2", "v2.2"],
            &["v2.2", "v3"],
        ] {
            assert!(!with(values), "{values:?}");
        }
    }

    #[test]
    fn a_release_names_the_service_that_it_syncs_with_and_no_other() {
        assert_eq!(SERVICES, [OFFICIAL]);
        let takes = |address: &str| valid_root(address).is_some_and(|root| listed(&root));
        for address in [
            OFFICIAL,
            "https://sync.kevinx96.icu/",
            "https://sync.kevinx96.icu:443",
            " HTTPS://Sync.KevinX96.ICU:443/ ",
        ] {
            assert!(takes(address), "{address}");
        }
        for address in [
            "",
            "sync.kevinx96.icu",
            "http://sync.kevinx96.icu",
            "https://sync.kevinx96.icu:8443",
            "https://sync.kevinx96.icu:80",
            "https://sync.kevinx96.icu.",
            "https://sync.kevinx96.icu/v2",
            "https://sync.kevinx96.icu/?a",
            "https://sync.kevinx96.icu@example.invalid",
            "https://user@sync.kevinx96.icu",
            "https://sync.kevinx96.icu.example.invalid",
            "https://test.sync.kevinx96.icu",
            "https://sync-test.kevinx96.icu",
            "https://kevinx96.icu",
            "https://sync.kevinx96.icu.cn",
            "https://sync.kevinx96.\u{456}cu",
            "https://example.invalid",
        ] {
            assert!(!takes(address), "{address}");
        }
    }

    #[test]
    fn only_an_upgraded_library_at_a_listed_service_is_admitted() {
        for (root, upgraded, admitted) in [
            (LOCAL, true, true),
            (LOCAL, false, false),
            (OFFICIAL, true, true),
            (OFFICIAL, false, false),
            ("", true, false),
            ("https://example.invalid", true, false),
            ("https://sync.kevinx96.icu:8443", true, false),
        ] {
            let mut seed: crate::app_state::AppStateSeed = serde_json::from_value(json!({
                "session_started_at":1,"updated_at":1,"session_played_file":"test.json"
            }))
            .unwrap();
            seed.user_sync.root = root.into();
            seed.user_sync.login(Some("42".into()), "ready");
            seed.stats_v2 = upgraded.then(Default::default);
            let mut app = AppState::default();
            app.native_execute(crate::app_state::AppStateRequest::Initialize {
                schema_version: 1,
                state: Box::new(seed),
            })
            .unwrap();
            admit(&mut app);
            assert_eq!(app.stats_enabled(), admitted, "{root} {upgraded}");
            let elsewhere = upgraded && !admitted && !root.is_empty();
            assert_eq!(app.stats_unsupported(), elsewhere, "{root} {upgraded}");
        }
    }

    #[test]
    fn a_library_may_be_upgraded_only_for_the_declared_service_and_the_saved_login() {
        let home = crate::native_host_storage::upgrade::Fixture::new();
        let dir = home.dir();
        fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, value: &Value| {
            fs::write(dir.join(name), value.to_string()).unwrap();
        };
        let login = |cookie: &str| json!({"schema_version":1,"cookie":cookie});
        let saved = login("DedeUserID=42; SESSDATA=test; bili_jct=test");
        let account = || upgrade_account(&dir, false);
        write("bilibili-login.json", &saved);
        let sync_with = |address: &str| {
            let cache = preferences::load(&dir, false).unwrap().cache;
            preferences::save(&dir, &cache, None, false, false, address).unwrap();
        };
        sync_with(&format!("{OFFICIAL}/"));
        assert_eq!(account(), None, "being named is not enough");
        write(
            FILE,
            &json!({"schema_version":1,"service":OFFICIAL,"stats":"v2.2"}),
        );
        assert_eq!(account().as_deref(), Some("42"));
        sync_with(LOCAL);
        assert_eq!(account(), None, "declared by another service");
        fs::remove_file(dir.join(FILE)).unwrap();
        assert_eq!(account(), None, "nothing was declared");
        let good = json!({"schema_version":1,"service":LOCAL,"stats":"v2.2"});
        for bad in [
            json!({"schema_version":2,"service":LOCAL,"stats":"v2.2"}),
            json!({"schema_version":1,"service":LOCAL,"stats":"v3"}),
            json!({"schema_version":1,"service":LOCAL,"stats":"v2.2","more":1}),
            json!({"schema_version":1,"service":"http://127.0.0.1:10","stats":"v2.2"}),
            json!({"schema_version":1,"service":"https://example.invalid","stats":"v2.2"}),
            json!(" ".repeat(5000)),
        ] {
            write(FILE, &bad);
            assert_eq!(account(), None, "{bad}");
        }
        write(FILE, &good);
        assert_eq!(account().as_deref(), Some("42"));
        write("bilibili-login.json", &login(""));
        assert_eq!(account(), None, "signed out");
        write("bilibili-login.json", &saved);
        fs::remove_file(dir.join(FILE)).unwrap();
        fs::create_dir(dir.join(FILE)).unwrap();
        assert_eq!(account(), None);
    }
}

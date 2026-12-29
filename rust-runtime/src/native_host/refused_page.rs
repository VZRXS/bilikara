// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a person sees who opens the Host's own page without its credential: a
//! page in words. A script that asks gets the ordinary JSON answer.
use super::ApiError;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{Html, IntoResponse, Response};

struct Words {
    language: &'static str,
    expired: [&'static str; 3],
    remote: [&'static str; 3],
}

const WORDS: [Words; 3] = [
    Words {
        language: "zh-CN",
        expired: [
            "页面已失效",
            "请完全关闭 bilikara，再重新打开。歌单和设置都会保留。",
            "重新载入",
        ],
        remote: [
            "这是 Host 的页面",
            "手机点歌请使用点歌页面。",
            "打开点歌页面",
        ],
    },
    Words {
        language: "ja",
        expired: [
            "ページの有効期限が切れました",
            "bilikara を完全に終了してから開き直してください。曲のリストと設定は残ります。",
            "再読み込み",
        ],
        remote: [
            "ここは Host の画面です",
            "スマートフォンからはリクエスト用のページをご利用ください。",
            "リクエスト用のページを開く",
        ],
    },
    Words {
        language: "en",
        expired: [
            "This page has expired",
            "Close bilikara completely and open it again. Your songs and settings are kept.",
            "Reload",
        ],
        remote: [
            "This is the Host’s page",
            "Phones request songs on the Remote page.",
            "Open the Remote page",
        ],
    },
];

/// The first language of the browser that is ours, else English.
fn words(headers: &HeaderMap) -> &'static Words {
    let wanted = headers
        .get("accept-language")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let ours = wanted.split(',').find_map(|tag| {
        let tag = tag.trim().get(..2)?.to_ascii_lowercase();
        WORDS.iter().find(|words| words.language.starts_with(&tag))
    });
    ours.unwrap_or(&WORDS[2])
}

/// Whether a person opens the Host's page, and not a script.
pub(super) fn opened(method: &Method, path: &str, headers: &HeaderMap) -> bool {
    let document = headers
        .get("accept")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("text/html"));
    method == Method::GET && matches!(path, "/" | "/index.html") && document
}

/// No credential, address or reason of the refusal appears in it.
pub(super) fn response(headers: &HeaderMap, loopback: bool, error: &ApiError) -> Response {
    let words = words(headers);
    let ([title, text, action], target) = if loopback {
        // The packaged start of the iPhone's shell asks for a new entry by itself.
        let start = cfg!(target_os = "ios").then_some("tauri://localhost/ios-startup.html");
        (words.expired, start)
    } else {
        (words.remote, Some("/remote"))
    };
    let link = target.map_or(String::new(), |target| {
        format!(r#"<p><a href="{target}">{action}</a></p>"#)
    });
    let language = words.language;
    let mut response = Html(format!(
        r#"<!doctype html><html lang="{language}"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover"><meta name="color-scheme" content="light dark"><title>bilikara</title><style>body{{min-height:100vh;box-sizing:border-box;margin:0;padding:24px;display:flex;flex-direction:column;align-items:center;justify-content:center;text-align:center;font:16px/24px system-ui,sans-serif;background:#f7f0e7;color:#241c18}}h1{{margin:0;font-size:24px;line-height:32px}}p{{max-width:360px;margin:12px 0 0}}a{{display:inline-block;padding:10px 20px;border-radius:14px;background:#d05a3f;color:#fff;text-decoration:none}}@media (prefers-color-scheme:dark){{body{{background:#171412;color:#f4ece4}}}}</style><body><h1>{title}</h1><p>{text}</p>{link}</body></html>"#
    ))
    .into_response();
    *response.status_mut() = StatusCode::from_u16(error.status).unwrap_or(StatusCode::FORBIDDEN);
    response.headers_mut().insert(
        "content-security-policy",
        "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"
            .parse()
            .expect("fixed policy"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(accept: &str, language: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("accept", accept.parse().unwrap());
        headers.insert("accept-language", language.parse().unwrap());
        headers
    }

    async fn text(headers: &HeaderMap, loopback: bool) -> (StatusCode, String) {
        let error = ApiError::new(403, "forbidden", "请重新打开手机点歌页面");
        let response = response(headers, loopback, &error);
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[test]
    fn only_a_person_who_opens_the_page_gets_words() {
        let page = asked("text/html,application/xhtml+xml", "zh-CN");
        assert!(opened(&Method::GET, "/", &page));
        assert!(opened(&Method::GET, "/index.html", &page));
        assert!(!opened(&Method::GET, "/api/state", &page));
        assert!(!opened(&Method::POST, "/", &page));
        assert!(!opened(&Method::GET, "/", &asked("*/*", "zh-CN")));
        assert!(!opened(&Method::GET, "/", &HeaderMap::new()));
    }

    #[tokio::test]
    async fn the_page_speaks_the_language_of_the_browser_and_names_no_code() {
        for (language, title) in [
            ("zh-CN,zh;q=0.9", "页面已失效"),
            ("ja-JP,en;q=0.5", "ページの有効期限が切れました"),
            ("fr-FR,fr;q=0.9", "This page has expired"),
            ("de,ja;q=0.5", "ページの有効期限が切れました"),
        ] {
            let (status, body) = text(&asked("text/html", language), true).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            assert!(body.contains(title), "{language}");
            assert!(!body.contains("forbidden") && !body.contains("bootstrap"));
            assert!(!body.contains("/remote"), "this machine is the Host");
        }
        let (_, phone) = text(&asked("text/html", "zh-CN"), false).await;
        assert!(phone.contains(r#"<a href="/remote">打开点歌页面</a>"#));
    }
}

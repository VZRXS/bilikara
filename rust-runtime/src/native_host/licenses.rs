// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The license texts that every copy of the program has to carry. The settings show
//! them, because nobody can open the files of a package on a phone.

/// `GET /licenses/<name>.txt`
pub(super) fn text(path: &str) -> Option<String> {
    let parts: &[(&str, &str)] = match path.strip_prefix("licenses/")? {
        "bilikara.txt" => &[
            ("bilikara", include_str!("../../../NOTICE")),
            ("Apache License 2.0", include_str!("../../../LICENSE")),
            (
                "Parts that came under the MIT License",
                include_str!("../../../third_party/bilikara-MIT-LICENSE.txt"),
            ),
        ],
        "ffmpeg.txt" => &[(
            "FFmpeg",
            include_str!("../../../third_party/FFmpeg-LGPL-2.1.txt"),
        )],
        "notices.txt" => &[(
            "Third-party components",
            include_str!("../../../THIRD_PARTY_NOTICES.md"),
        )],
        "components.txt" => &[
            (
                "Signalsmith Stretch and Linear",
                include_str!("../../../media-libav/signalsmith/LICENSE.txt"),
            ),
            ("Jungle (pitch in the browser)", jungle()),
            (
                "qrcode-generator",
                include_str!("../../../static/qrcode-generator.LICENSE"),
            ),
            (
                "zxing-wasm and zxing-cpp",
                include_str!("../../../static/zxing-reader.LICENSE"),
            ),
            ("jsQR", include_str!("../../../static/qr-decoder.LICENSE")),
            ("hls.js", include_str!("../../../static/vendor/hls/LICENSE")),
            (
                "YouTube",
                include_str!("../../../static/youtube-native-LICENSES.txt"),
            ),
            (
                "Source Han Sans",
                include_str!("../../../third_party/SourceHanSans-LICENSE.txt"),
            ),
            (
                "ebur128",
                include_str!("../../../third_party/ebur128-LICENSE.txt"),
            ),
            (
                "Symphonia",
                include_str!("../../../static/vendor/symphonia/LICENSE.txt"),
            ),
            (
                "Rust crates",
                include_str!("../../../third_party/rust-crates-LICENSES.txt"),
            ),
        ],
        _ => return None,
    };
    Some(
        parts
            .iter()
            .map(|(name, text)| format!("===== {name} =====\n\n{}\n", text.trim_end()))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("\r\n", "\n"),
    )
}

/// Its license is the comment at its head.
fn jungle() -> &'static str {
    let source = include_str!("../../../static/jungle.js");
    let end = source
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("//"))
        .map(str::len)
        .sum();
    &source[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_is_there_and_nothing_else_is() {
        for (name, words) in [
            (
                "bilikara",
                [
                    "Copyright 2026 bilikara contributors",
                    "Apache License",
                    "MIT License",
                ],
            ),
            (
                "ffmpeg",
                [
                    "GNU LESSER GENERAL PUBLIC LICENSE",
                    "Version 2.1",
                    "END OF TERMS",
                ],
            ),
            ("notices", ["FFmpeg", "LGPL-2.1-or-later", "Signalsmith"]),
            (
                "components",
                [
                    "Geraint Luff",
                    "SIL OPEN FONT LICENSE",
                    "Mozilla Public License",
                ],
            ),
            (
                "components",
                [
                    "Copyright 2012, Google Inc.",
                    "Kazuhiko Arase",
                    "Dailymotion",
                ],
            ),
        ] {
            let text = text(&format!("licenses/{name}.txt")).unwrap();
            for word in words {
                assert!(text.contains(word), "{name}: {word}");
            }
        }
        for path in [
            "licenses/",
            "licenses/../LICENSE",
            "licenses/other.txt",
            "LICENSE",
        ] {
            assert!(text(path).is_none(), "{path}");
        }
    }
}

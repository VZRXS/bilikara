// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The prebuilt Skia archive of test builds with the feature `cast-skia`.
//! Its build script would download without any check, or compile Skia when no
//! archive fits. This verifies one pinned archive first; the build then reads
//! only that file.
use crate::{
    Result, files,
    mobile_libav::{digest, execute},
};
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Of `skia-bindings`, as locked in rust-runtime/Cargo.lock.
const VERSION: &str = "0.159.0";
const COMMIT: &str = "3efd44b091e3bab76a56";
/// The default features are part of every published archive's name.
const FEATURES: &str = "ganesh-gl-jpegd-jpege-pdf";
const RELEASES: &str = "https://github.com/rust-skia/skia-binaries/releases/download";
const LICENSES: &str = "third_party/skia-LICENSES.txt";

struct Archive {
    target: &'static str,
    bytes: u64,
    sha256: &'static str,
}
const ARCHIVES: [Archive; 3] = [
    Archive {
        target: "aarch64-linux-android",
        bytes: 6_834_581,
        sha256: "b75943b343203b39274b89d55b360f9e0ad097fda849ba35f9e1c4f01f90f41f",
    },
    // The emulator.
    Archive {
        target: "x86_64-linux-android",
        bytes: 6_858_539,
        sha256: "b31942b7a4a588b408701c2145e1b4b4ed951bf04537028f3ef393bf08379ac2",
    },
    // The comparison with the pixel renderer on a development machine.
    Archive {
        target: "x86_64-unknown-linux-gnu",
        bytes: 6_515_166,
        sha256: "f16e7284266b52377e485a10e608c5709ef481a369a5ec762d77e02a92513670",
    },
];
impl Archive {
    fn name(&self) -> String {
        format!("skia-binaries-{COMMIT}-{}-{FEATURES}.tar.gz", self.target)
    }
    fn verify(&self, path: &Path) -> Result<()> {
        let bytes = fs::read(path)?;
        if bytes.len() as u64 != self.bytes || digest(&bytes) != self.sha256 {
            return Err(format!("{} is not the pinned archive", self.name()).into());
        }
        Ok(())
    }
}

/// `cast-skia --target <triple> --out <dir> [--source-dir <dir>]`. Prints the
/// environment of the build, one `NAME=value` a line.
pub(super) fn run(args: Vec<OsString>) -> Result<()> {
    let (mut target, mut out, mut source) = (None, None, None);
    let mut args = args.into_iter();
    while let Some(name) = args.next() {
        let place = match name.to_str() {
            Some("--target") => &mut target,
            Some("--out") => &mut out,
            Some("--source-dir") => &mut source,
            _ => return Err(format!("unsupported argument: {}", name.display()).into()),
        };
        let value = args.next().ok_or("an argument lacks its value")?;
        if place.replace(value).is_some() {
            return Err(format!("{} given twice", name.display()).into());
        }
    }
    let target = target.ok_or("--target requires a triple")?;
    let archive = (ARCHIVES.iter())
        .find(|archive| target == archive.target)
        .ok_or_else(|| format!("no pinned Skia archive for {}", target.display()))?;
    let out = std::path::absolute(PathBuf::from(out.ok_or("--out requires a directory")?))?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    prepare(root, archive, &out, source.map(PathBuf::from).as_deref())?;
    for line in environment(&out)? {
        println!("{line}");
    }
    Ok(())
}

fn environment(out: &Path) -> Result<[String; 2]> {
    let out = out.to_str().ok_or("the output path must be UTF-8")?;
    if out.contains(['\n', '\r', '{', '}']) {
        return Err("the output path must not contain braces or line breaks".into());
    }
    Ok([
        format!("SKIA_BINARIES_URL=file://{out}/skia-binaries-{{key}}.tar.gz"),
        format!("BILIKARA_CAST_SKIA_ASSETS={out}/assets"),
    ])
}

fn prepare(root: &Path, archive: &Archive, out: &Path, source: Option<&Path>) -> Result<()> {
    fs::create_dir_all(out)?;
    let ready = out.join(archive.name());
    if archive.verify(&ready).is_err() {
        // Beside its destination, so that the last step is a rename.
        let stage = tempfile::tempdir_in(out)?;
        let staged = stage.path().join(archive.name());
        if let Some(source) = source {
            fs::copy(source.join(archive.name()), &staged)?;
        } else {
            let mut curl = Command::new("curl");
            curl.current_dir(stage.path())
                .args(["--fail", "--location", "--proto", "=https"])
                .args(["--retry", "5", "--retry-all-errors"])
                .args(["--retry-max-time", "90", "--connect-timeout", "15"])
                .args(["--max-time", "120", "--max-filesize"])
                .arg(archive.bytes.to_string())
                .arg(format!("{RELEASES}/{VERSION}/{}", archive.name()))
                .arg("-o")
                .arg(archive.name());
            execute(curl, &stage.path().join("download.log"), 130)?;
        }
        archive.verify(&staged)?;
        if ready.exists() {
            fs::remove_file(&ready)?;
        }
        fs::rename(staged, ready)?;
    }
    let licenses = out.join("assets/licenses");
    fs::create_dir_all(&licenses)?;
    files::copy(&root.join(LICENSES), &licenses.join("skia-LICENSES.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
    }

    #[test]
    fn the_pins_belong_to_the_locked_binding_and_only_a_test_feature_uses_it() {
        for lock in ["rust-runtime/Cargo.lock", "src-tauri/Cargo.lock"] {
            let lock = fs::read_to_string(root().join(lock)).unwrap();
            let lock = lock.replace("\r\n", "\n"); // as Windows checks it out
            for name in ["skia-bindings", "skia-safe"] {
                let entry = format!("name = \"{name}\"\nversion = \"{VERSION}\"\n");
                assert!(lock.contains(&entry), "{name}");
            }
        }
        let manifest = fs::read_to_string(root().join("rust-runtime/Cargo.toml")).unwrap();
        // `no-compile` fails the build when no archive fits.
        let dependency = "skia-safe = { version = \"=0.159.0\", optional = true, \
                          features = [\"gl\", \"no-compile\"] }";
        assert!(manifest.contains(dependency));
        for manifest in ["rust-runtime/Cargo.toml", "src-tauri/Cargo.toml"] {
            let text = fs::read_to_string(root().join(manifest)).unwrap();
            let uses = text.lines().filter(|line| line.contains("cast-skia"));
            let uses: Vec<_> = uses.filter(|line| !line.starts_with('#')).collect();
            assert_eq!(uses.len(), 1, "{manifest}: {uses:?}");
            assert!(uses[0].starts_with("cast-skia = ["), "{manifest}");
        }
    }

    #[test]
    fn another_file_is_refused_and_leaves_the_verified_one() {
        let directory = tempfile::tempdir().unwrap();
        let (source, out) = (
            directory.path().join("in"),
            directory.path().join("a b/out"),
        );
        fs::create_dir_all(&source).unwrap();
        let archive = Archive {
            target: "test",
            bytes: 4,
            sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
        };
        fs::write(source.join(archive.name()), "test").unwrap();
        prepare(root(), &archive, &out, Some(&source)).unwrap();
        let notices = fs::read_to_string(out.join("assets/licenses/skia-LICENSES.txt")).unwrap();
        for name in [
            "Skia",
            "rust-skia",
            "FreeType",
            "libpng",
            "zlib",
            "Expat",
            "libjpeg-turbo",
            "Wuffs",
            "cpu-features",
        ] {
            assert!(notices.contains(name), "{name}");
        }
        for wrong in ["tesT", "test2", ""] {
            fs::write(source.join(archive.name()), wrong).unwrap();
            // Already verified: the source is not even read.
            prepare(root(), &archive, &out, Some(&source)).unwrap();
            let other = directory.path().join("other");
            assert!(prepare(root(), &archive, &other, Some(&source)).is_err());
            assert!(!other.join(archive.name()).exists());
        }
        // A damaged copy is replaced, or the preparation fails.
        fs::write(out.join(archive.name()), "damaged").unwrap();
        assert!(prepare(root(), &archive, &out, Some(&source)).is_err());
        fs::write(source.join(archive.name()), "test").unwrap();
        prepare(root(), &archive, &out, Some(&source)).unwrap();
        archive.verify(&out.join(archive.name())).unwrap();
        let [binaries, _] = environment(Path::new("/tmp/a b")).unwrap();
        assert_eq!(
            binaries,
            "SKIA_BINARIES_URL=file:///tmp/a b/skia-binaries-{key}.tar.gz"
        );
        assert!(environment(Path::new("/tmp/{key}")).is_err());
    }
}

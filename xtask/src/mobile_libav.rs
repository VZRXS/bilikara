// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Pinned FFmpeg source, L0/L1 codec profile of the mobile companions and the one source kit of all packages.
use crate::{Result, files, libav_prepare as paths};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) const VERSION: &str = "9.0.1";
pub(crate) const SOURCE_SHA: &str =
    "cf38e0e28c7e5605942c4a77755349b0145804a397af37eb1fb4c77cb237f635";
/// The corresponding source of the libraries in every package, whatever its platform. It
/// stands beside the packages on the download page, so none of them carries a copy.
pub(crate) const SOURCE_KIT: &str = "bilikara-third-party-sources.zip";
pub(crate) const FINGERPRINT: &str = "FCF986EA15E6E293A5644F10B4322F04D67658D8";
pub(crate) const CAST_CONFIGURE: &[&str] = &[
    "--disable-everything",
    // The HEVC parser alone does not report video_delay. Matroska B pictures
    // need the decoder's SPS reorder depth even when copying every packet.
    "--enable-decoder=aac,flac,h264,eac3,ac3,mp3,opus,hevc",
    "--enable-encoder=aac",
    "--enable-demuxer=mov,flac,mpegts,flv,matroska",
    "--enable-muxer=mp4,flac,mpegts,adts",
    "--enable-parser=aac,flac,h264,eac3,ac3,mpegaudio,opus,hevc,av1",
    "--enable-protocol=fd,file",
    "--enable-bsf=h264_mp4toannexb,extract_extradata,aac_adtstoasc",
];

pub(crate) fn verify_source(archive: &Path) -> Result<()> {
    if digest(&fs::read(archive)?) != SOURCE_SHA {
        return Err("Pinned FFmpeg source digest mismatch".into());
    }
    Ok(())
}
pub(crate) fn verify_signer(status: &str) -> Result<()> {
    let fingerprints: Vec<_> = status
        .lines()
        .filter_map(|l| {
            l.strip_prefix("[GNUPG:] VALIDSIG ")
                .and_then(|s| s.split_whitespace().next())
        })
        .collect();
    if fingerprints != [FINGERPRINT] {
        return Err("Unexpected FFmpeg signing fingerprint".into());
    }
    Ok(())
}
// MSYS2 gpg/tar reject Windows extended (\\?\) paths, so these tools use
// relative arguments under the owned work directory.
pub(crate) fn source_commands(work: &Path) -> [Command; 3] {
    let source_arg = |name: &str| format!("prefix/source/{name}");
    let mut gpg = Command::new("gpg");
    gpg.current_dir(work)
        .args(["--no-options", "--homedir", "keyring"])
        .args(["--no-autostart", "--batch", "--dearmor", "--output"])
        .arg("keyring/release.gpg")
        .arg(source_arg("ffmpeg-devel.asc"));
    // gpgv verifies public material without contacting gpg-agent. This also
    // preserves legitimate long/CJK build paths without Unix socket limits.
    let mut gpgv = Command::new("gpgv");
    gpgv.current_dir(work)
        .args(["--homedir", "keyring", "--keyring", "keyring/release.gpg"])
        .args(["--status-fd", "1"])
        .arg(source_arg(&format!("ffmpeg-{VERSION}.tar.xz.asc")))
        .arg(source_arg(&format!("ffmpeg-{VERSION}.tar.xz")));
    let mut tar = Command::new("tar");
    tar.current_dir(work)
        .arg("-xf")
        .arg(source_arg(&format!("ffmpeg-{VERSION}.tar.xz")))
        .args(["-C", "."]);
    [gpg, gpgv, tar]
}
pub(crate) fn prepare_source(work: &Path, input: Option<&Path>) -> Result<PathBuf> {
    let prefix = work.join("prefix");
    for dir in ["source", "licenses", "records"] {
        fs::create_dir_all(prefix.join(dir))?;
    }
    let source = prefix.join("source");
    for (name, url) in [
        (
            format!("ffmpeg-{VERSION}.tar.xz"),
            format!("https://ffmpeg.org/releases/ffmpeg-{VERSION}.tar.xz"),
        ),
        (
            format!("ffmpeg-{VERSION}.tar.xz.asc"),
            format!("https://ffmpeg.org/releases/ffmpeg-{VERSION}.tar.xz.asc"),
        ),
        (
            "ffmpeg-devel.asc".into(),
            "https://ffmpeg.org/ffmpeg-devel.asc".into(),
        ),
    ] {
        if let Some(input) = input {
            files::copy(
                &paths::safe_file(input, &input.join(&name))?,
                &source.join(&name),
            )?;
        } else {
            let mut cmd = Command::new("curl");
            cmd.current_dir(work)
                .args([
                    "--fail",
                    "--location",
                    "--proto",
                    "=https",
                    "--retry",
                    "5",
                    "--retry-all-errors",
                    "--retry-max-time",
                    "90",
                    "--connect-timeout",
                    "15",
                    "--max-time",
                    "120",
                    "--max-filesize",
                    "20971520",
                ])
                .arg(url)
                .arg("-o")
                .arg(format!("prefix/source/{name}"));
            execute(cmd, &prefix.join("records/download.log"), 130)?;
        }
    }
    let archive = source.join(format!("ffmpeg-{VERSION}.tar.xz"));
    verify_source(&archive)?;
    let keyring = work.join("keyring");
    fs::create_dir(&keyring)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&keyring, fs::Permissions::from_mode(0o700))?;
    }
    let [gpg, gpgv, tar] = source_commands(work);
    execute(gpg, &prefix.join("records/key.log"), 30)?;
    let sig = prefix.join("records/signature.log");
    execute(gpgv, &sig, 30)?;
    verify_signer(&fs::read_to_string(sig)?)?;
    execute(tar, &prefix.join("records/extract.log"), 60)?;
    Ok(prefix)
}

/// The kit holds `media-libav/` and `xtask/src/` whole and these files.
const KIT_FILES: &[&str] = &[
    "xtask/Cargo.toml",
    "xtask/Cargo.lock",
    "rust-toolchain.toml",
    "LICENSE",
    "NOTICE",
    "THIRD_PARTY_NOTICES.md",
    "third_party/bilikara-MIT-LICENSE.txt",
    "third_party/BBDown-LICENSE.txt",
    "third_party/ebur128-LICENSE.txt",
    "third_party/FFmpeg-LGPL-2.1.txt",
    "third_party/rust-crates-LICENSES.txt",
    "third_party/SourceHanSans-LICENSE.txt",
];

pub(crate) fn source_kit(root: &Path, prefix: &Path, to: &Path) -> Result<()> {
    let mut zip = zip::ZipWriter::new(fs::File::create(to)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    fn add(
        zip: &mut zip::ZipWriter<fs::File>,
        from: &Path,
        name: &Path,
        options: zip::write::SimpleFileOptions,
    ) -> Result<()> {
        if fs::symlink_metadata(from)?.file_type().is_symlink() {
            return Err("Linked rebuild source".into());
        }
        if from.is_dir() {
            let mut entries = fs::read_dir(from)?.collect::<std::io::Result<Vec<_>>>()?;
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                add(zip, &e.path(), &name.join(e.file_name()), options)?;
            }
        } else {
            zip.start_file(
                name.to_str()
                    .ok_or("Invalid rebuild path")?
                    .replace(std::path::MAIN_SEPARATOR, "/"),
                options,
            )?;
            let mut file = fs::File::open(from)?;
            std::io::copy(&mut file, zip)?;
        }
        Ok(())
    }
    add(
        &mut zip,
        &prefix.join("source"),
        Path::new("source"),
        options,
    )?;
    for name in ["licenses", "records"] {
        add(&mut zip, &prefix.join(name), Path::new(name), options)?;
    }
    for name in ["media-libav", "xtask/src"] {
        add(&mut zip, &root.join(name), Path::new(name), options)?;
    }
    for name in KIT_FILES {
        add(&mut zip, &root.join(name), Path::new(name), options)?;
    }
    // The guide for every platform, where somebody who opens the kit looks first.
    add(
        &mut zip,
        &root.join("media-libav/REBUILD.md"),
        Path::new("REBUILD.md"),
        options,
    )?;
    zip.finish()?;
    Ok(())
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

struct BuildProcess {
    child: std::process::Child,
    #[cfg(windows)]
    _job: Job,
}
impl Drop for BuildProcess {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGKILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub(crate) fn failed_log(log: &Path, reason: &str) -> Box<dyn std::error::Error> {
    // These are owned public-source download/compiler logs, not environment
    // dumps. Surface a bounded tail before temporary build directories vanish.
    let tail = (|| -> std::io::Result<String> {
        let mut file = fs::File::open(log)?;
        file.seek(SeekFrom::Start(file.metadata()?.len().saturating_sub(8192)))?;
        let mut bytes = Vec::new();
        file.take(8192).read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    })()
    .unwrap_or_else(|_| "Build output unavailable".into());
    let retained = (|| -> Result<PathBuf> {
        let owner = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or("No checkout root")?
            .join(".tmp/android-libav-logs");
        fs::create_dir_all(&owner)?;
        let mut copy = tempfile::Builder::new()
            .prefix("bilikara-android-media-failure-")
            .suffix(".log")
            .tempfile_in(&owner)?;
        let mut input = fs::File::open(log)?;
        input.seek(SeekFrom::Start(
            input.metadata()?.len().saturating_sub(1024 * 1024),
        ))?;
        std::io::copy(&mut input.take(1024 * 1024), &mut copy)?;
        Ok(copy.keep()?.1)
    })();
    format!(
        "{reason}; stage: {}; log: {}\n{tail}",
        log.file_name().unwrap_or_default().to_string_lossy(),
        retained.as_deref().unwrap_or(log).display(),
    )
    .into()
}

// Keep compiler output in an owned bounded log and terminate the owned process
// group on timeout/error. A cancelled build never publishes completion metadata.
pub(crate) fn execute(mut cmd: Command, log: &Path, seconds: u64) -> Result<()> {
    fs::create_dir_all(log.parent().ok_or("No log parent")?)?;
    let output = fs::File::create(log)?;
    cmd.stdout(output.try_clone()?)
        .stderr(output)
        .stdin(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let child = cmd.spawn()?;
    #[cfg(windows)]
    let job = match Job::new(&child) {
        Ok(job) => job,
        Err(error) => {
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    let mut process = BuildProcess {
        child,
        #[cfg(windows)]
        _job: job,
    };
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(status) = process.child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            return Err(failed_log(
                log,
                &format!("Mobile media build stage failed ({status})"),
            ));
        }
        if Instant::now() >= deadline || fs::metadata(log)?.len() > 64 * 1024 * 1024 {
            return Err(failed_log(log, "Mobile media build deadline/output limit"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}
#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Job {
    fn new(child: &std::process::Child) -> Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return Err("Cannot create native build job".into());
            }
            let job = Self(handle);
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            ) == 0
                || AssignProcessToJobObject(handle, child.as_raw_handle()) == 0
            {
                return Err("Cannot contain native build job".into());
            }
            Ok(job)
        }
    }
}
#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod kit_tests {
    use super::*;

    /// A file that xtask includes at compile time and the kit lacks would keep anyone
    /// from rebuilding the libraries.
    #[test]
    fn the_source_kit_has_every_file_that_xtask_includes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut included = 0;
        let mut directories = vec![root.join("src")];
        while let Some(directory) = directories.pop() {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    directories.push(path);
                    continue;
                }
                let text = fs::read_to_string(&path).unwrap();
                for name in text
                    .split(concat!("!(\"../", "../"))
                    .skip(1)
                    .map(|rest| rest.split('"').next().unwrap())
                {
                    included += 1;
                    assert!(
                        name.starts_with("media-libav/") || KIT_FILES.contains(&name),
                        "{}: {name}",
                        path.display()
                    );
                }
            }
        }
        assert!(included > 0);
        for name in KIT_FILES {
            assert!(root.join("..").join(name).is_file(), "{name}");
        }
    }
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Package the shared mobile cast companion for the iPhoneOS device ABI.
use crate::{Result, libav_prepare as paths, mobile_libav as media};
use std::{env, ffi::OsString, fs, path::PathBuf, process::Command};

// L0/L1 reuse the identical Android/iOS codec profile. iOS additionally
// admits the shared L2 VideoToolbox H.264 encoder with a software MPEG-2
// fallback, without duplicating session, mux, overlay or audio implementation.
// Under --disable-everything, naming the VideoToolbox library enables no
// decoder: the H.264 hardware one is a component of its own.
fn ios_cast_configure() -> Vec<&'static str> {
    media::CAST_CONFIGURE
        .iter()
        .map(|&flag| match flag {
            "--enable-encoder=aac" => "--enable-encoder=aac,h264_videotoolbox,mpeg2video",
            other => other,
        })
        .chain([
            "--enable-videotoolbox",
            "--enable-hwaccel=h264_videotoolbox",
        ])
        .collect()
}

pub(crate) fn run(args: Vec<OsString>) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err("iOS media requires Xcode and the iPhoneOS SDK".into());
    }
    let (out, source) = match args.as_slice() {
        [flag, out] if flag == "--out" => (PathBuf::from(out), None),
        [flag, out, source_flag, source] if flag == "--out" && source_flag == "--source-dir" => {
            (PathBuf::from(out), Some(PathBuf::from(source)))
        }
        _ => return Err("Usage: ios-libav --out /absolute/new/BilikaraMedia.framework [--source-dir /absolute/signed-source]".into()),
    };
    if !out.is_absolute()
        || out.file_name().and_then(|name| name.to_str()) != Some("BilikaraMedia.framework")
        || out.symlink_metadata().is_ok()
    {
        return Err("Provide a new absolute BilikaraMedia.framework path".into());
    }
    if let Some(source) = &source {
        paths::disjoint(source, &out)?;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()?;
    let parent = out
        .parent()
        .ok_or("Missing framework parent")?
        .canonicalize()?;
    let work = tempfile::Builder::new()
        .prefix(".ios-libav-")
        .tempdir_in(parent)?;
    let prefix = media::prepare_source(work.path(), source.as_deref())?;
    let mut build = Command::new("bash");
    build
        .arg(root.join("media-libav/build-ios-cast.sh"))
        .arg(work.path())
        .arg(media::VERSION)
        .args(ios_cast_configure());
    media::execute(build, &work.path().join("build.log"), 3600)?;
    crate::libav_cache::local_video_components(&fs::read_to_string(
        prefix.join("records/config_components.h"),
    )?)?;

    let framework = work.path().join("BilikaraMedia.framework");
    let licenses = framework.join("Licenses");
    // The kit has the recipe; this build's own result stays with the framework.
    for name in ["config.h", "config_components.h"] {
        crate::files::copy(&prefix.join("records").join(name), &licenses.join(name))?;
    }
    fs::write(
        licenses.join("libav-source.txt"),
        format!(
            "FFmpeg {} (LGPL-2.1-or-later), linked into a dynamically loaded framework.\nOriginal FFmpeg source SHA-256: {}\nSigning fingerprint: {}\nConfiguration: config.h and config_components.h\nCorresponding source and framework rebuild: {}, separately on the download page of this version: https://github.com/VZRXS/bilikara/releases\n",
            media::VERSION,
            media::SOURCE_SHA,
            media::FINGERPRINT,
            media::SOURCE_KIT,
        ),
    )?;
    // The owned staging directory is a sibling on the same filesystem.
    if out.symlink_metadata().is_ok() {
        return Err("Framework destination already exists".into());
    }
    fs::rename(framework, &out)?;
    println!("{}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ios_l2_encoder_extends_the_shared_mobile_codec_profile() {
        let ios = ios_cast_configure();
        assert!(media::CAST_CONFIGURE.contains(&"--enable-encoder=aac"));
        assert!(
            !media::CAST_CONFIGURE
                .iter()
                .any(|flag| flag.contains("mpeg2video"))
        );
        assert!(ios.contains(&"--enable-encoder=aac,h264_videotoolbox,mpeg2video"));
        assert!(ios.contains(&"--enable-videotoolbox"));
        assert!(ios.contains(&"--enable-hwaccel=h264_videotoolbox"));
        assert!(ios.contains(&"--enable-decoder=aac,flac,h264,eac3,ac3,mp3,opus,hevc"));
        assert!(ios.contains(&"--enable-demuxer=mov,flac,mpegts,flv,matroska"));
        assert!(ios.contains(&"--enable-parser=aac,flac,h264,eac3,ac3,mpegaudio,opus,hevc,av1"));
        assert_eq!(ios.len(), media::CAST_CONFIGURE.len() + 2);
    }
}

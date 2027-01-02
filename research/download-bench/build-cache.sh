#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.
set -euo pipefail
# Expose the private cache entry only in a disposable bench copy.
root=$(cd ../.. && pwd)
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
mkdir -p "$CARGO_TARGET_DIR"
scratch=$(mktemp -d "$CARGO_TARGET_DIR/bench-cache.XXXXXXXX")
mkdir -p "$scratch/research/download-bench" "$scratch/rust-runtime"
ln -s "$root/static" "$root/rust" "$scratch/"
cp -r ../../rust-runtime/{Cargo.toml,build.rs,src,examples,vendor} "$scratch/rust-runtime/"
cp -r Cargo.toml Cargo.lock src "$scratch/research/download-bench/"
entry="$scratch/rust-runtime/src/lib.rs"
client="$scratch/research/download-bench/src/bin/bench-client.rs"
cat >> "$entry" <<'RUST'
pub fn bench_download(
    request: &DownloadRequest,
    mut progress: impl FnMut(DownloadProgress) -> bool,
) -> Result<(DownloadResult, serde_json::Value), DownloadError> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
RUST
if grep -q 'fn download_cache<' "$scratch/rust-runtime/src/http_downloader.rs"; then
    cat >> "$entry" <<'RUST'
    let facts = http_downloader::TrackFacts::default();
    let result = http_downloader::download_cache(
        request, &cancel, None, facts.clone(), true, |p, _| progress(p),
    )?;
    Ok((result, facts.summary()))
}
RUST
else
    cat >> "$entry" <<'RUST'
    let result = http_downloader::download_to_path_cancellable(
        request, &cancel, None, |p, _| progress(p),
    )?;
    Ok((result, serde_json::Value::Null))
}
RUST
fi
sed -i -e 's/HttpHeader, download_to_path/HttpHeader, bench_download as download_to_path/' \
       -e 's/let result = download_to_path/let (result, facts) = download_to_path/' \
       -e 's/"segments":result.segments_used/"facts":facts,"segments":result.segments_used/' "$client"
cargo build --manifest-path "$scratch/research/download-bench/Cargo.toml" --locked --release --bins

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use bilikara_runtime::{DownloadCandidate, DownloadRequest, HttpHeader, download_to_path};
use download_bench::{Result, now_us, verify};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Mutex;

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Client {
    Product,
    Aria2,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    client: Client,
    port: u16,
    tls: bool,
    sizes: Vec<u64>,
    seed: u64,
    aria_connections: Option<u8>,
    #[serde(default)]
    backup: bool,
    #[serde(default)]
    starts_ms: Vec<u64>,
}

struct Job {
    url: String,
    size: u64,
    seed: u64,
    path: std::path::PathBuf,
}

#[derive(Default)]
struct Progress {
    files: [u64; 3],
    t90_us: Option<u64>,
}

impl Progress {
    fn observe(&mut self, index: usize, bytes: u64, total: u64) {
        self.files[index] = bytes;
        if self.files.iter().sum::<u64>() >= total - total / 10 {
            self.t90_us.get_or_insert_with(now_us);
        }
    }
}

fn product(job: &Job, backup: bool, mut progress: impl FnMut(u64)) -> Result<Value> {
    let mut request = DownloadRequest {
        schema_version: 1,
        candidates: vec![DownloadCandidate {
            url: job.url.clone(),
            headers: vec![HttpHeader {
                name: "User-Agent".into(),
                value: "bilikara-bench".into(),
            }],
        }],
        destination: job.path.clone(),
        connect_timeout_ms: 15_000,
        request_timeout_ms: 30 * 60 * 1000,
        attempts_per_candidate: 1,
    };
    if backup {
        let mut next = request.candidates[0].clone();
        next.url.push_str("?backup");
        request.candidates.push(next);
    }
    let result = download_to_path(&request, |p| {
        progress(p.downloaded_bytes);
        true
    })
    .map_err(|e| format!("{:?} {:?}: {}", e.kind, e.http_status, e))?;
    Ok(
        json!({"segments":result.segments_used,"workers":result.workers_used,"bytes":result.bytes_written}),
    )
}

// Only exact aria2 byte counters. A short download may have no sample at all.
fn aria_progress(line: &[u8], size: u64) -> Option<u64> {
    let s = std::str::from_utf8(line).ok()?.split_once("[#")?.1;
    let progress = s.split_whitespace().nth(1)?.split_once('(')?.0;
    let (a, b) = progress.split_once('/')?;
    let done = a.trim_end_matches('B').parse::<u64>().ok()?;
    let total = b.trim_end_matches('B').parse::<u64>().ok()?;
    (size == total && done <= size).then_some(done)
}

fn aria(job: &Job, connections: u8, mut progress: impl FnMut(u64)) -> Result<Value> {
    if !(1..=16).contains(&connections) {
        return Err("aria_connections must be 1..16".into());
    }
    let dir = job.path.parent().unwrap();
    let input = dir.join("aria2.input");
    std::fs::write(
        &input,
        format!(
            "{}\n out=payload\n header=User-Agent: bilikara-bench\n",
            job.url
        ),
    )?;
    // Keep the transfer switches in sync with cache_runtime/aria2.rs.
    let mut cmd = Command::new("aria2c");
    cmd.current_dir(dir)
        .args([
            "--no-conf",
            "--no-netrc=true",
            "--enable-rpc=false",
            "--follow-torrent=false",
            "--follow-metalink=false",
            "--continue=false",
            "--auto-file-renaming=false",
            "--allow-overwrite=false",
            "--max-tries=1",
            "--retry-wait=3",
            "--min-split-size=5M",
            "--max-concurrent-downloads=1",
            "--uri-selector=inorder",
            "--file-allocation=none",
            "--human-readable=false",
            "--summary-interval=1",
            "--console-log-level=notice",
            "--download-result=hide",
            "--check-certificate=true",
            "--connect-timeout=15",
            "--timeout=15",
            "--auto-save-interval=0",
        ])
        .arg(format!("--split={connections}"))
        .arg(format!("--max-connection-per-server={connections}"))
        .arg("--input-file")
        .arg(input)
        .arg("--dir")
        .arg(dir);
    if let Some(cert) = std::env::var_os("SSL_CERT_FILE") {
        cmd.arg("--ca-certificate").arg(cert);
    }
    let mut child = cmd.stdout(Stdio::piped()).stdin(Stdio::null()).spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    let mut buf = [0; 4096];
    let mut line = Vec::new();
    loop {
        let n = stdout.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            if b == b'\r' || b == b'\n' {
                if let Some(done) = aria_progress(&line, job.size) {
                    progress(done);
                }
                line.clear();
            } else if line.len() < 8192 {
                line.push(b);
            }
        }
    }
    let status = child.wait()?;
    if !status.success() || dir.join("payload.aria2").exists() {
        return Err(format!("aria2c incomplete, {status}").into());
    }
    Ok(json!({"connections_limit":connections}))
}

fn cpu_us() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the kernel writes one timespec and does not retain the pointer.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) },
        0
    );
    t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000
}

fn transfer(case: &Case, jobs: &[Job], result: &mut Value) -> Result<()> {
    let cpu = cpu_us();
    let start = now_us();
    result["start_us"] = json!(start);
    let total = case.sizes.iter().sum();
    let progress = &Mutex::new(Progress::default());
    let details = std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .iter()
            .enumerate()
            .map(|(index, job)| {
                scope.spawn(move || {
                    if let Some(ms) = case.starts_ms.get(index) {
                        let delay = (start + ms * 1000).saturating_sub(now_us());
                        std::thread::sleep(std::time::Duration::from_micros(delay));
                    }
                    let observe = |done| progress.lock().unwrap().observe(index, done, total);
                    let detail = if case.client == Client::Product {
                        product(job, case.backup, observe)
                    } else {
                        aria(job, case.aria_connections.unwrap_or(16), observe)
                    };
                    // A finished track contributes to subsequent samples for
                    // its partner. Exit itself isn't a progress observation.
                    if detail.is_ok() {
                        progress.lock().unwrap().files[index] = job.size;
                    }
                    detail
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("client thread"))
            .collect::<Result<Vec<_>>>()
    })?;
    result["files"] = json!(details);
    result["client_t90_us"] = json!(progress.lock().unwrap().t90_us);
    result["end_us"] = json!(now_us());
    if case.client != Client::Aria2 {
        result["transfer_cpu_ms"] = json!((cpu_us() - cpu) as f64 / 1000.0);
    }
    for job in jobs {
        verify(&job.path, job.size, job.seed)?;
    }
    result["verified_us"] = json!(now_us());
    Ok(())
}

fn main() -> Result<()> {
    let case: Case = serde_json::from_str(&std::env::args().nth(1).ok_or("missing case")?)?;
    if !(1..=3).contains(&case.sizes.len())
        || (case.sizes.len() == 3 && case.client != Client::Product)
        || case.sizes.contains(&0)
        || case
            .sizes
            .iter()
            .try_fold(0_u64, |a, b| a.checked_add(*b))
            .is_none()
    {
        return Err("invalid sizes".into());
    }
    let mut jobs = Vec::new();
    let scheme = if case.tls { "https" } else { "http" };
    for (index, &size) in case.sizes.iter().enumerate() {
        let dir = std::env::current_dir()?.join(index.to_string());
        std::fs::create_dir(&dir)?;
        let seed = case.seed.wrapping_add(index as u64);
        jobs.push(Job {
            url: format!("{scheme}://localhost:{}/{size}/{seed}", case.port),
            path: dir.join("payload"),
            size,
            seed,
        });
    }
    let mut result = json!({});
    if let Err(e) = transfer(&case, &jobs, &mut result) {
        if result.get("end_us").is_none() {
            result["end_us"] = json!(now_us());
        }
        result["error"] = json!(e.to_string());
    }
    if case.client != Client::Aria2 {
        // wait4 can include Python's RSS before exec. Read this executable's
        // own high water mark separately.
        if let Ok(status) = std::fs::read_to_string("/proc/self/status")
            && let Some(v) = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))
            && let Some(kib) = v
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<u64>().ok())
        {
            result["hwm_kib"] = json!(kib);
        }
    }
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::aria_progress;

    #[test]
    fn only_exact_progress_for_the_right_file() {
        assert_eq!(aria_progress(b"[#aa01 97B/100B(97%) CN:1]", 100), Some(97));
        assert_eq!(aria_progress(b"[#aa01 97B/100B(97%) CN:1]", 99), None);
        assert_eq!(aria_progress(b"[#aa01 1MiB/2MiB(50%)]", 2 << 20), None);
    }
}

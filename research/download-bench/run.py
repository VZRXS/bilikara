#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

"""Linux process harness. No application state, credentials, or remote URLs."""
import argparse
import contextlib
import itertools
import json
import math
import os
from pathlib import Path
import random
import select
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent


def dumps(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False, allow_nan=False)


def cases(matrix, parts, repeats):
    names = [p["name"] for p in matrix["parts"]]
    if len(names) != len(set(names)) or set(parts) - set(names):
        raise ValueError("duplicate or unknown part, available: " + ", ".join(names))
    for part in matrix["parts"]:
        if parts and part["name"] not in parts:
            continue
        count = repeats if repeats is not None else part.get("repeats", matrix.get("repeats", 1))
        limit = part.get("timeout_s", matrix.get("timeout_s", 45))
        if type(count) is not int or count <= 0 or not 0 < limit <= 3600:
            raise ValueError("invalid repeat count or deadline")
        for rep in range(count):
            runs = list(itertools.product(part["sizes"], part["networks"],
                                          part["servers"], part["clients"]))
            # Interleave variants within each repeat. Give matching trials the same seed.
            random.Random(179 + rep).shuffle(runs)
            for sizes, network, server, name in runs:
                if not 1 <= len(sizes) <= 3 or not all(type(s) is int and s > 0 for s in sizes):
                    raise ValueError("each size is a list of one to three positive byte counts")
                if sum(sizes) > 2**63 - 1 or "total" in server or "port" in server:
                    raise ValueError("invalid sizes or reserved server field")
                client = matrix["clients"][name]
                if len(sizes) == 3 and client["client"] != "product":
                    raise ValueError("three files require the product client")
                if client["client"] not in ("product", "aria2"):
                    raise ValueError("unknown client")
                allowed = {"product": {"backup", "starts_ms"}, "aria2": {"aria_connections"}}
                if set(client) - {"client"} - allowed[client["client"]]:
                    raise ValueError("unexpected client setting")
                shape = matrix["networks"][network]
                netem(shape)
                yield dict(part=part["name"], repeat=rep + 1, seed=317 + rep, sizes=sizes,
                           network=network, netem=shape, server=server, variant=name,
                           client=client, timeout_s=limit)


def netem(shape):
    units = {"delay_ms": ("delay", "ms"), "loss_pct": ("loss", "%"),
             "rate_mbit": ("rate", "mbit")}
    if set(shape) - units.keys():
        raise ValueError("unknown network setting")
    args = []
    for key, (arg, unit) in units.items():
        value = shape.get(key, 0)
        if type(value) not in (int, float) or not math.isfinite(value) or value < 0:
            raise ValueError("network settings must be finite nonnegative numbers")
        if key == "loss_pct" and value > 100:
            raise ValueError("loss out of range")
        if value:
            args.extend([arg, str(value) + unit])
    return args


def shape_loopback(shape, configured):
    args = netem(shape)
    # The wrapper and main() have both checked that the network namespace changed.
    # Updating an existing netem can retain omitted attributes (notably rate).
    # Remove only the root qdisc that this runner previously installed.
    if configured:
        subprocess.run(["tc", "qdisc", "del", "dev", "lo", "root"],
                       check=True, stdout=sys.stderr)
    if args:
        cmd = ["tc", "qdisc", "add", "dev", "lo", "root", "netem", "limit", "10000", *args]
        subprocess.run(cmd, check=True, stdout=sys.stderr)


def environment(tmp):
    env = {k: v for k, v in os.environ.items()
           if not k.lower().endswith("_proxy") and not k.startswith(("BILIKARA_", "ARIA2", "BILIBILI_"))
           and k not in ("SSL_CERT_FILE", "SSL_CERT_DIR", "SSLKEYLOGFILE", "BB_DOWN_PATH")}
    env.update(TMPDIR=str(tmp), NO_PROXY="*", no_proxy="*")
    return env


def kill_group(process):
    with contextlib.suppress(ProcessLookupError):
        os.killpg(process.pid, signal.SIGKILL)


def thread_switches(pid):
    snapshot = {}
    for task in Path(f"/proc/{pid}/task").glob("[0-9]*"):
        try:
            for line in (task / "status").read_text(encoding="utf-8").splitlines():
                if line.startswith("voluntary_ctxt_switches:"):
                    snapshot[task.name] = int(line.split()[1])
        except ProcessLookupError:
            pass
        except FileNotFoundError:
            pass
    return snapshot


def wait_client(process, deadline, sample_stall=False):
    timed_out = False
    started = time.monotonic()
    sampled = []
    threads = 0
    status = Path(f"/proc/{process.pid}/status")
    while True:
        pid, code, usage = os.wait4(process.pid, os.WNOHANG)
        if pid:
            break
        if time.monotonic() >= deadline:
            timed_out = True
            kill_group(process)
            _, code, usage = os.wait4(process.pid, 0)
            break
        try:
            values = status.read_text(encoding="utf-8").split("Threads:", 1)
            if len(values) == 2:
                threads = max(threads, int(values[1].split()[0]))
        except (ProcessLookupError, FileNotFoundError):
            pass
        elapsed = time.monotonic() - started
        if sample_stall and len(sampled) < 2 and elapsed >= (0.7, 2.7)[len(sampled)]:
            sampled.append((elapsed, thread_switches(process.pid)))
        time.sleep(0.005)
    # We reaped this child ourselves to get per-trial rusage, including
    # waited-for descendants. Popen must not try to reap it a second time.
    process.returncode = (os.WEXITSTATUS(code) if os.WIFEXITED(code)
                          else -os.WTERMSIG(code))
    resources = dict(user_ms=usage.ru_utime * 1000, system_ms=usage.ru_stime * 1000,
                     peak_kib=usage.ru_maxrss, threads=threads,
                     voluntary=usage.ru_nvcsw, involuntary=usage.ru_nivcsw)
    if len(sampled) == 2:
        (a, x), (b, y) = sampled
        resources["quiet_seconds"] = round(b-a, 4)
        resources["quiet_switches"] = sorted(y[k] - x[k] for k in x.keys() & y.keys())
    return timed_out, resources


def run_client(binary, spec, tmp, env, limit, row, trace=None):
    out = tmp / "client.json"
    err = tmp / "client.err"
    start = time.monotonic()
    with out.open("wb") as stdout, err.open("wb") as stderr:
        command = [binary, dumps(spec)]
        if trace:
            row["trace_start"] = time.time()
            command = ["strace", "-ff", "-ttt", "-T", "-e", "trace=futex,epoll_wait,epoll_pwait",
                       "-o", trace, *command]
        process = subprocess.Popen(command, cwd=tmp, env=env, stdin=subprocess.DEVNULL,
                                   stdout=stdout, stderr=stderr, start_new_session=True)
        try:
            timeout, usage = wait_client(process, start + limit, row["part"].startswith("quiet"))
        finally:
            if process.returncode is None:
                kill_group(process)
                process.wait()
    row.update(usage)
    row["process_ms"] = (time.monotonic() - start) * 1000
    if timeout:
        row.update(error="client deadline exceeded", timed_out=True)
        return
    if process.returncode:
        row["error"] = "client exit {} {}".format(
            process.returncode, err.read_text(encoding="utf-8")[-1000:])
        return
    result = json.loads(out.read_text(encoding="utf-8"))
    row["detail"] = result
    if result.get("hwm_kib"):
        row["peak_kib"] = result["hwm_kib"]
    row["time_ms"] = (result["end_us"] - result["start_us"]) / 1000
    if "error" in result:
        row["error"] = result["error"]
        return
    row["verify_ms"] = (result["verified_us"] - result["end_us"]) / 1000
    if result.get("client_t90_us") is not None:
        row["client_tail_ms"] = (result["end_us"] - result["client_t90_us"]) / 1000


def measurements(row, log):
    conns, hits = log["connections"], log["requests"]
    wire = sum(c["wire_bytes"] for c in conns)
    body = sum(r["bytes"] for r in hits)
    total = row["file_bytes"]
    row.update(connections=len(conns), handshakes=sum(c["handshake_us"] is not None for c in conns),
               h2_streams=sum(conns[r["connection"] - 1]["protocol"] == "h2" for r in hits),
               requests=len(hits), aborted=sum(r["aborted"] for r in hits),
               wire_bytes=wire, wire_ratio=wire / total, body_bytes=body, body_ratio=body / total,
               duplicate_bytes=body - log["unique_bytes"], log=log)
    if "error" not in row:
        # On RST an accepted TLS plaintext write can still be buffered.
        if log["unique_bytes"] != total or log["t90_us"] is None or min(wire, body) < total:
            row["error"] = "inconsistent server accounting"
        else:
            tail = (row["detail"]["end_us"] - log["t90_us"]) / 1000
            if tail < 0 or tail > row["time_ms"]:
                row["error"] = "inconsistent monotonic timestamps"
            else:
                row["tail_ms"] = tail
                row["result"] = "ok"


def loopback_tx():
    # /proc/net reflects the caller's netns, even without a new sysfs mount.
    for line in Path("/proc/net/dev").read_text(encoding="utf-8").splitlines():
        dev, _, counts = line.partition(":")
        if dev.strip() == "lo":
            return int(counts.split()[8])
    raise RuntimeError("missing loopback counters")


def run_case(row, binaries, isolated=False, trace=None):
    row.update(result="error", file_bytes=sum(row["sizes"]), time_ms=None, tail_ms=None,
               client_tail_ms=None, verify_ms=None)
    if row["client"]["client"] == "aria2" and shutil.which("aria2c") is None:
        row.update(result="skip", error="aria2c is not installed")
        return
    with tempfile.TemporaryDirectory(prefix="download-bench-") as root:
        tmp = Path(root).resolve()
        env = environment(tmp)
        config = dict(row["server"], total=row["file_bytes"])
        with (tmp / "server.err").open("wb") as err:
            server = subprocess.Popen([binaries / "bench-server", dumps(config)], cwd=tmp, env=env,
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err,
                                      start_new_session=True)
            try:
                if not select.select([server.stdout], [], [], 10)[0]:
                    raise TimeoutError("server startup")
                line = server.stdout.readline()
                if not line:
                    raise RuntimeError("server did not start")
                ready = json.loads(line.decode("utf-8"))
                if ready["tls"]:
                    env["SSL_CERT_FILE"] = ready["cert"]
                spec = dict(row["client"], sizes=row["sizes"], seed=row["seed"],
                            port=ready["port"], tls=ready["tls"])
                if isolated:
                    before = loopback_tx()
                run_client(binaries / "bench-client", spec, tmp, env, row["timeout_s"], row, trace)
                report, _ = server.communicate(input=b"\n", timeout=10)
                if isolated:
                    row["lo_tx_bytes"] = loopback_tx() - before
                    row["lo_ratio"] = row["lo_tx_bytes"] / row["file_bytes"]
                if server.returncode:
                    raise RuntimeError("server exit {}".format(server.returncode))
                measurements(row, json.loads(report.decode("utf-8")))
            except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as exc:
                row.update(result="error", error=str(exc), harness_error=True)
                context = (tmp / "server.err").read_text(encoding="utf-8")[-1000:]
                if context:
                    row["server_error"] = context
            finally:
                if server.poll() is None:
                    kill_group(server)
                    server.wait()
                server.stdin.close()
                server.stdout.close()


def compact(row):
    """Keep the evidence for comparisons without repeating the entire request log."""
    result = row.copy()
    log = result.pop("log", None)
    detail = result.pop("detail", {})
    if not log:
        return result
    hits = log["requests"]
    conns = log["connections"]
    result["transfer_cpu_ms"] = detail.get("transfer_cpu_ms")
    result["unique_bytes"] = log["unique_bytes"]
    if conns and all(c.get("tcp_sent") is not None for c in conns):
        result["tcp_sent"] = sum(c["tcp_sent"] for c in conns)
        result["tcp_retrans"] = sum(c["tcp_retrans"] for c in conns)
        result["first_tcp_sent"] = conns[0]["tcp_sent"]
    result["used_tcp"] = len({h["connection"] for h in hits if h["status"] == 206 and h["bytes"]})
    result["status"] = [h["status"] for h in hits]
    result["ranges"] = [[h["connection"], h["start"], h["bytes"]] for h in hits]
    result["faults"] = {k: [c["id"] for c in conns if c[k]] for k in ("reset","slow","stalled","rejected")}
    result["probe_bytes"] = sum(h["bytes"] for h in hits if h["range"] is None
                                and any(r["path"] == h["path"] and r["range"] is not None
                                        and r["request_us"] > h["request_us"] for r in hits))
    if hits:
        result["first_body"] = hits[0]["bytes"]
        result["first_range"] = hits[0]["range"]
        result["first_tcp_bytes"] = conns[hits[0]["connection"]-1]["wire_bytes"]
        start = detail.get("start_us")
        if start is not None:
            for name, selected in (("request", hits), ("range", [h for h in hits if h["range"]])):
                if selected:
                    result["first_" + name + "_ms"] = (selected[0]["request_us"] - start)/1000
    if "files" in detail:
        result["workers"] = [f.get("workers") for f in detail["files"]]
        result["facts"] = [f.get("facts") for f in detail["files"]]
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("matrix", type=Path)
    parser.add_argument("--part", action="append", default=[])
    parser.add_argument("--repeats", type=int)
    parser.add_argument("--bin-dir", type=Path, default=Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")) / "release")
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--compact", action="store_true")
    parser.add_argument("--shard", default="1/1", help="one-based index/count")
    parser.add_argument("--netns-parent", help=argparse.SUPPRESS)
    args = parser.parse_args()
    matrix = json.loads(args.matrix.read_text(encoding="utf-8"))
    rows = list(cases(matrix, args.part, args.repeats))
    if not rows:
        parser.error("empty matrix")
    index, count = map(int, args.shard.split("/"))
    if not 1 <= index <= count:
        parser.error("invalid shard")
    rows = rows[index-1::count]
    if args.dry_run:
        for row in rows:
            print(dumps(row))
        return 0
    if args.netns_parent or any(netem(row["netem"]) for row in rows):
        if not args.netns_parent or os.readlink("/proc/self/ns/net") == args.netns_parent:
            parser.error("netem requires run-in-netns.sh")
        if {name for _, name in socket.if_nameindex()} != {"lo"}:
            parser.error("expected only lo in the private network namespace")
    binaries = args.bin_dir.resolve()
    for name in ("bench-server", "bench-client"):
        if not os.access(binaries / name, os.X_OK):
            parser.error("missing executable: " + str(binaries / name))
    previous = []
    failed = False
    for row in rows:
        shape = netem(row["netem"])
        if shape != previous:
            shape_loopback(row["netem"], bool(previous))
            previous = shape
        run_case(row, binaries, isolated=bool(args.netns_parent))
        print(dumps(compact(row) if args.compact else row), flush=True)
        failed |= row["result"] == "error"
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

"""Check the 50 ms waits separately from the untraced cache measurements."""
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile

import run


def counts(path, start):
    # -ff creates a file per thread, so calls don't have unfinished/resumed fragments.
    timeouts = []
    signalled = 0
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line[:1].isdigit():
            continue
        t = float(line.split()[0]) - start
        if not 0.7 <= t < 2.7:
            continue
        duration = re.search(r"<([0-9.]+)>$", line)
        if duration:
            seconds = float(duration[1])
            if "ETIMEDOUT" in line or ("epoll_" in line and " = 0 " in line):
                timeouts.append(seconds)
            elif ("FUTEX_WAIT" in line and " = 0 " in line and 0.040 <= seconds < 0.065):
                # Tokio's timer driver may wake the waiting worker with a
                # successful futex return. This is distinct from ETIMEDOUT.
                signalled += 1
    return len(timeouts), sum(0.040 <= x < 0.065 for x in timeouts), signalled


def main():
    if not shutil.which("strace"):
        raise SystemExit("strace is missing")
    # Run in a new user/network namespace, just like the other shaped cases.
    if "DOWNLOAD_BENCH_PARENT_NET" not in os.environ:
        env = dict(os.environ, DOWNLOAD_BENCH_PARENT_NET=os.readlink("/proc/self/ns/net"))
        os.execvpe("unshare", ["unshare", "-rn", "python3", "-B", __file__], env)
    if (os.environ["DOWNLOAD_BENCH_PARENT_NET"] == os.readlink("/proc/self/ns/net")
            or {name for _, name in socket.if_nameindex()} != {"lo"}):
        raise SystemExit("expected a private network namespace")
    subprocess.run(["ip", "link", "set", "lo", "up"], check=True)
    path = run.HERE / "matrices/adaptive.json"
    matrix = json.loads(path.read_text(encoding="utf-8"))
    planned = list(run.cases(matrix, ["silent"], 1))
    run.shape_loopback(planned[0]["netem"], False)
    binaries = Path(os.environ.get("CARGO_TARGET_DIR", run.HERE / "target")).resolve() / "release"
    for row in planned:
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            traces = root / "wait"
            run.run_case(row, binaries, isolated=True, trace=traces)
            if row["result"] != "ok":
                raise RuntimeError(row.get("error"))
            times = sorted(counts(p, row["trace_start"]) for p in root.glob("wait.*"))
            if not times:
                raise RuntimeError("strace produced no per-thread logs")
            print(run.dumps(dict(variant=row["variant"], interval_s=[0.7, 2.7],
                                 blocked_connections=sum(c["stalled"] for c in row["log"]["connections"]),
                                 per_thread=times, near_50ms_timeout=sum(t[1] for t in times),
                                 near_50ms_signalled=sum(t[2] for t in times))))


if __name__ == "__main__":
    main()

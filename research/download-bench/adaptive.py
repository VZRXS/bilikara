# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

"""Check all cache trials against the same matrix before printing the medians."""
import json
import sys
from collections import defaultdict
from pathlib import Path
from statistics import median

from run import cases


def key(row):
    return (row["part"], tuple(row["sizes"]), row["network"],
            json.dumps(row["server"], sort_keys=True), row["variant"])


def cell(rows):
    times = [r["time_ms"] / 1000 for r in rows]
    assert all(r["result"] == rows[0]["result"] for r in rows)
    mark = "" if rows[0]["result"] == "ok" else "失败 "
    return mark + f"{median(times):.3f}", "/".join(map(str, sorted({r["requests"] for r in rows})))


def read(directory, prefix):
    groups = defaultdict(list)
    for path in sorted(directory.glob(prefix + "*.jsonl")):
        for line in path.read_text(encoding="utf-8").splitlines():
            row = json.loads(line)
            groups[key(row)].append(row)
    return groups


def check(row, after):
    part = row["part"]
    size, = row["sizes"]
    log = row["log"]
    hits = log["requests"]
    piece = 5242880
    initial = 1 + (size + piece - 1) // piece
    assert row["requests"] == len(hits) >= initial
    assert hits[0]["range"] == ("bytes=0-5242879" if after else None)
    assert hits[0]["status"] == (206 if after else 200)
    assert all(h["status"] == 206 for h in hits[1:])
    for option, flag in [("slow_bps", "slow"), ("stall_after", "stalled"), ("reset_after", "reset")]:
        if option in row["server"]:
            affected = [c["id"] for c in log["connections"] if c[flag]]
            assert hits[0]["connection"] not in affected
            assert len(affected) == row["server"]["slow_pieces"]
    if part == "reset" and not after:
        assert row["result"] == "error" and "Network" in row["error"]
        return
    assert row["result"] == "ok" and row["verify_ms"] is not None
    file, = row["detail"]["files"]
    assert file["bytes"] == size and row["file_bytes"] == size
    if not after:
        assert len(hits) == initial
        return
    facts = file["facts"]
    assert facts["address"] == "other" and facts["speeds"] == []
    assert file["segments"] == initial - 1 + facts["cuts"]
    assert len(hits) == initial + facts["cuts"] + facts["retries"]
    assert facts["retries"] == int(part == "reset")
    if part in ("even", "line", "shared", "reset"):
        assert facts["cuts"] == 0
    else:
        assert facts["cuts"] >= row["server"].get("slow_pieces", 1)
    if part in ("reset", "stall", "silent"):
        offset = row["server"].get("reset_after", row["server"].get("stall_after"))
        if part == "reset":
            # SO_LINGER discards queued output. Check the injection offset
            # separately from the TCP payload actually sent before the reset.
            conn, = [c for c in log["connections"] if c["reset"]]
            hit, = [h for h in hits if h["connection"] == conn["id"]]
            assert hit["aborted"] and hit["start"] == 0 and hit["bytes"] == offset
            headers = conn["wire_bytes"] - hit["bytes"]
            offset = conn["tcp_sent"] - conn["tcp_retrans"] - headers
            assert 0 < offset <= hit["bytes"]
        assert hits[-1]["range"] == f"bytes={offset}-{piece - 1}"


if __name__ == "__main__":
    matrix = json.loads(Path("matrices/adaptive.json").read_text(encoding="utf-8"))
    expected = defaultdict(list)
    for case in cases(matrix, [], None):
        expected[key(case)].append(case)
    directory = Path(sys.argv[1]) if len(sys.argv) == 2 else Path("results")
    old, new = read(directory, "tail-old-"), read(directory, "tail-final-")
    assert old.keys() == new.keys() == expected.keys()
    for group, trials in expected.items():
        for after, rows in enumerate([old[group], new[group]]):
            assert len(rows) == len(trials)
            for row, trial in zip(sorted(rows, key=lambda r: r["repeat"]), trials):
                assert all(row[k] == v for k, v in trial.items())
                check(row, after)
        pre, n1 = cell(old[group])
        post, n2 = cell(new[group])
        part, sizes, _, server, _ = group
        cuts = sorted({r["detail"]["files"][0]["facts"]["cuts"] for r in new[group]})
        print(part, f"{sizes[0]/1048576:g}", json.loads(server).get("slow_pieces", "-"),
              len(trials), pre, post, f"{n1} → {n2}", cuts)
    if any(directory.glob("check-*.jsonl")):
        extra = list(cases(matrix, ["shared", "line"], 2))
        for after, version in enumerate(["old", "final"]):
            path = directory / f"check-{version}.jsonl"
            rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
            assert len(rows) == len(extra) == 4
            for row, trial in zip(rows, extra):
                assert all(row[k] == v for k, v in trial.items())
                check(row, after)
                print(version, row["part"], row["repeat"], row["log"]["requests"][1]["start"], cell([row]))

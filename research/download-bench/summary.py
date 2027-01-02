#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

"""Keep errors visible, separate from latency quantiles."""
import argparse
from collections import defaultdict
import json
import math
from pathlib import Path
import statistics
import sys

METRICS = [
    ("time_ms", "Transfer ms"), ("tail_ms", "Sender 90% to end ms"),
    ("wire_ratio", "TCP write/file"), ("body_ratio", "Body/file"), ("lo_ratio", "lo TX/file"),
    ("connections", "TCP"), ("handshakes", "TLS"), ("requests", "Requests"),
    ("tcp_sent", "TCP sent B"), ("tcp_retrans", "TCP retransmitted B"),
    ("transfer_cpu_ms", "Transfer CPU ms"), ("threads", "Peak threads"),
    ("user_ms", "User ms"), ("system_ms", "System ms"), ("peak_kib", "Peak KiB"),
    ("verify_ms", "Verify ms"),
]


def quantiles(values):
    if not values:
        return "—"
    values = sorted(values)
    return "{:.4g} / {:.4g}".format(statistics.median(values), values[math.ceil(.95 * len(values)) - 1])


def key(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"))


def tables(rows):
    groups = defaultdict(lambda: defaultdict(list))
    for row in rows:
        setup = [row[k] for k in ("part", "sizes", "network", "netem", "server", "timeout_s")]
        groups[key(setup)][(row["variant"], key(row["client"]))].append(row)
    yield "Each cell shows median / p95 for verified successes. Counts include all trials."
    for setup, variants in sorted(groups.items()):
        part, sizes, network, shape, server, limit = json.loads(setup)
        yield "\n### {} · {} B · {}".format(part, " + ".join(map(str, sizes)), network)
        yield "\nNetwork \x60{}\x60 · server \x60{}\x60 · deadline {} s\n".format(key(shape), key(server), limit)
        columns = ["Client", "OK / error / skip"] + [label for _, label in METRICS]
        yield "| " + " | ".join(columns) + " |"
        yield "|---|" + "---:|" * (len(columns) - 1)
        for (name, config), trials in sorted(variants.items()):
            ok = [r for r in trials if r["result"] == "ok"]
            counts = [sum(r["result"] == status for r in trials) for status in ("ok", "error", "skip")]
            if sum(1 for variant, _ in variants if variant == name) > 1:
                name += " " + config
            cells = [name.replace("|", r"\|"), " / ".join(map(str, counts))]
            for metric, _ in METRICS:
                cells.append(quantiles([r[metric] for r in ok if r.get(metric) is not None]))
            yield "| " + " | ".join(cells) + " |"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("files", nargs="*", type=Path)
    args = parser.parse_args()

    def records():
        if not args.files:
            yield from (json.loads(line) for line in sys.stdin if line.strip())
        for path in args.files:
            with path.open(encoding="utf-8") as stream:
                yield from (json.loads(line) for line in stream if line.strip())
    for line in tables(records()):
        print(line)


if __name__ == "__main__":
    main()

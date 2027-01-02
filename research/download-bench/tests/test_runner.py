# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

import json
from pathlib import Path
import subprocess
import sys
import time
import unittest
from unittest import mock

import run
import summary
import trace_waits


def matrix(name):
    return json.loads((run.HERE / "matrices" / (name + ".json")).read_text(encoding="utf-8"))


class RunnerTests(unittest.TestCase):
    def test_trace_separates_timeout_from_timer_driver_wakes(self):
        with mock.patch.object(Path, "read_text", return_value="""100.400 futex() = -1 ETIMEDOUT <0.051>
100.900 epoll_wait(7, [], 1024, 50) = 0 <0.050>
101.500 futex() = -1 ETIMEDOUT <0.010>
101.700 futex(0x123, FUTEX_WAIT_PRIVATE, 1, NULL) = 0 <0.050>
101.740 futex(0x123, FUTEX_WAKE_PRIVATE, 1) = 0 <0.050>
"""):
            self.assertEqual(trace_waits.counts(Path("thread"), 100), (2, 1, 1))

    def test_adaptive_coverage_and_partition(self):
        rows = list(run.cases(matrix("adaptive"), [], None))
        self.assertEqual(len(rows), 23)
        self.assertEqual(len(rows), len({run.dumps(row) for row in rows}))
        self.assertEqual({tuple(row["sizes"]) for row in rows},
                         {(5452595,), (9437184,), (18874368,), (57671680,)})
        self.assertEqual({row["part"] for row in rows},
                         {"even", "line", "shared", "small", "reset", "stall",
                          "silent", "trickle18", "trickle55"})
        for jobs in range(1, 5):
            lanes = [rows[i::jobs] for i in range(jobs)]
            self.assertEqual(rows, [lanes[i % jobs][i // jobs] for i in range(len(rows))])

    def test_compact_probe_follows_the_same_object(self):
        def hit(path, start, count, byte_range, when):
            return dict(path=path, start=start, bytes=count, range=byte_range,
                        request_us=when, connection=1, status=206 if byte_range else 200)

        conn = dict(id=1, slow=False, stalled=False, reset=True, rejected=False,
                    wire_bytes=200, tcp_sent=150, tcp_retrans=7)
        log = dict(connections=[conn], unique_bytes=85, requests=[
            hit("/a", 0, 10, None, 200), hit("/b", 0, 25, None, 300),
            hit("/a", 0, 60, "bytes=0-59", 400)])
        row = dict(log=log, detail=dict(start_us=100, transfer_cpu_ms=12))
        out = run.compact(row)
        self.assertEqual((out["tcp_sent"], out["tcp_retrans"], out["first_tcp_bytes"]),
                         (150, 7, 200))
        self.assertEqual((out["probe_bytes"], out["used_tcp"], out["first_range_ms"]),
                         (10, 1, 0.3))
        self.assertEqual(out["faults"]["reset"], [1])
        self.assertEqual(out["ranges"][-1], [1, 0, 60])
        self.assertNotIn("log", out)
        row["detail"]["files"] = [{"workers": 2, "facts": {"cuts": 1, "retries": 0}}]
        self.assertEqual(run.compact(row)["facts"], [{"cuts": 1, "retries": 0}])
        self.assertNotIn("hedges", run.compact(row))
        del conn["tcp_sent"]
        self.assertNotIn("tcp_sent", run.compact(row))

    def test_plans_and_protocol_guard(self):
        plan = matrix("adaptive")
        self.assertEqual(len(list(run.cases(plan, ["even"], 1))), 3)
        self.assertEqual(list(run.cases(plan, [], None)), list(run.cases(plan, [], None)))
        with self.assertRaises(ValueError):
            list(run.cases(plan, ["unknown"], None))
        plan["clients"]["cache"]["client"] = "retired"
        with self.assertRaises(ValueError):
            list(run.cases(plan, [], None))

    def test_netem_and_namespace_guard(self):
        self.assertEqual(run.netem({"delay_ms": 20, "loss_pct": 0.15, "rate_mbit": 40}),
                         ["delay", "20ms", "loss", "0.15%", "rate", "40mbit"])
        with self.assertRaises(ValueError):
            run.netem({"loss_pct": -1})
        with mock.patch("run.subprocess.run") as calls:
            run.shape_loopback({"rate_mbit": 20}, False)
            run.shape_loopback({"delay_ms": 50}, True)
            run.shape_loopback({}, True)
            commands = [v.args[0] for v in calls.call_args_list]
            self.assertEqual([cmd[2] for cmd in commands], ["add", "del", "add", "del"])
            self.assertNotIn("rate", commands[2])
        with mock.patch.object(sys, "argv", ["run.py", "matrices/adaptive.json"]), \
             mock.patch("run.shape_loopback") as shape, mock.patch("sys.stderr"):
            with self.assertRaises(SystemExit):
                run.main()
            shape.assert_not_called()

    def test_missing_aria_skips_before_launch(self):
        plan = matrix("adaptive")
        plan["clients"]["cache"]["client"] = "aria2"
        row = next(run.cases(plan, [], None))
        with mock.patch("run.shutil.which", return_value=None):
            run.run_case(row, Path("/missing"))
        self.assertEqual(row["result"], "skip")

    def test_timeout_is_reaped(self):
        child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"],
                                 start_new_session=True)
        expired, usage = run.wait_client(child, time.monotonic() + 0.05)
        self.assertTrue(expired)
        self.assertEqual(child.returncode, -9)
        self.assertGreater(usage["peak_kib"], 0)

    def test_child_pipes_and_summary(self):
        # Exercise the actual two-process harness with protocol fixtures only.
        # Neither fixture performs a transfer or produces benchmark evidence.
        popen = subprocess.Popen
        server = """import json,sys
print(json.dumps(dict(tls=False,port=0,cert=None)),flush=True)
input()
n=json.loads(sys.argv[1])['total']
print(json.dumps(dict(connections=[dict(protocol='h2',wire_bytes=n+32,handshake_us=8)],
 requests=[dict(connection=1,aborted=True,bytes=8),dict(connection=1,aborted=False,bytes=n)],
 unique_bytes=n,t90_us=1000)))
"""
        client = """import json
print(json.dumps(dict(start_us=100,end_us=1100,verified_us=1300)))
"""

        def launch(cmd, **kwargs):
            code = server if cmd[0].name == "bench-server" else client
            return popen([sys.executable, "-c", code, cmd[1]], **kwargs)

        row = next(run.cases(matrix("adaptive"), [], 1))
        with mock.patch("run.subprocess.Popen", side_effect=launch):
            run.run_case(row, Path("/fixtures"))
        self.assertEqual(row["result"], "ok", row)
        self.assertEqual((row["time_ms"], row["tail_ms"], row["verify_ms"]), (1, .1, .2))
        self.assertEqual((row["duplicate_bytes"], row["aborted"], row["h2_streams"]), (8, 1, 2))
        report = "\n".join(summary.tables([row, dict(row, result="error", time_ms=9999),
                                           dict(row, result="skip")]))
        self.assertIn("1 / 1 / 1", report)
        self.assertNotIn("9999", report)
        self.assertEqual(summary.quantiles(list(range(1, 21))), "10.5 / 19")

    def test_aria_switches_match_the_source(self):
        import re
        product = (run.HERE / "../../rust-runtime/src/cache_runtime/aria2.rs").read_text(encoding="utf-8")
        harness = (run.HERE / "src/bin/bench-client.rs").read_text(encoding="utf-8")

        def switches(text):
            block = text.split('"--no-conf",', 1)[1].split("])", 1)[0]
            return re.findall(r'"(--[^"]+)"', block)

        self.assertNotIn("--load-cookies", harness)
        self.assertGreater(len(switches(harness)), 15)
        self.assertEqual(switches(product.split("pub(super) fn download(", 1)[1]), switches(harness))


if __name__ == "__main__":
    unittest.main()

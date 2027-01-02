import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import delta
import summarize


class TestPerfPipeline(unittest.TestCase):
    def test_parse_iai_log(self):
        with tempfile.TemporaryDirectory() as td:
            log = Path(td) / "iai.log"
            log.write_text(
                "iai::render_frame\n"
                "  Instructions:                123456\n"
                "  Estimated Cycles:            200000\n",
                encoding="utf-8",
            )
            parsed = summarize.parse_iai_log(log)
            self.assertEqual(len(parsed), 1)
            self.assertEqual(parsed[0]["name"], "iai::render_frame")
            self.assertEqual(parsed[0]["ir"], 123456)
            self.assertEqual(parsed[0]["est_cycles"], 200000)

    def test_parse_iai_log_parameterized_and_ansi(self):
        with tempfile.TemporaryDirectory() as td:
            log = Path(td) / "iai-param.log"
            log.write_text(
                "\x1b[32miai::cache_reads::library_get_typed\x1b[0m n100:seeded_library(100)\n"
                "  Instructions:                456789\n"
                "  Estimated Cycles:            512000\n"
                "iai::render::render_frame empty:App :: default()\n"
                "  Instructions:                987654\n"
                "  Estimated Cycles:            1024000\n"
                "iai::cache_reads::lcg_rand_idx\n"
                "  Instructions:                321\n"
                "  Estimated Cycles:            400\n",
                encoding="utf-8",
            )
            parsed = summarize.parse_iai_log(log)
            self.assertEqual(
                [p["name"] for p in parsed],
                [
                    "iai::cache_reads::library_get_typed n100",
                    "iai::render::render_frame empty",
                    "iai::cache_reads::lcg_rand_idx",
                ],
            )
            self.assertEqual([p["ir"] for p in parsed], [456789, 987654, 321])
            self.assertEqual([p["est_cycles"] for p in parsed], [512000, 1024000, 400])

    def test_delta_ir_boundary(self):
        self.assertEqual(delta.classify("ir", 1000.0, 1019.0, "ci"), "WARN")
        self.assertEqual(delta.classify("ir", 1000.0, 1021.0, "ci"), "REGR")
        self.assertEqual(delta.classify("ir", 1000.0, 970.0, "ci"), "IMPROVED")

    def test_delta_security_no_increase(self):
        self.assertEqual(delta.classify("no_increase", 2.0, 2.0, "ci"), "PASS")
        self.assertEqual(delta.classify("no_increase", 2.0, 3.0, "ci"), "REGR")
        self.assertEqual(delta.classify("no_increase", 2.0, 1.0, "ci"), "IMPROVED")

    def test_delta_zero_alloc_regression(self):
        self.assertEqual(delta.classify("alloc", 0.0, 0.0, "ci"), "PASS")
        self.assertEqual(delta.classify("alloc", 0.0, 1.0, "ci"), "REGR")

    def test_compare_and_detect_regression(self):
        with tempfile.TemporaryDirectory() as td:
            base = Path(td) / "base.json"
            cur = Path(td) / "cur.json"
            base.write_text(json.dumps({
                "quality": {"build_warnings": 0, "audit_vulns": 2, "binary_bytes": 1000},
                "iai": [{"name": "iai::render_frame", "ir": 1000}],
            }), encoding="utf-8")
            cur.write_text(json.dumps({
                "quality": {"build_warnings": 0, "audit_vulns": 2, "binary_bytes": 1010},
                "iai": [{"name": "iai::render_frame", "ir": 1030}],
            }), encoding="utf-8")
            table, regrs = delta.compare(cur, base, "ci")
            self.assertIn("REGR", table)
            self.assertEqual(len(regrs), 1)
            self.assertEqual(regrs[0][1], "iai::render_frame")

    def test_delta_ci_latency_noise_floor(self):
        self.assertEqual(delta.classify("latency", 15.64, 24.68, "ci"), "PASS")
        self.assertEqual(delta.classify("latency", 15.64, 24.68, "lab"), "REGR")
        self.assertEqual(delta.classify("latency", 300.0, 420.0, "ci"), "WARN")
        self.assertEqual(delta.classify("latency", 500.0, 1050.0, "ci"), "REGR")

    def test_delta_binary_size_and_ripwire_warn_only(self):
        self.assertEqual(delta.classify("binary_size", 17_000_000.0, 22_000_000.0, "ci"), "PASS")
        self.assertEqual(delta.classify("binary_size", 17_000_000.0, 28_000_000.0, "ci"), "WARN")
        self.assertEqual(delta.classify("binary_size", 39_000_000.0, 42_000_000.0, "ci"), "WARN")
        self.assertEqual(delta.classify("warn_no_increase", 0.0, 2.0, "ci"), "WARN")

    def test_delta_cold_start_tiers(self):
        self.assertEqual(delta.classify("cold_start", 4.5, 6.0, "ci"), "PASS")
        self.assertEqual(delta.classify("cold_start", 5.0, 8.5, "ci"), "WARN")
        self.assertEqual(delta.classify("cold_start", 5.0, 16.0, "ci"), "REGR")

    def test_delta_new_workload_and_probe_tiers(self):
        self.assertEqual(delta.classify("cycles", 100.0, 131.0, "ci"), "WARN")
        self.assertEqual(delta.classify("cycles", 100.0, 156.0, "ci"), "REGR")
        self.assertEqual(delta.classify("memory", 20.0, 29.0, "ci"), "PASS")
        self.assertEqual(delta.classify("memory", 20.0, 31.0, "ci"), "WARN")
        self.assertEqual(delta.classify("memory", 20.0, 51.0, "ci"), "REGR")
        self.assertEqual(delta.classify("cpu_pct", 5.0, 7.0, "ci"), "PASS")
        self.assertEqual(delta.classify("cpu_pct", 5.0, 8.5, "ci"), "WARN")
        self.assertEqual(delta.classify("cpu_pct", 5.0, 16.0, "ci"), "REGR")
        self.assertEqual(delta.classify("wire", 1000.0, 1040.0, "ci"), "WARN")
        self.assertEqual(delta.classify("wire", 1000.0, 1060.0, "ci"), "REGR")
        self.assertEqual(delta.classify("tcp_bytes", 1000.0, 1120.0, "ci"), "WARN")
        self.assertEqual(delta.classify("tcp_bytes", 1000.0, 1260.0, "ci"), "REGR")
        self.assertEqual(delta.classify("warn_pct", 10.0, 15.0, "ci"), "WARN")

    def test_extract_net_probe_ttfb_med_ms(self):
        metrics = delta.extract_metrics({"net_probe": {"ttfb_med_ms": 42.5}})
        self.assertIn(("probe", "net_latency_ms"), metrics)
        self.assertEqual(metrics[("probe", "net_latency_ms")], (42.5, "warn_pct"))

    def test_auto_ratchet_preserves_non_null_quality_fields(self):
        with tempfile.TemporaryDirectory() as td:
            base = Path(td) / "base.json"
            cur = Path(td) / "cur.json"
            base.write_text(json.dumps({
                "quality": {
                    "build_warnings": 0,
                    "semgrep_findings": 0,
                    "audit_vulns": 0,
                    "ripwire_gating": 1,
                },
                "iai": [{"name": "iai::render_frame", "ir": 1000}],
            }), encoding="utf-8")
            cur.write_text(json.dumps({
                "quality": {
                    "build_warnings": 0,
                    "semgrep_findings": None,
                    "audit_vulns": None,
                    "ripwire_gating": None,
                },
                "iai": [{"name": "iai::render_frame", "ir": 900}],
            }), encoding="utf-8")
            old_ci = os.environ.pop("CI", None)
            old_gha = os.environ.pop("GITHUB_ACTIONS", None)
            try:
                delta.main([str(cur), str(base), "--mode", "ci"])
            finally:
                if old_ci is not None:
                    os.environ["CI"] = old_ci
                if old_gha is not None:
                    os.environ["GITHUB_ACTIONS"] = old_gha
            updated = json.loads(base.read_text(encoding="utf-8"))
            self.assertEqual(updated["iai"][0]["ir"], 900)
            self.assertEqual(updated["quality"]["semgrep_findings"], 0)
            self.assertEqual(updated["quality"]["audit_vulns"], 0)
            self.assertEqual(updated["quality"]["ripwire_gating"], 1)

    def test_auto_ratchet_blocks_incomplete_summary(self):
        with tempfile.TemporaryDirectory() as td:
            base = Path(td) / "base.json"
            cur = Path(td) / "cur.json"
            base_obj = {
                "quality": {"build_warnings": 0},
                "iai": [{"name": "iai::render_frame", "ir": 1000}],
                "alloc_metrics": [{"suite": "alloc", "name": "frame_bytes", "value": 100}],
            }
            base.write_text(json.dumps(base_obj), encoding="utf-8")
            cur.write_text(json.dumps({
                "quality": {"build_warnings": 0},
                "iai": [],
                "alloc_metrics": [{"suite": "alloc", "name": "frame_bytes", "value": 80}],
            }), encoding="utf-8")
            old_ci = os.environ.pop("CI", None)
            old_gha = os.environ.pop("GITHUB_ACTIONS", None)
            err_buf = io.StringIO()
            try:
                with contextlib.redirect_stderr(err_buf):
                    delta.main([str(cur), str(base), "--mode", "ci"])
            finally:
                if old_ci is not None:
                    os.environ["CI"] = old_ci
                if old_gha is not None:
                    os.environ["GITHUB_ACTIONS"] = old_gha
            self.assertIn("missing iai metrics", err_buf.getvalue())
            after = json.loads(base.read_text(encoding="utf-8"))
            self.assertEqual(after, base_obj)

    def test_delta_severity_order_and_color_ratchet(self):
        import fmt

        with tempfile.TemporaryDirectory() as td:
            base = Path(td) / "base.json"
            cur = Path(td) / "cur.json"
            base.write_text(json.dumps({
                "quality": {"build_warnings": 0},
                "iai": [
                    {"name": "iai::a_pass", "ir": 1000},
                    {"name": "iai::b_warn", "ir": 1000},
                    {"name": "iai::c_impr", "ir": 1000},
                    {"name": "iai::d_regr", "ir": 1000},
                ],
            }), encoding="utf-8")
            cur.write_text(json.dumps({
                "quality": {"build_warnings": 0},
                "iai": [
                    {"name": "iai::a_pass", "ir": 1000},
                    {"name": "iai::b_warn", "ir": 1015},
                    {"name": "iai::c_impr", "ir": 950},
                    {"name": "iai::d_regr", "ir": 1050},
                ],
            }), encoding="utf-8")
            table_color, regrs, counts = delta.compare_detailed(cur, base, "ci", color=True)
            self.assertEqual(len(regrs), 1)
            self.assertEqual(counts, {"REGR": 1, "WARN": 1, "IMPROVED": 1, "PASS": 2, "NEW": 0})
            plain = fmt.strip_ansi(table_color)
            self.assertLess(plain.index("iai::d_regr"), plain.index("iai::b_warn"))
            self.assertLess(plain.index("iai::b_warn"), plain.index("iai::c_impr"))
            self.assertLess(plain.index("iai::c_impr"), plain.index("iai::a_pass"))


if __name__ == "__main__":
    unittest.main()

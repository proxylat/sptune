import json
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
        self.assertEqual(delta.classify("latency", 15.64, 24.68, "ci"), "WARN")
        self.assertEqual(delta.classify("latency", 15.64, 24.68, "lab"), "REGR")
        self.assertEqual(delta.classify("latency", 500.0, 750.0, "ci"), "REGR")


if __name__ == "__main__":
    unittest.main()

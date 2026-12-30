"""Offline admission checks over synthetic fit and run reports. No provider needed."""
import json
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

from contracts.switch_memory import reservation, review


MODEL = "0193a000-1111-7000-8000-1111ccdd1234"
OTHER = "0193a000-1111-7000-8000-1111ccdd1235"
GIB = 1 << 30
DIGEST = "af" * 32


def reports(weights=2 << 20, auxiliary=0):
    kv = 2 * 2 * 64 * 4 * 512
    minimum = max(weights + GIB + kv, (6 * weights + 4) // 5) + auxiliary
    estimate = dict(context=512, weights_bytes=weights, auxiliary_bytes=auxiliary,
                    kv_bytes=kv, qualified=False, minimum_bytes=minimum, shortfall_bytes=0,
                    usable_system_bytes=10 * GIB, usable_graphics_bytes=10 * GIB,
                    rating="graphics", shorter_context=None)
    row = dict(model_id=MODEL, name="sample", variant="sample.gguf", chat_input="declared",
               weight_files=1, auxiliary_files=int(auxiliary > 0), estimate=estimate)
    hardware = dict(total_bytes=16 * GIB, available_bytes=10 * GIB, graphics_bytes=0,
                    unified=True, table_version=1)
    fit = dict(estimates=[row], hypothetical=False, measured=False, hardware=hardware)
    inputs = dict(context=512, weight_bytes=weights, weight_files=1,
                  inputs_sha256=DIGEST, template_sha256="ca" * 32)
    run = dict(model_id=MODEL, inputs=inputs, status="missing_runtime", execution=False, history=False)
    return fit, run


class ReservationTests(unittest.TestCase):
    @patch("contracts.switch_memory.subprocess.run")
    def test_preview_overrides_enabled_profile_history(self, cli):
        fit, run = reports()
        cli.side_effect = [subprocess.CompletedProcess([], 0, json.dumps({"data": data}))
                           for data in (fit, run)]
        root = Path("trial")
        self.assertEqual(review(root, root / "vault", MODEL), reservation(fit, run, MODEL))
        first, second = cli.call_args_list
        for call in (first, second):
            self.assertIn("--offline", call.args[0])
            self.assertEqual(call.kwargs["stdin"], subprocess.DEVNULL)
        self.assertEqual(second.args[0][-6:], ["run", MODEL, "--context", "512", "--no-history", "--dry-run"])

    def test_expected_reservations(self):
        fit, run = reports()
        self.assertEqual(reservation(fit, run, MODEL), (GIB + (2 << 20) + 524288, 10 * GIB, DIGEST))
        # A large weight file activates the 20% floor, rounded up before auxiliary data.
        weights = 6 * GIB + 1
        fit, run = reports(weights, 4096)
        expected = weights + (weights + 4) // 5 + 4096
        self.assertEqual(reservation(fit, run, MODEL), (expected, 10 * GIB, DIGEST))

    def test_both_floors_include_auxiliary_bytes(self):
        for weights in (2 << 20, 6 * GIB + 1):
            fit, run = reports(weights, 4096)
            estimate = fit["estimates"][0]["estimate"]
            estimate["minimum_bytes"] -= 1
            with self.subTest(weights=weights), self.assertRaises(ValueError):
                reservation(fit, run, MODEL)

    def test_one_matching_model(self):
        fit, run = reports()
        row, = fit["estimates"]
        with self.assertRaises(ValueError):
            reservation(fit, run, OTHER)
        for rows in ([], [row, row], [None], [dict(row, model_id=OTHER)]):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                reservation(dict(fit, estimates=rows), run, MODEL)
        with self.assertRaises(ValueError):
            reservation(fit, dict(run, model_id=OTHER), MODEL)

    def test_reports_must_agree(self):
        for field, invalid in (
            ("fit.hypothetical", [True, 0]),
            ("row.chat_input", ["archive_only", "unconfirmed", "incomplete"]),
            ("row.weight_files", [True, 0, 2]),
            ("row.estimate", [None]),
            ("run.execution", [True, 0]),
            ("run.history", [True, 0]),
            ("run.inputs", [None]),
            ("inputs.weight_files", [True, 0, 2]),
            ("inputs.weight_bytes", [0, 4096]),
            ("inputs.context", [256, 512.0]),
            ("estimate.context", [1024, "512"]),
            ("estimate.qualified", [True, 0]),
            ("estimate.weights_bytes", [0, 4096]),
            ("estimate.auxiliary_bytes", [-1, False]),
            ("estimate.kv_bytes", [None, 0, -1, True]),
            ("estimate.shortfall_bytes", [1, False]),
            ("estimate.usable_system_bytes", [GIB, True]),
            ("estimate.minimum_bytes", [0, 11 * GIB]),
            ("inputs.inputs_sha256", [None, DIGEST.upper(), "x" * 64, DIGEST[:-1], DIGEST + "\n"]),
        ):
            group, key = field.split(".")
            for value in invalid:
                fit, run = reports()
                row, = fit["estimates"]
                groups = dict(fit=fit, row=row, run=run, inputs=run["inputs"], estimate=row["estimate"])
                groups[group][key] = value
                with self.subTest(field=field, value=value), self.assertRaises(ValueError):
                    reservation(fit, run, MODEL)

    def test_missing_evidence(self):
        for group, key in [("run", "execution"), ("run", "history"), ("inputs", "weight_files"),
                           ("row", "chat_input"), ("estimate", "kv_bytes"), ("inputs", "inputs_sha256")]:
            fit, run = reports()
            row, = fit["estimates"]
            groups = dict(row=row, run=run, inputs=run["inputs"], estimate=row["estimate"])
            del groups[group][key]
            with self.subTest(group=group, key=key), self.assertRaises(ValueError):
                reservation(fit, run, MODEL)

    def test_consistent_but_invalid_inputs(self):
        fit, run = reports()
        run["inputs"]["context"] = fit["estimates"][0]["estimate"]["context"] = 4096
        with self.assertRaises(ValueError):
            reservation(fit, run, MODEL)
        fit, run = reports(0)
        with self.assertRaises(ValueError):
            reservation(fit, run, MODEL)


if __name__ == "__main__":
    unittest.main()

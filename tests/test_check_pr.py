"""Run with python3 -B -m unittest discover -s tests -p test_check_pr.py."""

import json
import os
import subprocess
import sys
import tempfile
import unittest

from scripts import check_pr

TEMPLATE = check_pr.TEMPLATE.read_text(encoding="utf-8")
VALID = (
    TEMPLATE.replace("F0.?", "F0.4")
    .replace("## Tests", "## Tests\nRan python3 -m unittest and all cases passed.")
    .replace("## Evidence", "## Evidence\nhttps://example.org/runs/123")
    .replace("## Rollback", "## Rollback\nRevert this PR and verify the old checks run.")
    .replace("[ ]", "[X]")
)


class ChecklistTests(unittest.TestCase):
    def test_valid_tasks(self):
        for task in ("F0.1", "F0.4", "F1.6", "F2.6", "F3.6", "F6.5"):
            self.assertEqual(check_pr.validate(VALID.replace("F0.4", task)), [])

    def test_non_roadmap_contributions_keep_the_checklist(self):
        external = VALID.replace("Refs #1", "Refs #42").replace("F0.4", "#42")
        self.assertEqual(check_pr.validate(external), [])
        for bad in (external.replace("Task: #42", "Task: #41"),
                    external.replace("[X]", "[ ]"), external + "\n- [ ] Missing evidence",
                    "Refs #3\n" + external):
            self.assertTrue(check_pr.validate(bad))

    def test_invalid_header(self):
        for value in ("F0.0", "F0.6", "F4.6", "F5.6", "F6.6", "F7.1", "F1.10", "F0.?", "F1.2\nTask: F2.1"):
            self.assertTrue(check_pr.validate(VALID.replace("F0.4", value)))
        for value in ("", "Refs #10", "<!-- Refs #1 -->"):
            self.assertTrue(check_pr.validate(VALID.replace("Refs #1", value)))

    def test_missing_or_unchecked_items(self):
        for line in VALID.splitlines():
            if line.startswith("- [X]"):
                for replacement in ("", "- [x] Something else", line.replace("[X]", "[ ]")):
                    self.assertTrue(check_pr.validate(VALID.replace(line, replacement)))
        self.assertTrue(check_pr.validate(VALID + "\n- [ ] Extra check"))

    def test_missing_sections_and_placeholders(self):
        self.assertTrue(check_pr.validate(TEMPLATE))
        for name in ("Tests", "Evidence", "Rollback", "Checklist"):
            self.assertTrue(check_pr.validate(VALID.replace("## " + name, "")))
        for detail in ("Ran python3 -m unittest and all cases passed.",
                       "https://example.org/runs/123",
                       "Revert this PR and verify the old checks run."):
            for filler in ("", "<!-- ignored text -->", "TBD", "N/A", "TODO later",
                           "No rollback", "Not run", "Not applicable.", "<insert text>", "..."):
                with self.subTest(detail=detail, filler=filler):
                    self.assertTrue(check_pr.validate(VALID.replace(detail, filler)))

    def test_event_file(self):
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "event.json")
            marker = os.path.join(folder, "unexpected")
            for body, expected in ((VALID + f"\n$(touch {marker})", 0), (TEMPLATE, 1), (None, 1)):
                with open(path, "w", encoding="utf-8") as event:
                    json.dump({"pull_request": {"body": body}}, event)
                result = subprocess.run(
                    [sys.executable, "-I", check_pr.__file__],
                    env={"GITHUB_EVENT_PATH": path}, capture_output=True,
                )
                self.assertEqual(result.returncode, expected, result.stderr)
                self.assertNotIn(b"Traceback", result.stderr)
                self.assertFalse(os.path.exists(marker))

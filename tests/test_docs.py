"""Exercise the documented setup, internal navigation and public route inventory."""

from pathlib import Path
import os
import re
import shutil
import tempfile
import unittest

from scripts.init_local import initialize

ROOT = Path(__file__).resolve().parents[1]


class DocsTests(unittest.TestCase):
    def test_private_local_setup_preserves_existing_file(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            shutil.copy(ROOT / ".env.example", root)
            initialize(root)
            path = root / ".env"
            if os.name == "posix":
                self.assertEqual(path.stat().st_mode & 0o077, 0)
            data = path.read_bytes()
            values = dict(line.split("=", 1) for line in data.decode().splitlines()
                          if "=" in line and not line.startswith("#"))
            password = values["POSTGRES_PASSWORD"]
            self.assertTrue(len(password) == 64)
            self.assertTrue(values["DATABASE_URL"] ==
                            f"postgres://postgres:{password}@127.0.0.1:5432/legba")
            with self.assertRaises(FileExistsError):
                initialize(root)
            self.assertTrue(data == path.read_bytes())

    def test_http_inventory(self):
        router = (ROOT / "src/app/router.rs").read_text().split("#[cfg(test)]")[0]
        routes = re.findall(r'\.route\(\s*"(/[^"]+)",\s*(post|get)\(', router)
        self.assertTrue(routes)
        doc = (ROOT / "docs/http.md").read_text()
        self.assertCountEqual([(method.upper(), path) for path, method in routes],
                              re.findall(r"^\| (GET|POST) ([^ ]+)", doc, re.M))

    def test_internal_links(self):
        for file in [*ROOT.glob("*.md"), *(ROOT / "docs").glob("*.md"),
                     *(ROOT / ".github").glob("*.md")]:
            for link in re.findall(r"\]\(([^)]+)\)", file.read_text()):
                if "://" in link or link.startswith("mailto:"):
                    continue
                name, _, anchor = link.partition("#")
                target = file.parent / name if name else file
                with self.subTest(file=file.name, link=link):
                    self.assertTrue(target.resolve().is_relative_to(ROOT))
                    self.assertTrue(target.exists())
                    if anchor:
                        headings = re.findall(r"^#+ (.+)$", target.read_text(), re.M)
                        anchors = [re.sub(r"[^\w -]", "", h.lower()).replace(" ", "-")
                                   for h in headings]
                        self.assertIn(anchor, anchors)

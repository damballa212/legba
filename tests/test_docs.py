"""Exercise the documented setup, internal navigation and public route inventory."""

from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]


class DocsTests(unittest.TestCase):
    def test_guide_index_covers_all_pages(self):
        docs = ROOT / "docs"
        index = docs / "README.md"
        linked = set(re.findall(r"\]\(([^)#]+\.md)(?:#[^)]*)?\)", index.read_text()))
        pages = {page.name for page in docs.glob("*.md") if page != index}
        self.assertFalse(pages - linked, f"Missing from docs/README.md: {pages - linked}")

    def test_worker_settings_reference(self):
        template = (ROOT / ".env.example").read_text()
        settings = set(re.findall(r"^(?:# )?([A-Z][A-Z0-9_]+)=", template, re.M))
        self.assertIn("DATABASE_URL", settings)
        reference = (ROOT / "docs/providers.md").read_text()
        documented = set(re.findall(r"`([A-Z][A-Z0-9_]+)`", reference))
        self.assertFalse(settings - documented, f"Undocumented settings: {settings - documented}")

    def test_guided_setup(self):
        for path in ("README.md", "docs/setup.md"):
            doc = (ROOT / path).read_text()
            self.assertIn("./quip setup", doc)
            self.assertIn("/setup", doc)
            self.assertNotIn("TELEGRAM_ADMIN_USER_IDS", doc)
            self.assertNotIn("TELEGRAM_ALLOWED_CHAT_IDS", doc)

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

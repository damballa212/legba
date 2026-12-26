"""Validate the description in a GitHub pull_request event."""

import json
import os
from pathlib import Path
import re
import sys

TEMPLATE = Path(__file__).resolve().parents[1] / ".github/PULL_REQUEST_TEMPLATE.md"
DETAILS = ("Tests", "Evidence", "Rollback")
PLACEHOLDER = re.compile(
    r"\b(?:todo|tbd|fixme|placeholder|lorem ipsum|coming soon|fill (?:this )?in)\b"
    r"|^<(?!https?://)[^>]+>$|\b(?:insert|enter|add|describe|replace) .* here\b"
    r"|^(?:n/?a|none|nothing|not applicable|not needed|pending|later|yes|ok|"
    r"done|passed|test|example|revert|rollback|xxx+|your .* here|no rollback|"
    r"no tests|no evidence|not tested|not run|to be (?:done|added|determined))$",
    re.IGNORECASE,
)


def validate(body: str) -> list[str]:
    errors = []
    body = re.sub(r"<!--.*?(?:-->|$)", "", body, flags=re.DOTALL)
    lines = [line.strip() for line in body.splitlines() if line.strip()]
    header = []
    sections = {}
    current = header
    for line in lines:
        if line.startswith("## "):
            name = line[3:].strip()
            if name in sections:
                errors.append("Remove duplicate section headings.")
            current = sections[name] = []
        else:
            current.append(line)

    refs = [line for line in header if line.startswith("Refs ")]
    tasks = [line for line in header if line.startswith("Task:")]
    if len(refs) != 1 or not re.fullmatch(r"Refs #[1-9][0-9]*", refs[0]):
        errors.append("Reference one issue on a separate line, for example Refs #1.")
    elif refs[0] == "Refs #1":
        if len(tasks) != 1 or not re.fullmatch(r"Task: +F(?:[0-6]\.[1-5]|[1-3]\.6)", tasks[0]):
            errors.append("Specify one roadmap task, for example Task: F0.4.")
    elif len(tasks) != 1 or tasks[0] != "Task: " + refs[0].split()[1]:
        errors.append("Repeat the linked issue number as the task, for example Task: #42.")

    for name in DETAILS:
        details = [line.strip(" -*_~`.:!?") for line in sections.get(name, [])]
        if len(re.findall(r"\w+", " ".join(details))) < 2 or any(
            PLACEHOLDER.search(line) for line in details
        ):
            errors.append(f"Provide concrete details under ## {name}.")

    required = [
        line.removeprefix("- [ ] ")
        for line in TEMPLATE.read_text(encoding="utf-8").splitlines()
        if line.startswith("- [ ] ")
    ]
    checked = [
        line[6:] for line in sections.get("Checklist", [])
        if line.startswith(("- [x] ", "- [X] "))
    ]
    if not required or sorted(checked) != sorted(required) or any(
        re.match(r"[-*+] +\[ \]", line) for line in lines
    ):
        errors.append("Keep and check every item under ## Checklist.")
    return errors


def main() -> int:
    with open(os.environ["GITHUB_EVENT_PATH"], encoding="utf-8") as event:
        body = json.load(event)["pull_request"]["body"]
    errors = validate(body or "")
    for error in errors:
        print(error, file=sys.stderr)
    return int(bool(errors))


if __name__ == "__main__":
    sys.exit(main())

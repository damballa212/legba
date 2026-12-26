"""Create a private development .env for a new local PostgreSQL volume."""

import os
from pathlib import Path
import secrets


def initialize(root: Path) -> None:
    template = (root / ".env.example").read_text(encoding="utf-8")
    password = secrets.token_hex(32)
    replacements = {
        "POSTGRES_PASSWORD=": f"POSTGRES_PASSWORD={password}",
        "DATABASE_URL=postgres://postgres@127.0.0.1:5432/legba":
            f"DATABASE_URL=postgres://postgres:{password}@127.0.0.1:5432/legba",
    }
    lines = template.splitlines()
    if not all(lines.count(key) == 1 for key in replacements):
        raise ValueError("Unexpected database settings in .env.example")
    content = "".join(replacements.get(line, line) + "\n" for line in lines)
    fd = os.open(root / ".env", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as env:
        env.write(content)


if __name__ == "__main__":
    try:
        initialize(Path(__file__).resolve().parents[1])
    except FileExistsError:
        raise SystemExit("Existing .env preserved. Review your local settings.")
    print("Created .env for a new local database. Keep it private.")

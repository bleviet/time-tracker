#!/usr/bin/env python3
"""Print how each overlay file in expected-rust/ differs from the Python fixture in expected/.

    python3 tests/golden/diff_overlay.py

Prints nothing when expected-rust/ holds no overlay files. Always exits 0.
See DEVIATIONS.md for why each overlay file exists.
"""

import argparse
import difflib
import json
import sys
from pathlib import Path


def comparable_lines(path: Path) -> list[str]:
    """JSON is re-dumped in the fixture convention so the diff shows content, not formatting."""
    if not path.exists():
        return []
    text = path.read_bytes().decode("utf-8", errors="replace")
    if path.suffix == ".json":
        try:
            text = json.dumps(json.loads(text), indent=1, sort_keys=True, ensure_ascii=False) + "\n"
        except ValueError:
            pass
    return text.split("\n")


def overlay_files(golden: Path) -> list[Path]:
    root = golden / "expected-rust"
    return sorted(p.relative_to(root) for p in root.rglob("*") if p.is_file() and p.name != ".gitkeep")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--golden", type=Path, default=Path(__file__).resolve().parent,
                        help="folder that holds expected/ and expected-rust/ (default: this script's folder)")
    golden = parser.parse_args().golden
    for rel in overlay_files(golden):
        old, new = golden / "expected" / rel, golden / "expected-rust" / rel
        old_label = f"expected/{rel.as_posix()}" + ("" if old.exists() else " (absent: new fixture)")
        diff = list(difflib.unified_diff(comparable_lines(old), comparable_lines(new),
                                         old_label, f"expected-rust/{rel.as_posix()}", lineterm=""))
        print("\n".join(diff) if diff else f"{rel.as_posix()}: overlay is identical to expected/")
    return 0


if __name__ == "__main__":
    sys.exit(main())

"""The committed golden fixtures (tests/golden) must match what the app produces today."""

import subprocess
import sys
from pathlib import Path

GENERATOR = Path(__file__).parent / "golden" / "generate.py"


def test_golden_fixtures_match_app_output():
    result = subprocess.run(
        [sys.executable, str(GENERATOR), "--check"],
        capture_output=True, text=True, timeout=600,
    )
    assert result.returncode == 0, result.stdout[-8000:] + result.stderr[-4000:]

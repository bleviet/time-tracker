"""tests/golden/diff_overlay.py shows reviewers each overlay file against the Python fixture."""

import subprocess
import sys
from pathlib import Path

SCRIPT = Path(__file__).parent / "golden" / "diff_overlay.py"


def run(golden: Path) -> subprocess.CompletedProcess:
    return subprocess.run([sys.executable, str(SCRIPT), "--golden", str(golden)],
                          capture_output=True, text=True, timeout=60)


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="")


def test_empty_overlay_prints_nothing(tmp_path):
    write(tmp_path / "expected/reports/a.csv", "a;b\n1;2\n")
    write(tmp_path / "expected-rust/.gitkeep", "")
    result = run(tmp_path)
    assert (result.returncode, result.stdout, result.stderr) == (0, "", "")


def test_committed_overlay_runs_clean():
    result = run(SCRIPT.parent)
    assert (result.returncode, result.stderr) == (0, "")


def test_overlay_file_prints_unified_diff(tmp_path):
    write(tmp_path / "expected/reports/a.csv", "a;b\n1;2\n")
    write(tmp_path / "expected-rust/reports/a.csv", "a;b\n1;3\n")
    result = run(tmp_path)
    assert result.returncode == 0
    assert result.stdout.splitlines() == [
        "--- expected/reports/a.csv",
        "+++ expected-rust/reports/a.csv",
        "@@ -1,3 +1,3 @@",
        " a;b",
        "-1;2",
        "+1;3",
        " ",
    ]


def test_json_is_compared_by_content_not_formatting(tmp_path):
    write(tmp_path / "expected/x.json", '{\n "a": 1,\n "b": 2\n}\n')
    write(tmp_path / "expected-rust/x.json", '{"b": 3, "a": 1}')
    result = run(tmp_path)
    assert [line for line in result.stdout.splitlines() if line[:1] in "+-" and line[:3] not in ("---", "+++")] == [
        '- "b": 2',
        '+ "b": 3',
    ]


def test_overlay_without_python_fixture_shows_as_new(tmp_path):
    write(tmp_path / "expected-rust/timer/new_case.json", '{"a": 1}\n')
    result = run(tmp_path)
    assert result.stdout.splitlines()[:2] == [
        "--- expected/timer/new_case.json (absent: new fixture)",
        "+++ expected-rust/timer/new_case.json",
    ]
    assert '+ "a": 1' in result.stdout.splitlines()

"""Python wrapper around the Signals Analyzer ``sa`` command line.

It runs ``sa batch --format json`` and returns the rows as plain dicts (or a pandas
DataFrame). No compiled extension: install or build ``sa`` (``cargo build --release -p
sa-cli``) and either put it on PATH, set ``SA_BIN``, or pass ``sa=...``.

    import signalsanalyzer as sa
    rows = sa.info("records/", recursive=True)
    rows = sa.classify("records/", recursive=True, iq=True, raw_type="cf32", raw_sr=1_000_000)
    df = sa.to_dataframe(rows)          # needs pandas
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path
from typing import Any, Iterable, Sequence, Union

__all__ = ["SaError", "find_sa", "batch", "info", "classify", "to_dataframe"]

PathLike = Union[str, "os.PathLike[str]"]


class SaError(RuntimeError):
    """``sa`` could not be found or failed before producing a result."""


def find_sa(sa: PathLike | None = None) -> str:
    """Path of the ``sa`` executable: the argument, ``$SA_BIN``, then PATH."""
    cand = sa or os.environ.get("SA_BIN") or shutil.which("sa")
    if not cand or not Path(cand).exists() and shutil.which(str(cand)) is None:
        raise SaError("the `sa` executable was not found: put it on PATH, set SA_BIN or pass sa=...")
    return str(cand)


def batch(
    paths: PathLike | Iterable[PathLike],
    op: str = "info",
    *,
    recursive: bool = False,
    ext: Sequence[str] | None = None,
    jobs: int | None = None,
    iq: bool = False,
    raw_type: str | None = None,
    raw_sr: float | None = None,
    extra_args: Sequence[str] = (),
    sa: PathLike | None = None,
    timeout: float | None = None,
) -> list[dict[str, Any]]:
    """Run ``sa batch`` and return one dict per file.

    A file that could not be read is a row with ``error`` set (the other columns are
    ``None``); it does not raise. ``extra_args`` are passed to ``sa batch`` unchanged
    (for example ``["--max-segment", "10"]``).
    """
    if isinstance(paths, (str, os.PathLike)):
        paths = [paths]
    cmd = [find_sa(sa), "batch", "--op", op, "--format", "json"]
    if recursive:
        cmd.append("--recursive")
    if ext:
        cmd += ["--ext", ",".join(ext)]
    if jobs:
        cmd += ["--jobs", str(jobs)]
    if iq:
        cmd.append("--iq")
    if raw_type:
        cmd += ["--type", raw_type]
    if raw_sr is not None:
        cmd += ["--raw-sr", repr(float(raw_sr))]
    cmd += list(extra_args)
    cmd += ["--"] + [os.fspath(p) for p in paths]
    done = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    # Exit status 1 with a JSON array on stdout = some files failed (rows carry the error).
    try:
        rows = json.loads(done.stdout)
    except json.JSONDecodeError:
        msg = done.stderr.strip() or done.stdout.strip() or f"exit status {done.returncode}"
        raise SaError(f"sa batch failed: {msg}") from None
    return rows


def info(paths: PathLike | Iterable[PathLike], **kw: Any) -> list[dict[str, Any]]:
    """Format, kind, rate, centre, length of each file (headers only)."""
    return batch(paths, "info", **kw)


def classify(paths: PathLike | Iterable[PathLike], **kw: Any) -> list[dict[str, Any]]:
    """``info`` plus class, confidence, br_baud, carrier_hz, n_ary of each file."""
    return batch(paths, "classify", **kw)


def to_dataframe(rows: list[dict[str, Any]]):
    """The rows as a pandas DataFrame (pandas is imported here, it is optional)."""
    import pandas as pd

    return pd.DataFrame(rows)

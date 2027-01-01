import json
import os
import struct
import subprocess
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import signalsanalyzer as sa  # noqa: E402

SA = os.environ.get("SA_BIN") or next(
    (str(p) for p in (Path(__file__).resolve().parents[2] / "target").glob("*/sa") if p.is_file()),
    None,
)
needs_sa = pytest.mark.skipif(not SA, reason="no sa binary (set SA_BIN or build sa-cli)")


def cf32(path, n=4000, f=0.05):
    import math

    with open(path, "wb") as fh:
        for k in range(n):
            fh.write(struct.pack("<ff", math.cos(2 * math.pi * f * k), math.sin(2 * math.pi * f * k)))


def test_missing_binary(monkeypatch):
    monkeypatch.delenv("SA_BIN", raising=False)
    monkeypatch.setenv("PATH", "")
    with pytest.raises(sa.SaError):
        sa.find_sa()


@needs_sa
def test_info_rows_and_failed_file(tmp_path):
    good = tmp_path / "a.cf32"
    cf32(good)
    rows = sa.info([good, tmp_path / "missing.cf32"], sa=SA, raw_type="cf32", raw_sr=8000)
    assert [Path(r["file"]).name for r in rows] == ["a.cf32", "missing.cf32"]
    assert rows[0]["samples"] == 4000 and rows[0]["kind"] == "complex"
    assert rows[0]["sample_rate_hz"] == 8000 and rows[0]["error"] is None
    assert rows[1]["error"] and rows[1]["samples"] is None


@needs_sa
def test_directory_and_classify(tmp_path):
    cf32(tmp_path / "x.cf32")
    rows = sa.classify(tmp_path, sa=SA, raw_type="cf32", raw_sr=8000, jobs=1)
    assert len(rows) == 1 and rows[0]["class"] and rows[0]["confidence"] is not None


@needs_sa
def test_dataframe(tmp_path):
    pd = pytest.importorskip("pandas")
    cf32(tmp_path / "x.cf32")
    df = sa.to_dataframe(sa.info(tmp_path, sa=SA, raw_type="cf32", raw_sr=8000))
    assert isinstance(df, pd.DataFrame) and df.loc[0, "samples"] == 4000

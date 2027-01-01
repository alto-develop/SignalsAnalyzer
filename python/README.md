# signalsanalyzer (Python)

A thin wrapper over the `sa` command line of Signals Analyzer: `info` and `classify` for
many recordings at once, returned as dicts or a pandas DataFrame. It needs the `sa`
executable (from a release, or `cargo build --release -p sa-cli`): on PATH, in `$SA_BIN`,
or `sa=` argument.

```python
import signalsanalyzer as sa

rows = sa.info("M:/records", recursive=True)
rows = sa.classify("M:/records", recursive=True, iq=True, raw_type="cf32", raw_sr=1_000_000)
df = sa.to_dataframe(rows)        # pip install pandas
df[df.error.isna()].groupby("class").size()
```

Install from the repository: `pip install ./python` (add `[pandas]` for the DataFrame helper).
A row of a file that failed has `error` set and the other fields `None`.
Columns: see `sa batch --help` and docs/CLI.md.

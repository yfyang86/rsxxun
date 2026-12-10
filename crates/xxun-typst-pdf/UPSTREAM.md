# Where this crate comes from

*Written by `tools/fork_diff.py`. Do not edit by hand.*

`xxun-typst-pdf` is xxun's own copy of typst's PDF exporter: crates.io, `typst-pdf` 0.15.1. Upstream calls it `typst-pdf`.

Licence: Apache-2.0, as upstream's. The copyright of everything
but xxun's changes is upstream's.

xxun changed **19 lines added, 0 removed, in 1 files**. Every one
of them is in [`OURS.diff`](OURS.diff); why, sprint by sprint, is in
[`LOCAL-CHANGES.md`](LOCAL-CHANGES.md). Upstream is not asked to take
them, and nothing here reaches upstream's repository.

- `src/convert.rs`

## Moving to a newer upstream

1. Change `version` for this crate in `tools/fork_diff.py`.
2. Replace `src/` with the new version's.
3. `git apply --directory=crates/xxun-typst-pdf -p1 crates/xxun-typst-pdf/OURS.diff`.
4. `tools/fork_diff.py`; then xxun's tests and `harness/same_outputs.py`.

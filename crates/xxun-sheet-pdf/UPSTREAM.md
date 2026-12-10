# Where this crate comes from

*Written by `tools/fork_diff.py`. Do not edit by hand.*

`xxun-sheet-pdf` is xxun's own copy of the PDF writer for workbooks: [storytold/gridcraft](https://github.com/storytold/gridcraft), `crates/pdf`, at commit `1b92ec071e407895f4245b238bf4063ef1efdb68`. It keeps the package name `gridcraft-pdf`: see below.

Licence: MIT OR Apache-2.0, as upstream's. The copyright of everything
but xxun's changes is upstream's.

xxun changed **466 lines added, 19 removed, in 4 files**. Every one
of them is in [`OURS.diff`](OURS.diff); why, sprint by sprint, is in
[`LOCAL-CHANGES.md`](LOCAL-CHANGES.md). Upstream is not asked to take
them, and nothing here reaches upstream's repository.

- `src/arabic.rs`
- `src/fallback.rs`
- `src/lib.rs`
- `src/tests.rs`

## Why this one keeps upstream's name

xxun does not call this crate to print a workbook. Upstream's
`gridcraft-engine` does, and xxun's changes are in what the engine
calls. So the engine has to be given this crate in place of its own,
which cargo does only for a crate of the same name (the `[patch]` entry
in xxun's `Cargo.toml`). Every other fork is a crate xxun calls itself,
under its own name.

## Moving to a newer upstream

1. Change `rev` for this crate in `tools/fork_diff.py`, and the `rev` of
   its sibling crates in this crate's `Cargo.toml`, to the new commit.
2. Replace `src/` (and `tests/`) with upstream's at that commit.
3. `git apply --directory=crates/xxun-sheet-pdf -p1 crates/xxun-sheet-pdf/OURS.diff`
   (or apply it by hand where upstream moved).
4. `tools/fork_diff.py` to rewrite `OURS.diff`; then this crate's tests,
   xxun's tests, and `harness/same_outputs.py` against the previous build.

# Where this crate comes from

*Written by `tools/fork_diff.py`. Do not edit by hand.*

`xxun-deck-pdf` is xxun's own copy of the PDF writer for decks: [storytold/deckcraft](https://github.com/storytold/deckcraft), `crates/pdf`, at commit `7fbdc085ebfd6ded43abd3d12a87377a7a0fa852`. Upstream calls it `deckcraft-pdf`.

Licence: MIT OR Apache-2.0, as upstream's. The copyright of everything
but xxun's changes is upstream's.

xxun changed **93 lines added, 2 removed, in 2 files**. Every one
of them is in [`OURS.diff`](OURS.diff); why, sprint by sprint, is in
[`LOCAL-CHANGES.md`](LOCAL-CHANGES.md). Upstream is not asked to take
them, and nothing here reaches upstream's repository.

- `src/lib.rs`
- `src/tests.rs`

## Moving to a newer upstream

1. Change `rev` for this crate in `tools/fork_diff.py`, and the `rev` of
   its sibling crates in this crate's `Cargo.toml`, to the new commit.
2. Replace `src/` (and `tests/`) with upstream's at that commit.
3. `git apply --directory=crates/xxun-deck-pdf -p1 crates/xxun-deck-pdf/OURS.diff`
   (or apply it by hand where upstream moved).
4. `tools/fork_diff.py` to rewrite `OURS.diff`; then this crate's tests,
   xxun's tests, and `harness/same_outputs.py` against the previous build.

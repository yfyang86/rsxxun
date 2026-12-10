# Where this crate comes from

*Written by `tools/fork_diff.py`. Do not edit by hand.*

`xxun-docbin` is xxun's own copy of the Word 97-2003 and 6.0/95 reader: [storytold/craft-libs](https://github.com/storytold/craft-libs), `crates/doc-binary`, at commit `b436ae992591173ce53fdb1314421ba2d8897e49`. Upstream calls it `craft-doc-binary`.

Licence: MIT OR Apache-2.0, as upstream's. The copyright of everything
but xxun's changes is upstream's.

xxun changed **1080 lines added, 39 removed, in 9 files**. Every one
of them is in [`OURS.diff`](OURS.diff); why, sprint by sprint, is in
[`LOCAL-CHANGES.md`](LOCAL-CHANGES.md). Upstream is not asked to take
them, and nothing here reaches upstream's repository.

- `src/fib.rs`
- `src/fmt.rs`
- `src/lib.rs`
- `src/notes.rs`
- `src/piece.rs`
- `src/table.rs`
- `src/tests.rs`
- `src/tests/word6.rs`
- `src/word6.rs`

## Moving to a newer upstream

1. Change `rev` for this crate in `tools/fork_diff.py`, and the `rev` of
   its sibling crates in this crate's `Cargo.toml`, to the new commit.
2. Replace `src/` (and `tests/`) with upstream's at that commit.
3. `git apply --directory=crates/xxun-docbin -p1 crates/xxun-docbin/OURS.diff`
   (or apply it by hand where upstream moved).
4. `tools/fork_diff.py` to rewrite `OURS.diff`; then this crate's tests,
   xxun's tests, and `harness/same_outputs.py` against the previous build.

# Where this crate comes from

*Written by `tools/fork_diff.py`. Do not edit by hand.*

`xxun-rtf` is xxun's own copy of the RTF reader and writer: [storytold/craft-libs](https://github.com/storytold/craft-libs), `crates/rtf`, at commit `b436ae992591173ce53fdb1314421ba2d8897e49`. Upstream calls it `craft-rtf`.

Licence: MIT OR Apache-2.0, as upstream's. The copyright of everything
but xxun's changes is upstream's.

xxun changed **535 lines added, 11 removed, in 11 files**. Every one
of them is in [`OURS.diff`](OURS.diff); why, sprint by sprint, is in
[`LOCAL-CHANGES.md`](LOCAL-CHANGES.md). Upstream is not asked to take
them, and nothing here reaches upstream's repository.

- `src/doc.rs`
- `src/doc/mathrtf.rs`
- `src/doc/parse.rs`
- `src/doc/reader.rs`
- `src/doc/styles.rs`
- `src/doc/tests.rs`
- `src/doc/tests_xxun.rs`
- `src/doc/text.rs`
- `src/doc/word.rs`
- `src/lib.rs`
- `tests/read_write.rs`

## Moving to a newer upstream

1. Change `rev` for this crate in `tools/fork_diff.py`, and the `rev` of
   its sibling crates in this crate's `Cargo.toml`, to the new commit.
2. Replace `src/` (and `tests/`) with upstream's at that commit.
3. `git apply --directory=crates/xxun-rtf -p1 crates/xxun-rtf/OURS.diff`
   (or apply it by hand where upstream moved).
4. `tools/fork_diff.py` to rewrite `OURS.diff`; then this crate's tests,
   xxun's tests, and `harness/same_outputs.py` against the previous build.

# Local changes to typst-pdf

> Since Sprints/S42 this crate is xxun's own, at `crates/xxun-typst-pdf`, and no longer a copy
> under `vendor/`. Where it came from and at which commit: `UPSTREAM.md`. Every
> changed line: `OURS.diff`. Below: why, sprint by sprint, as written at the time.

This directory is the `typst-pdf` 0.15.1 crate from crates.io, unchanged
except for the four edits marked `LOCAL CHANGE` in `src/convert.rs`.

`typst-pdf` is part of [Typst](https://github.com/typst/typst), Copyright
the Typst Project Developers, licensed under the Apache License, Version 2.0.

## Why the copy exists

The deck engine (deckcraft) writes PDF through a fork of the `krilla`
library. Cargo resolves one `krilla` per build, and this project replaces
the crates.io crate with deckcraft's fork through `[patch.crates-io]`. The
fork is a newer `krilla` with settings, errors and features that `typst-pdf`
0.15.1 does not know, so the stock crate no longer compiles against it.
The four edits make it compile; none changes what typst-pdf writes for a
document:

1. `SerializeSettings { .. }` ends with `..Default::default()`, so the
   five settings the fork adds take the fork's own defaults.
2. The `match` on `KrillaError` in `finish` gets a catch-all arm that
   reports the error as a bug.
3. The `match` on `ValidationError` in `convert_error` gets a catch-all
   arm that reports a disallowed feature.
4. The `match` on `VersionedFeature` gets a catch-all arm with a generic
   "needs a newer PDF version" message.

To move to another `typst-pdf` release, take the new crate from the
registry, re-apply the four edits and update this file.

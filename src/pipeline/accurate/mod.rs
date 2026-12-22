//! Accurate mode: the storytold engines, selected with `--accurate-mode`.
//!
//! The default engines rebuild a file's content; these rebuild its layout.
//! Each converter reads the legacy format with its engine's own reader and
//! writes OOXML, or renders pages, from the engine's model, so shapes keep
//! their positions and tables and figures keep their geometry. The cost is
//! speed and memory. A file an engine refuses fails with the engine's
//! reason: accurate mode never falls back to a default engine, whose
//! layout is what the mode was asked not to produce.
//!
//! The deck engine does double duty: it is also the reader of the default
//! `pptx` target, which keeps office_oxide only as the salvage for the
//! decks it refuses (`pipeline::to_pptx`).

pub mod deck;
pub mod fonts;
pub mod metrics;
pub mod overflow;
pub mod rows;
pub mod sheets;
pub mod word;

//! What xxun knows about fonts that needs no engine (Sprints/S37).
//!
//! - [`names`]: a font's canonical name, the faces that stand in for it,
//!   the script of a text and the faces of a script.
//! - [`metrics`]: the widths and line heights of the fonts Office ships,
//!   and a font file rewritten to carry them.
//!
//! The code that hands faces to gridcraft, wordcraft, deckcraft and the
//! SVG reader stays in xxun (`pipeline::accurate::fonts`, `pipeline::vector`).

pub mod metrics;
pub mod names;

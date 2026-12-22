//! Himmelskoordinaten, Objektkataloge, deutsche Namen, Suche und Sternbildlinien.

pub mod catalog;
pub mod field;
pub mod figures;
pub mod names;
pub mod search;
pub mod solve;
pub mod targets;
pub mod wcs;

pub use catalog::{Catalog, CatalogError, ObjectSummary};
pub use field::{Field, FieldLimits, FieldObject, FieldStar};
pub use figures::{CONSTELLATION_LINES_CREDIT, ConstellationFigure, constellation_figures};
pub use search::{HitKind, SearchHit, search_constellations};
pub use solve::{SolveError, SolveHint, SolveMethod, Solved};
pub use targets::{PlanTarget, PlanTargets};
pub use wcs::{Sip, Wcs, separation_deg};

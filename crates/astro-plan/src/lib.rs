//! Planung: Was lässt sich in einer Nacht von einem Standort aus aufnehmen, wie lange und wie gut?
//!
//! Rechnet offline auf Grundlage von `astro-night`, ohne Dateien, ohne Datenbank und ohne Netz.
//!
//! Vereinbarungen:
//! - Zeitpunkte sind Millisekunden seit 1970 (UTC), Winkel Grad, Ziele J2000 wie im Index.
//! - Azimut von Nord über Ost (Nord 0°, Ost 90°), Höhen geometrisch ohne Refraktion.
//! - Eine Nacht heißt nach dem Datum ihres Abends (`JJJJ-MM-TT`), wie `light.night` im Index.
//! - Der Standort kommt nur als Parameter herein. Er wird nirgends gespeichert, ausgegeben oder protokolliert.

mod frame;
mod goal;
mod night;
mod places;
mod rating;
mod scope;
mod window;
mod year;

pub use frame::{HorizonFrame, SIDEREAL_DEG_PER_MS, horizon_frame};
pub use goal::{Goal, TargetClass};
pub use night::{BestMoment, NightKind, NightSky, PlanNight, Span, TargetNight, TrackPoint, night_of};
pub use places::{Place, Sighting, distance_km, places};
pub use rating::{FilterChoice, Rating, RatingInput, appeal, field_fill, rate};
pub use scope::{Connection, DEFAULT_SCOPE, Maker, SCOPES, Scope, default_scope, scope};
pub use window::{
    DIRECTIONS, DirectionChoice, FREE_FROM_DEG, MARGIN_DEG, MIN_FRAMES, SECTOR_DEG, SECTORS, SeenSector, Sight, SkyWindow, Zone,
};
pub use year::{YearCurve, YearNight, YearSky};

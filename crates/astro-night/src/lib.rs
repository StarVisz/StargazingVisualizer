//! Sonne, Mond, Objekthöhe und Dämmerung für die Nacht-Statistik.
//!
//! Rechnet offline nach Jean Meeus, „Astronomical Algorithms“ (2. Auflage), ohne Dateien und ohne Netz.
//! Genauigkeit: Sonne etwa 0,01°, Mond etwa 0,05°, Höhen etwa 0,1°. Mehr braucht die Statistik nicht.
//!
//! Vereinbarungen:
//! - Zeitpunkte sind Millisekunden seit 1970 (UTC) wie im Index, intern Julianisches Datum (UT). TT = UT + 69,2 s.
//! - Winkel in Grad. Rektaszension 0 bis 360°, Azimut von Nord über Ost (Nord 0°, Ost 90°).
//! - Höhen sind geometrisch, ohne Refraktion. Sonnenauf- und -untergang gelten bei einer Höhe der Sonnenmitte von
//!   −0,833° (Refraktion und Sonnenradius), die Dämmerungen bei −6°, −12° und −18°.
//! - Der Aufnahmestandort kommt nur als Parameter herein. Er wird nirgends gespeichert, ausgegeben oder protokolliert.

mod coords;
mod moon;
mod night;
mod sun;
mod time;

pub use coords::{
    Equatorial, Horizontal, Site, airmass, angular_separation, horizontal, precess_from_j2000, sidereal_time,
};
pub use moon::{MoonPosition, moon_illumination, moon_position, moon_topocentric};
pub use night::{CurvePoint, Darkness, SkyAt, Twilight, curve, darkness, sky_at, twilight};
pub use sun::sun_position;
pub use time::{julian_day, parse_utc};

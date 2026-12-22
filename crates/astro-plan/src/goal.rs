//! Vorschlag für die Zielzeit eines Projekts.

use serde::{Deserialize, Serialize};

/// Grobe Klasse eines Ziels, aus der sich die vorgeschlagene Belichtungszeit ergibt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TargetClass {
    /// Offene und kugelförmige Sternhaufen, Sterne: 1,5 Stunden.
    Cluster,
    /// Helle Nebel: 4 Stunden.
    Bright,
    /// Schwache Nebel und Galaxien: 8 Stunden.
    Faint,
}

/// Zielzeit in Sekunden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Goal(pub u32);

impl TargetClass {
    pub fn goal(self) -> Goal {
        match self {
            TargetClass::Cluster => Goal(5_400),
            TargetClass::Bright => Goal(14_400),
            TargetClass::Faint => Goal(28_800),
        }
    }

    /// Klasse nach der Objektart aus `astro_sky::ObjectSummary::kind`, wenn das Ziel nicht in der kuratierten Auswahl
    /// steht. Im Zweifel `Faint`: Lieber zu viel Zeit vorschlagen als zu wenig.
    pub fn from_kind(kind: &str) -> TargetClass {
        match kind {
            "open-cluster" | "globular-cluster" | "star" | "double-star" | "association" => TargetClass::Cluster,
            "planetary-nebula" => TargetClass::Bright,
            _ => TargetClass::Faint,
        }
    }
}

//! Hält Windows wach, solange Aufträge laufen. Sonst ginge der Rechner beim Archivieren vieler Projekte nach der
//! eingestellten Zeit in den Ruhezustand, und das Seestar wäre danach abgemeldet. Der Bildschirm darf ausgehen.

use std::marker::PhantomData;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};

/// Gilt für den Thread, der den Wert anlegt, bis er verworfen wird.
#[derive(Debug)]
pub struct StayAwake {
    /// Windows merkt sich den Wunsch je Thread, deshalb darf der Wert nicht in einen anderen wandern.
    _thread: PhantomData<*const ()>,
}

impl StayAwake {
    #[expect(clippy::new_without_default, reason = "Wirkt auf den Thread, ist also kein Vorgabewert")]
    pub fn new() -> StayAwake {
        // SAFETY: Der Aufruf nimmt nur Schalter entgegen. Misslingt er, schläft der Rechner wie gewohnt ein.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        StayAwake { _thread: PhantomData }
    }
}

impl Drop for StayAwake {
    fn drop(&mut self) {
        // SAFETY: wie oben, nimmt den Wunsch wieder zurück.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

import { describe, expect, it } from "vitest";
import { versionName, versionOf } from "./fassung";

const localMs = (year: number, month: number, day: number, hour: number, minute = 0) =>
  new Date(year, month - 1, day, hour, minute).getTime();

describe("versionOf", () => {
  it("liefert für alle echten Namen aus der Tabelle den erwarteten Stand", () => {
    const cases: {
      relPath: string;
      modifiedMs: number;
      date: string;
      untilNight: string;
    }[] = [
      {
        relPath: "old/Plejaden_2026_11_16.jpg",
        modifiedMs: localMs(2026, 11, 16, 15, 10),
        date: "2026-11-16",
        untilNight: "2026-11-15",
      },
      {
        relPath: "M_45_1117x20sec_2026-03-22_drizzle-2-0x_2026-12-08_1952_og.fit",
        modifiedMs: localMs(2026, 12, 8, 20, 5),
        date: "2026-12-08",
        untilNight: "2026-12-07",
      },
      {
        relPath: "M_31_1129x10sec_2026-08-02.fit",
        modifiedMs: localMs(2026, 10, 8, 13, 27),
        date: "2026-10-08",
        untilNight: "2026-10-07",
      },
      {
        relPath: "CaveNebula.fit",
        modifiedMs: localMs(2026, 12, 10, 14, 37),
        date: "2026-12-10",
        untilNight: "2026-12-09",
      },
      {
        relPath: "CaveNebula.fit",
        modifiedMs: localMs(2026, 12, 10, 22, 30),
        date: "2026-12-10",
        untilNight: "2026-12-10",
      },
      {
        relPath: "Andromeda_2026_10_08.fit",
        modifiedMs: localMs(2026, 11, 2, 9, 0),
        date: "2026-10-08",
        untilNight: "2026-10-07",
      },
      {
        relPath: "Nebel_2026_13_45.fit",
        modifiedMs: localMs(2026, 12, 10, 14, 37),
        date: "2026-12-10",
        untilNight: "2026-12-09",
      },
      {
        relPath: "Nebel_2027_01_05.fit",
        modifiedMs: localMs(2026, 12, 10, 14, 37),
        date: "2026-12-10",
        untilNight: "2026-12-09",
      },
    ];

    for (const entry of cases) {
      expect(versionOf({ relPath: entry.relPath, modifiedMs: entry.modifiedMs })).toEqual({
        date: entry.date,
        untilNight: entry.untilNight,
      });
    }
  });

  it("berücksichtigt die 21-Uhr-Grenze nur, wenn der Tag der Änderungszeit entspricht", () => {
    expect(versionOf({ relPath: "CaveNebula.fit", modifiedMs: localMs(2026, 12, 10, 20, 59) })).toEqual({
      date: "2026-12-10",
      untilNight: "2026-12-09",
    });
    expect(versionOf({ relPath: "CaveNebula.fit", modifiedMs: localMs(2026, 12, 10, 21, 0) })).toEqual({
      date: "2026-12-10",
      untilNight: "2026-12-10",
    });
    expect(versionOf({ relPath: "Plejaden_2026_11_16.jpg", modifiedMs: localMs(2026, 11, 16, 21, 30) })).toEqual({
      date: "2026-11-16",
      untilNight: "2026-11-16",
    });
    // Später am späten Abend kopiert: Uhrzeit der Kopie gehört nicht zum früheren Datum im Namen.
    expect(versionOf({ relPath: "Andromeda_2026_10_08.fit", modifiedMs: localMs(2026, 11, 2, 22, 30) })).toEqual({
      date: "2026-10-08",
      untilNight: "2026-10-07",
    });
  });

  it("rechnet Vortage im Kalender an Zeitumstellungstagen, am 1. Januar und bei Schaltjahren", () => {
    // Sommerzeit-Umstellung 2026-03-29 (23-Stunden-Tag) und Folgetag kurz nach Mitternacht.
    expect(versionOf({ relPath: "M42.fit", modifiedMs: localMs(2026, 3, 29, 0, 30) })).toEqual({
      date: "2026-03-29",
      untilNight: "2026-03-28",
    });
    expect(versionOf({ relPath: "M42.fit", modifiedMs: localMs(2026, 3, 29, 14, 0) })).toEqual({
      date: "2026-03-29",
      untilNight: "2026-03-28",
    });
    expect(versionOf({ relPath: "M42.fit", modifiedMs: localMs(2026, 3, 29, 22, 0) })).toEqual({
      date: "2026-03-29",
      untilNight: "2026-03-29",
    });
    expect(versionOf({ relPath: "M42.fit", modifiedMs: localMs(2026, 3, 30, 0, 30) })).toEqual({
      date: "2026-03-30",
      untilNight: "2026-03-29",
    });

    // Winterzeit-Umstellung 2026-10-25 (25-Stunden-Tag) und Folgetag.
    expect(versionOf({ relPath: "M31.fit", modifiedMs: localMs(2026, 10, 25, 0, 30) })).toEqual({
      date: "2026-10-25",
      untilNight: "2026-10-24",
    });
    expect(versionOf({ relPath: "M31.fit", modifiedMs: localMs(2026, 10, 25, 20, 30) })).toEqual({
      date: "2026-10-25",
      untilNight: "2026-10-24",
    });
    expect(versionOf({ relPath: "M31.fit", modifiedMs: localMs(2026, 10, 25, 22, 0) })).toEqual({
      date: "2026-10-25",
      untilNight: "2026-10-25",
    });
    expect(versionOf({ relPath: "M31.fit", modifiedMs: localMs(2026, 10, 26, 0, 30) })).toEqual({
      date: "2026-10-26",
      untilNight: "2026-10-25",
    });

    // Jahreswechsel und Schaltjahr.
    expect(versionOf({ relPath: "Orion.fit", modifiedMs: localMs(2026, 1, 1, 12, 0) })).toEqual({
      date: "2026-01-01",
      untilNight: "2025-12-31",
    });
    expect(versionOf({ relPath: "Orion_2026_01_01.fit", modifiedMs: localMs(2026, 2, 1, 12, 0) })).toEqual({
      date: "2026-01-01",
      untilNight: "2025-12-31",
    });
    expect(versionOf({ relPath: "Orion.fit", modifiedMs: localMs(2024, 3, 1, 10, 0) })).toEqual({
      date: "2024-03-01",
      untilNight: "2024-02-29",
    });
    expect(versionOf({ relPath: "Orion.fit", modifiedMs: localMs(2026, 3, 1, 10, 0) })).toEqual({
      date: "2026-03-01",
      untilNight: "2026-02-28",
    });
  });

  it("ignoriert Daten in Ordnernamen, reine Ziffernfolgen, Teile längerer Zahlen und ungültige Schalttage", () => {
    const mod = localMs(2026, 12, 10, 14, 37);
    expect(versionOf({ relPath: "2026-10-08/CaveNebula.fit", modifiedMs: mod })).toEqual({
      date: "2026-12-10",
      untilNight: "2026-12-09",
    });
    expect(versionOf({ relPath: "alt_2026_10_08\\CaveNebula.fit", modifiedMs: mod })).toEqual({
      date: "2026-12-10",
      untilNight: "2026-12-09",
    });
    expect(versionOf({ relPath: "Nebel_20261208.fit", modifiedMs: mod })).toEqual({
      date: "2026-12-10",
      untilNight: "2026-12-09",
    });
    expect(versionOf({ relPath: "Nebel_12026-10-08.fit", modifiedMs: mod })).toEqual({
      date: "2026-12-10",
      untilNight: "2026-12-09",
    });
    expect(versionOf({ relPath: "Nebel_2026-10-081.fit", modifiedMs: mod })).toEqual({
      date: "2026-12-10",
      untilNight: "2026-12-09",
    });
    expect(versionOf({ relPath: "Nebel_2026-02-29.fit", modifiedMs: mod })).toEqual({
      date: "2026-12-10",
      untilNight: "2026-12-09",
    });
  });

  it("verarbeitet Dateinamen mit Umlauten", () => {
    expect(
      versionOf({
        relPath: "old/Östlicher_Schleiernebel_Größe_2026-10-08.fit",
        modifiedMs: localMs(2026, 11, 2, 12, 0),
      }),
    ).toEqual({
      date: "2026-10-08",
      untilNight: "2026-10-07",
    });
    expect(
      versionOf({
        relPath: "Löwe2026_11_16.jpg",
        modifiedMs: localMs(2026, 12, 1, 10, 0),
      }),
    ).toEqual({
      date: "2026-11-16",
      untilNight: "2026-11-15",
    });
  });
});

describe("versionName", () => {
  it("entfernt Ordner und Endung und ersetzt Unterstriche durch Leerzeichen", () => {
    expect(versionName({ relPath: "old/Plejaden_2026_11_16.jpg" })).toBe("Plejaden 2026 11 16");
    expect(versionName({ relPath: "old\\Östlicher_Schleiernebel_Größe_2026_11_16.fit" })).toBe(
      "Östlicher Schleiernebel Größe 2026 11 16",
    );
    expect(versionName({ relPath: "CaveNebula.fit" })).toBe("CaveNebula");
    expect(versionName({ relPath: "M_45_drizzle-2.0x.fit" })).toBe("M 45 drizzle-2.0x");
    expect(versionName({ relPath: "old/Ohne_Endung" })).toBe("Ohne Endung");
  });
});

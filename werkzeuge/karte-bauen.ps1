<#
.SYNOPSIS
Schneidet die Karten für die Standorte aus dem Tagesstand von Protomaps (OpenStreetMap, ODbL 1.0).

.DESCRIPTION
Welche Pakete es gibt, steht mit Ausschnitt und Zoomstufe in src-tauri\karten.json. Das Skript holt das Werkzeug `pmtiles`
von GitHub, prüft seine Prüfsumme und lädt damit nur die Kacheln des gewählten Ausschnitts. Protomaps sieht genau das vor
(https://docs.protomaps.com/basemaps/downloads). Gesendet wird nur der Ausschnitt, also ein ganzes Land, nie ein Standort.
Liegt die Datei neben den Katalogen, braucht die App für diese Karte kein Netz mehr.

Wer Pakete zum Herunterladen veröffentlicht, trägt danach Größe und Prüfsumme in karten.json ein. GitHub nimmt nur Dateien
unter 2 GiB an.

`-NurGroesse` lädt nichts und nennt nur, wie groß die Dateien würden.

.EXAMPLE
pwsh -File werkzeuge/karte-bauen.ps1 -NurGroesse
pwsh -File werkzeuge/karte-bauen.ps1 -Paket alpen,welt
#>
[CmdletBinding()]
param(
    [string[]]$Paket = @('deutschland'),
    [string]$Ordner = (Join-Path $env:LOCALAPPDATA 'StargazingVisualizer\kataloge'),
    [string]$Stand,
    [switch]$NurGroesse
)
$ErrorActionPreference = 'Stop'

$fassung = '1.31.2'
$archiv = "go-pmtiles_${fassung}_Windows_x86_64.zip"
$pruefsumme = 'a658baa4d7e55020aef6ca17bd9ff9faa1582671266b36f58c52db0ac8e785a1'

$liste = Get-Content (Join-Path $PSScriptRoot '..\src-tauri\karten.json') -Raw -Encoding utf8 | ConvertFrom-Json
# Mit `pwsh -File` kommt `a,b` als ein einziger Text an.
$auswahl = foreach ($name in ($Paket -split ',').Trim()) {
    $treffer = $liste | Where-Object id -EQ $name
    if (-not $treffer) { throw "Unbekanntes Paket '$name'. Es gibt: $($liste.id -join ', ')" }
    $treffer
}

$arbeit = Join-Path ([IO.Path]::GetTempPath()) "karte-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
New-Item -ItemType Directory $arbeit | Out-Null
try {
    $zip = Join-Path $arbeit $archiv
    Invoke-WebRequest "https://github.com/protomaps/go-pmtiles/releases/download/v$fassung/$archiv" -OutFile $zip
    $ist = (Get-FileHash $zip -Algorithm SHA256).Hash
    if ($ist -ne $pruefsumme) { throw "Prüfsumme von $archiv stimmt nicht: $ist" }
    Expand-Archive $zip (Join-Path $arbeit 'werkzeug')
    $pmtiles = Join-Path $arbeit 'werkzeug\pmtiles.exe'

    if (-not $Stand) {
        # In Klammern, sonst reicht PowerShell die ganze Liste als ein einziges Objekt weiter.
        $staende = (Invoke-RestMethod 'https://build-metadata.protomaps.dev/builds.json') | ForEach-Object { $_.key }
        $Stand = ($staende | Where-Object { $_ -match '^\d{8}\.pmtiles$' } | Sort-Object | Select-Object -Last 1) -replace '\.pmtiles$', ''
        if (-not $Stand) { throw 'Protomaps nennt gerade keinen Tagesstand' }
    }
    $quelle = "https://build.protomaps.com/$Stand.pmtiles"
    foreach ($karte in $auswahl) {
        $ziel = Join-Path $Ordner "karte-$($karte.id).pmtiles"
        if ((Test-Path $ziel) -and -not $NurGroesse) {
            Write-Warning "$ziel gibt es schon und bleibt, wie sie ist."
            continue
        }
        # Erst neben das Ziel, damit eine abgebrochene Datei nie als Karte gilt.
        $teil = "$ziel.teil"
        $optionen = @('extract', $quelle, $teil, "--bbox=$($karte.bbox)", "--maxzoom=$($karte.zoom)")
        if ($NurGroesse) { $optionen += '--dry-run' }
        Write-Information "$($karte.name): Stand $Stand, bis Zoomstufe $($karte.zoom)" -InformationAction Continue
        try {
            & $pmtiles @optionen
            if ($LASTEXITCODE -ne 0) { throw "pmtiles endete mit $LASTEXITCODE" }
            if ($NurGroesse) { continue }
            & $pmtiles verify $teil
            if ($LASTEXITCODE -ne 0) { throw 'Die Karte ist beschädigt' }
            Move-Item $teil $ziel
        }
        finally {
            if (Test-Path $teil) { Remove-Item $teil -Force }
        }
        $datei = Get-Item $ziel
        [pscustomobject]@{
            Paket  = $karte.id
            Bytes  = $datei.Length
            SHA256 = (Get-FileHash $datei -Algorithm SHA256).Hash.ToLowerInvariant()
        } | Format-List
    }
}
finally {
    Remove-Item $arbeit -Recurse -Force
}

<#
.SYNOPSIS
Schneidet die Karte von Deutschland für die Standorte aus dem Tagesstand von Protomaps (OpenStreetMap, ODbL 1.0).

.DESCRIPTION
Holt das Werkzeug `pmtiles` von GitHub, prüft seine Prüfsumme und lädt damit nur die Kacheln des gewählten Ausschnitts.
Protomaps sieht genau das vor (https://docs.protomaps.com/basemaps/downloads). Gesendet wird nur der Ausschnitt, also
ganz Deutschland, nie ein Standort. Das Ergebnis liegt danach neben den Katalogen und die App braucht für die Karte kein
Netz mehr.

`-NurGroesse` lädt nichts und nennt nur, wie groß die Datei würde.

.EXAMPLE
pwsh -File werkzeuge/karte-bauen.ps1 -NurGroesse
pwsh -File werkzeuge/karte-bauen.ps1
#>
[CmdletBinding()]
param(
    [string]$Ziel = (Join-Path $env:LOCALAPPDATA 'StargazingVisualizer\kataloge\karte-deutschland.pmtiles'),
    [string]$Ausschnitt = '5.8,47.2,15.1,55.1',
    [ValidateRange(10, 15)][int]$Zoom = 13,
    [string]$Stand,
    [switch]$NurGroesse
)
$ErrorActionPreference = 'Stop'

$fassung = '1.31.2'
$paket = "go-pmtiles_${fassung}_Windows_x86_64.zip"
$pruefsumme = 'a658baa4d7e55020aef6ca17bd9ff9faa1582671266b36f58c52db0ac8e785a1'

if ((Test-Path $Ziel) -and -not $NurGroesse) { throw "$Ziel gibt es schon. Bitte erst selbst umbenennen oder löschen." }

$arbeit = Join-Path ([IO.Path]::GetTempPath()) "karte-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
New-Item -ItemType Directory $arbeit | Out-Null
try {
    $zip = Join-Path $arbeit $paket
    Invoke-WebRequest "https://github.com/protomaps/go-pmtiles/releases/download/v$fassung/$paket" -OutFile $zip
    $ist = (Get-FileHash $zip -Algorithm SHA256).Hash
    if ($ist -ne $pruefsumme) { throw "Prüfsumme von $paket stimmt nicht: $ist" }
    Expand-Archive $zip (Join-Path $arbeit 'werkzeug')
    $pmtiles = Join-Path $arbeit 'werkzeug\pmtiles.exe'

    if (-not $Stand) {
        # In Klammern, sonst reicht PowerShell die ganze Liste als ein einziges Objekt weiter.
        $staende = (Invoke-RestMethod 'https://build-metadata.protomaps.dev/builds.json') | ForEach-Object { $_.key }
        $Stand = ($staende | Where-Object { $_ -match '^\d{8}\.pmtiles$' } | Sort-Object | Select-Object -Last 1) -replace '\.pmtiles$', ''
        if (-not $Stand) { throw 'Protomaps nennt gerade keinen Tagesstand' }
    }
    $quelle = "https://build.protomaps.com/$Stand.pmtiles"
    # Erst neben das Ziel, damit eine abgebrochene Datei nie als Karte gilt.
    $teil = "$Ziel.teil"
    $optionen = @('extract', $quelle, $teil, "--bbox=$Ausschnitt", "--maxzoom=$Zoom")
    if ($NurGroesse) { $optionen += '--dry-run' }
    Write-Information "Stand $Stand, Ausschnitt $Ausschnitt, bis Zoomstufe $Zoom" -InformationAction Continue
    & $pmtiles @optionen
    if ($LASTEXITCODE -ne 0) { throw "pmtiles endete mit $LASTEXITCODE" }
    if ($NurGroesse) { return }
    & $pmtiles verify $teil
    if ($LASTEXITCODE -ne 0) { throw 'Die Karte ist beschädigt' }
    Move-Item $teil $Ziel
    $datei = Get-Item $Ziel
    [pscustomobject]@{
        Datei  = $datei.FullName
        Bytes  = $datei.Length
        SHA256 = (Get-FileHash $datei -Algorithm SHA256).Hash.ToLowerInvariant()
    } | Format-List
}
finally {
    Remove-Item $arbeit -Recurse -Force
    if (Test-Path "$Ziel.teil") { Remove-Item "$Ziel.teil" -Force }
}

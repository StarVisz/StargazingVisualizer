<#
.SYNOPSIS
Installiert die Prüf-Fassung, startet sie mit leerem Datenordner und entfernt sie wieder.

.DESCRIPTION
Prüft, dass der Installer ohne Adminrechte läuft, die App nach der Installation mit der Ersteinrichtung beginnt und das
Entfernen nichts von den Daten der echten App anfasst. Die echte App und ihr Index bleiben unberührt.

Vorher bauen (mit CARGO_TARGET_DIR=<Projekt>\target\pruefung):
  pnpm tauri build --bundles nsis --config src-tauri/tauri.pruefung.conf.json

.EXAMPLE
pwsh -File werkzeuge/pruefung-installer.ps1
#>
[CmdletBinding()]
param([string]$Bilder = (Join-Path ([IO.Path]::GetTempPath()) 'stargazing-installer'))
$ErrorActionPreference = 'Stop'

$projekt = Split-Path $PSScriptRoot
$paket = Get-ChildItem (Join-Path $projekt 'target\pruefung\release\bundle\nsis\StargazingPruefung_*-setup.exe') |
    Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $paket) { throw 'Erst den Installer der Prüf-Fassung bauen' }

$ziel = Join-Path $env:LOCALAPPDATA 'StargazingPruefung'
$programm = Join-Path $ziel 'stargazing-pruefung.exe'
$verknuepfung = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\StargazingPruefung.lnk'
$echt = Join-Path $env:LOCALAPPDATA 'StargazingVisualizer'
$daten = Join-Path ([IO.Path]::GetTempPath()) "stargazing-installer-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
$script:fehler = 0

function Test-Punkt([string]$Name, [bool]$Gut, [string]$Mehr = '') {
    if (-not $Gut) { $script:fehler++ }
    $zeile = '{0} {1}{2}' -f ($Gut ? 'ok    ' : 'FEHLER'), $Name, ($Mehr ? ": $Mehr" : '')
    Write-Information $zeile -InformationAction Continue
}

# Namen und Größen genügen: Ist die echte App nebenbei offen, ändern sich die Zeiten von selbst.
function Get-Bestand {
    if (-not (Test-Path $echt)) { return '' }
    (Get-ChildItem $echt -File | Where-Object Name -NotMatch '-(wal|shm)$' |
        ForEach-Object { "$($_.Name) $($_.Length)" }) -join "`n"
}

if (Test-Path $programm) { throw "$programm gibt es schon. Bitte erst entfernen." }
$vorher = Get-Bestand
New-Item -ItemType Directory $daten | Out-Null
try {
    $lauf = Start-Process $paket.FullName -ArgumentList '/S' -PassThru -Wait
    Test-Punkt 'Installiert ohne Rückfrage und ohne Adminrechte' ($lauf.ExitCode -eq 0) "$([math]::Round($paket.Length / 1MB, 1)) MB"
    Test-Punkt 'Programm liegt im Benutzerordner' (Test-Path $programm) $programm
    Test-Punkt 'Eintrag im Startmenü' (Test-Path $verknuepfung)
    $beilagen = 'LIZENZEN.txt', 'LICENSE.txt', 'ATTRIBUTIONS.md' | Where-Object { -not (Test-Path (Join-Path $ziel $_)) }
    Test-Punkt 'Lizenztexte liegen bei' (-not $beilagen) "$($beilagen -join ', ')"

    $env:TEIL = 'neu'
    $env:STARGAZING_OFFLINE = '1'
    $ausgabe = & node (Join-Path $PSScriptRoot 'app-fernsteuern.mjs') (Join-Path $PSScriptRoot 'pruefung-rundgang.mjs') `
        --daten $daten --bilder $Bilder --exe $programm 2>&1 | ForEach-Object { "$_" }
    $punkte = @($ausgabe | Where-Object { $_ -match '^(ok|FEHLER) ' })
    $schlecht = @($punkte | Where-Object { $_ -match '^FEHLER' })
    Test-Punkt 'Installierte App zeigt Ersteinrichtung und Rundgang' ($punkte.Count -ge 10 -and -not $schlecht) "$($punkte.Count) Punkte"
    $schlecht | ForEach-Object { Write-Information "       $_" -InformationAction Continue }
}
finally {
    Remove-Item Env:TEIL, Env:STARGAZING_OFFLINE -ErrorAction SilentlyContinue
    $entfernen = Join-Path $ziel 'uninstall.exe'
    if (Test-Path $entfernen) {
        Start-Process $entfernen -ArgumentList '/S' -Wait
        # Der Deinstallierer arbeitet in einer Kopie seiner selbst weiter.
        for ($i = 0; $i -lt 100 -and (Test-Path $programm); $i++) { Start-Sleep -Milliseconds 100 }
    }
    Remove-Item $daten -Recurse -Force
}
Test-Punkt 'Entfernt' (-not (Test-Path $programm) -and -not (Test-Path $verknuepfung))
Test-Punkt 'Daten der echten App unverändert' ((Get-Bestand) -eq $vorher)
if ($script:fehler) { exit 1 }

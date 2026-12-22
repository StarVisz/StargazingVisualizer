<#
.SYNOPSIS
Baut den Installer zum Veröffentlichen aus der bereinigten Fassung und prüft ihn auf private Pfade.

.DESCRIPTION
Rust schreibt die Pfade aller Quelldateien in das Programm, bei einem normalen Bau also auch den Windows-Benutzernamen.
Dieses Skript ersetzt sie beim Übersetzen durch neutrale Namen. Gebaut wird der letzte Commit, und zwar genau die Dateien,
die auch ins öffentliche Repo kommen. Veröffentlicht wird nichts.

Ergebnis: target\veroeffentlichung\Stargazing_<Version>_x64-setup.exe, dazu die Prüfsumme für docs\release.

.EXAMPLE
pwsh -File werkzeuge/installer-bauen.ps1
#>
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'

$projekt = Split-Path $PSScriptRoot
$quelle = Join-Path $projekt 'target\oeffentlich'
$bau = Join-Path $projekt 'target\veroeffentlichung'
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }

function Invoke-Schritt([string]$Name, [scriptblock]$Befehl) {
    Write-Information "== $Name" -InformationAction Continue
    & $Befehl
    if ($LASTEXITCODE) { throw "$Name ist fehlgeschlagen (Code $LASTEXITCODE)" }
}

$vorher = $env:PATH, $env:CARGO_TARGET_DIR, $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $projekt
try {
    Invoke-Schritt -Name 'Öffentliche Fassung zusammenstellen' -Befehl { node werkzeuge/oeffentlich-zusammenstellen.mjs $quelle }

    $env:PATH += ";$(Join-Path $cargo 'bin')"
    $env:CARGO_TARGET_DIR = $bau
    # Der letzte passende Eintrag gewinnt, deshalb steht der allgemeinste vorn. Getrennt wird mit 0x1F, das verträgt Leerzeichen.
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        "--remap-path-prefix=$($env:USERPROFILE)=/home"
        "--remap-path-prefix=$rustup=/rustup"
        "--remap-path-prefix=$cargo=/cargo"
        "--remap-path-prefix=$bau=/bau"
        "--remap-path-prefix=$quelle=/stargazing"
    ) -join [char]0x1F
    Set-Location $quelle
    Invoke-Schritt -Name 'Pakete einrichten' -Befehl { pnpm install --frozen-lockfile --prefer-offline }
    Invoke-Schritt -Name 'Installer bauen' -Befehl { pnpm tauri build --bundles nsis }
}
finally {
    Pop-Location
    $env:PATH, $env:CARGO_TARGET_DIR, $env:CARGO_ENCODED_RUSTFLAGS = $vorher
}

# Der Installer ist gepackt, durchsuchen lässt sich nur das Programm darin.
$programm = Join-Path $bau 'release\stargazing-visualizer.exe'
$inhalt = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($programm))
$verboten = @($env:USERPROFILE.Substring(2), $env:USERPROFILE.Substring(2).Replace('\', '/'), $projekt, $projekt.Replace('\', '/'))
$funde = foreach ($text in $verboten) {
    foreach ($form in $text, (($text.ToCharArray() | ForEach-Object { "$_$([char]0)" }) -join '')) {
        $anzahl = [regex]::Matches($inhalt, [regex]::Escape($form), 'IgnoreCase').Count
        if ($anzahl) { "$text steht $anzahl-mal im Programm" }
    }
}
if ($funde) { throw "Noch nicht veröffentlichbar:`n$($funde -join "`n")" }

$version = (Get-Content (Join-Path $quelle 'src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json).version
if (-not $version -or $version -notmatch '^\d') { $version = (Get-Content (Join-Path $quelle 'package.json') -Raw | ConvertFrom-Json).version }
$name = "Stargazing_${version}_x64-setup.exe"
$installer = Join-Path $bau $name
Copy-Item (Join-Path $bau "release\bundle\nsis\$name") $installer -Force
$summe = (Get-FileHash $installer).Hash.ToLowerInvariant()
Write-Information "`n$installer`nSHA-256: $summe`nKeine privaten Pfade im Programm." -InformationAction Continue
$text = Join-Path $projekt "docs\release\v$version.md"
if ((Test-Path $text) -and -not (Select-String -Path $text -SimpleMatch $summe -Quiet)) {
    Write-Warning "In $text steht noch eine andere Prüfsumme."
}

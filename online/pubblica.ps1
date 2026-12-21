# Pubblica i brani online di RHYTHM BLAST su GitHub Releases.
#
# 1. metti i file audio in online\sorgenti (meglio .ogg o .mp3: pesano poco)
# 2. aggiungili a online\brani.json con autore, titolo e licenza
# 3. da PowerShell:  .\online\pubblica.ps1
#
# Serve GitHub CLI (https://cli.github.com) collegata al tuo account: gh auth login

$ErrorActionPreference = "Stop"
$repo = "DrIce99/Rhythm-Game--Rust-Port-"
$tag  = "songs"
Set-Location $PSScriptRoot

$exe = Join-Path $PSScriptRoot "..\RhythmBlast.exe"
if (-not (Test-Path $exe)) { $exe = Join-Path $PSScriptRoot "..\target\release\RhythmBlast.exe" }
if (Test-Path "release") { Remove-Item -Recurse -Force "release" }

Write-Host "Analisi dei brani e creazione dei livelli..."
# RhythmBlast.exe e' un'app a finestra: PowerShell non la aspetterebbe da solo
$p = Start-Process -FilePath $exe -ArgumentList "--publish", "brani.json", "release" -Wait -NoNewWindow -PassThru
if ($p.ExitCode -ne 0 -or -not (Test-Path "release\catalog.json")) { throw "Preparazione non riuscita (codice $($p.ExitCode))" }

if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
    Write-Host ""
    Write-Host "GitHub CLI non trovata. Pubblica a mano:"
    Write-Host "  https://github.com/$repo/releases/new  ->  tag: $tag"
    Write-Host "  trascina TUTTI i file della cartella online\release e premi Publish release"
    exit 0
}

gh release view $tag -R $repo *> $null
if ($LASTEXITCODE -ne 0) {
    gh release create $tag -R $repo --title "Brani online" --notes "Catalogo dei brani scaricabili da RHYTHM BLAST. Non cancellare: il gioco legge catalog.json da qui."
}
gh release upload $tag (Get-ChildItem release | ForEach-Object { $_.FullName }) -R $repo --clobber
Write-Host ""
Write-Host "Fatto. Nel gioco: Brani online -> Aggiorna."

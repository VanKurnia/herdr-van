# Copies this layout's live files from the Herdr home into the repo.
#
# The Herdr home (~/.config/herdr-app) is the source of truth: edit there, then commit here. Copies
# instead of symlinks: Herdr's asset loader does not follow a symlink, so a linked backdrop or icon
# silently goes missing.
#
# This repo is the look — layout, theme, backdrop, icons, clips. The mods it composes are NOT here;
# they live in herdr-mods (see mods.json) and are installed into ~/.config/herdr-app/mods/ on their
# own. A layout names a mod by folder name, so the two repos never reference each other's paths.
#
# Usage:
#   pwsh -File tools/sync-from-live.ps1
#   pwsh -File tools/sync-from-live.ps1 -HerdrHome 'C:\Users\me\.config\herdr-app'

param(
  [string]$HerdrHome = "$env:USERPROFILE\.config\herdr-app"
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
if (!(Test-Path $HerdrHome)) { throw "Herdr home not found: $HerdrHome" }

# Never copied down: what the app generates, and this repo's own prose.
function Copy-Real($src, $dst) {
  $name = Split-Path $src -Leaf
  if ($name -eq 'jsconfig.json' -or $name -eq 'gpui-kit.d.ts' -or $name -match '\.(error|md)$') { return }
  $dir = Split-Path $dst -Parent
  if (!(Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
  Copy-Item -Path $src -Destination $dst -Force
}

# Clips the floating-gif mod shows. They are content this layout ships with, so they travel here;
# play-cache/ beside them is generated and stays out.
$gifs = Join-Path $HerdrHome 'custom-gif'
if (Test-Path $gifs) {
  Get-ChildItem $gifs -File -Filter '*.gif' | ForEach-Object {
    Copy-Real $_.FullName (Join-Path $repo "custom-gif\$($_.Name)")
  }
}

# Layout, theme, backdrop, program overrides. The brand name is personal and lives in
# ~/.config/herdr-app/mods-config/herdr-van.json, so there is no layout config to sync here.
foreach ($f in @('layouts\herdr-van.json', 'themes\tokyo-night.json', 'backgrounds\tokyo-grid.png', 'programs.json')) {
  $src = Join-Path $HerdrHome $f
  if (Test-Path $src) { Copy-Real $src (Join-Path $repo $f) }
}

# Icons a space can wear, picked from this folder by name. Whole folder, so a new icon needs no edit.
$icons = Join-Path $HerdrHome 'custom-icons'
if (Test-Path $icons) {
  Get-ChildItem $icons -File | Where-Object { $_.Extension -in '.svg', '.png' } | ForEach-Object {
    Copy-Real $_.FullName (Join-Path $repo "custom-icons\$($_.Name)")
  }
}

# The pywal mod rewrites the layout's background to a wallpaper generated on this machine, named
# after its own pixels and never committed. Synced as-is, the repo would ship a layout pointing at a
# file nobody else has, so the copy always names the base backdrop instead.
$layout = Join-Path $repo 'layouts\herdr-van.json'
if (Test-Path $layout) {
  $text = [IO.File]::ReadAllText($layout)
  $base = [regex]::Replace($text, '"image"\s*:\s*"backgrounds/pywal-[^"]*"', '"image": "backgrounds/tokyo-grid.png"')
  if ($base -ne $text) {
    [IO.File]::WriteAllText($layout, $base)
    Write-Host 'layout background reset to the base wallpaper'
  }
}

Write-Host "synced from $HerdrHome"

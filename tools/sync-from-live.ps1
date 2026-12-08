# Copies this layout's live files from the Herdr home into the repo.
#
# The Herdr home is the source of truth: edit there, then commit here. This
# script (and the optional pre-commit hook) keeps the repo in step.
#
# Why copies instead of symlinks: Herdr's asset loader does not follow
# symlinked paths. Linked mod folders still execute their JavaScript, but every
# SVG/PNG inside them (Lucide icons, the background grid) fails to load, and
# the layout's background image is ignored. Real files are required.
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

# Never copied down from the home folder: what the app generates (jsconfig.json,
# gpui-kit.d.ts, *.error), docs, whose installed copies go stale and would
# overwrite edits made here, and dependencies (any vendor/ — they are installed, not written).
$skip = @('jsconfig.json', 'gpui-kit.d.ts')
function Copy-Real($src, $dst) {
  $name = Split-Path $src -Leaf
  if ($skip -contains $name -or $name -match '\.(error|md)$') { return }
  if ($src -match '\\vendor\\|\\__pycache__\\') { return }
  if ($src -match '\\background-silhouette\\art\\') { return }
  $dir = Split-Path $dst -Parent
  if (!(Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
  Copy-Item -Path $src -Destination $dst -Force
}

# Mods. This list is the repo's contents, not "every mod in the home": the layout publishes these
# five, and the personal ones (neo-*, quota, ...) stay behind.
foreach ($m in @('herdr-van', 'herdr-tui-prefix', 'herdr-filechanges', 'media', 'herdr-media-pywal', 'floating-gif', 'background-silhouette')) {
  $src = Join-Path $HerdrHome "mods\$m"
  if (!(Test-Path $src)) { continue }
  Get-ChildItem $src -Recurse -File | ForEach-Object {
    $rel = $_.FullName.Substring($src.Length).TrimStart('\')
    Copy-Real $_.FullName (Join-Path $repo "mods\$m\$rel")
  }
}

# Clips for the floating-gif mod. The source GIFs are content the layout ships with, so they travel
# with the repo; play-cache/ beside them is what tools/gif-frames writes and stays out of both.
$gifs = Join-Path $HerdrHome 'custom-gif'
if (Test-Path $gifs) {
  Get-ChildItem $gifs -File -Filter '*.gif' | ForEach-Object {
    Copy-Real $_.FullName (Join-Path $repo "custom-gif\$($_.Name)")
  }
}

# Layout, theme, backdrop, icon, program overrides.
# herdr-van-config.json is deliberately NOT synced: it is personal.
foreach ($f in @('layouts\herdr-van.json', 'themes\tokyo-night.json', 'backgrounds\tokyo-grid.png', 'custom-icons\pi.svg', 'programs.json')) {
  $src = Join-Path $HerdrHome $f
  if (Test-Path $src) { Copy-Real $src (Join-Path $repo $f) }
}

# The pywal mod rewrites the layout's background to a wallpaper generated on this machine, named
# after its own pixels and never committed. Synced as-is, the repo ships a layout pointing at a file
# nobody else has, so the copy always names the base backdrop instead.
$layout = Join-Path $repo 'layouts\herdr-van.json'
if (Test-Path $layout) {
  $text = [IO.File]::ReadAllText($layout)
  $base = [regex]::Replace($text, '"image"\s*:\s*"backgrounds/pywal-[^"]*"', '"image": "backgrounds/tokyo-grid.png"')
  if ($base -ne $text) {
    [IO.File]::WriteAllText($layout, $base)
    Write-Host 'layout background reset to the base wallpaper'
  }
}

# The silhouette mod points its node's background at a painted PNG named after its own pixels. That
# picture is the person's, so the copy names the base backdrop instead: a repo must not ship someone's
# artwork, and the file it points at is not there either.
$layout = Join-Path $repo 'layouts\herdr-van.json'
if (Test-Path $layout) {
  $text = [IO.File]::ReadAllText($layout)
  $base = [regex]::Replace($text, '"image"\s*:\s*"silhouette/[^"]*"', '"image": "backgrounds/tokyo-grid.png"')
  if ($base -ne $text) {
    [IO.File]::WriteAllText($layout, $base)
    Write-Host 'layout silhouette reset to the base wallpaper'
  }
}

# Every mod declares its dependencies in a requirements.txt beside its code, and they all install
# into one shared vendor/ in the home, which each Python entry point puts on sys.path. The mods are
# found recursively, so a new Python mod needs no edit here — only its manifest. Installed once per
# change: the stamp in that folder holds the union that produced what is already in it.
function Install-ModDeps {
  $manifests = @(Get-ChildItem (Join-Path $HerdrHome 'mods') -Recurse -File -Filter 'requirements.txt' -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -notmatch '\\vendor\\|\\node_modules\\|\\__pycache__\\' } | Sort-Object FullName)
  if (!$manifests) { return }

  $wanted = foreach ($file in $manifests) {
    Get-Content $file | ForEach-Object { $_.Trim() } | Where-Object { $_ -and $_ -notmatch '^#' }
  }
  $union = (@($wanted) | Sort-Object -Unique) -join "`n"
  if (!$union) { return }

  $vendor = Join-Path $HerdrHome 'vendor'
  $python = (Get-Command python.exe -ErrorAction SilentlyContinue).Source
  if (!$python) { Write-Warning 'mod deps: no python.exe on PATH, so the manifests were not installed'; return }
  $stamp = "$python`n$union"
  $stampPath = Join-Path $vendor '.requirements'
  if ((Test-Path $stampPath) -and ((Get-Content $stampPath -Raw).Trim() -eq $stamp.Trim())) { return }

  Write-Host "installing mod dependencies into $vendor"
  New-Item -ItemType Directory -Force -Path $vendor | Out-Null
  $list = Join-Path ([IO.Path]::GetTempPath()) "herdr-mod-deps-$PID.txt"
  try {
    Set-Content -Path $list -Value $union -Encoding utf8
    & $python -m pip install --no-input --no-warn-script-location --disable-pip-version-check --upgrade --target $vendor -r $list
    if ($LASTEXITCODE -ne 0) {
      Write-Warning "mod deps: pip exited $LASTEXITCODE, so the mods that need them stay offline; no stamp written"
      return
    }
    Set-Content -Path $stampPath -Value $stamp -Encoding utf8
  } finally {
    Remove-Item $list -Force -ErrorAction SilentlyContinue
  }
}
Install-ModDeps

Write-Host "synced from $HerdrHome"

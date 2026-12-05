# Starts the media helper hidden and prints its pid (or a reason the mod shows), which the mod
# kills when it closes.
#
# -AppHome rather than -Home: the latter collides with PowerShell's read-only $Home.
param(
  [Parameter(Mandatory = $true)][string]$AppHome,
  [Parameter(Mandatory = $true)][string]$ModDir
)

$ErrorActionPreference = 'Stop'

# Resolved against the app home, never the caller's working directory: a relative path would report
# no-binary while the exe sat in plain sight.
$exe = Join-Path $AppHome 'data\media\bin\media-helper.exe'

# One helper per app home: it outlives a window that closed without stopping it.
$running = Get-CimInstance Win32_Process -Filter "Name='media-helper.exe'" -ErrorAction SilentlyContinue |
  Where-Object { $_.CommandLine -like '*media-helper*' -and $_.CommandLine -like "*$AppHome*" } |
  Select-Object -First 1
if ($running) {
  $running.ProcessId
  exit 0
}

if (-not (Test-Path $exe)) {
  'no-binary'
  exit 1
}

$spawned = Start-Process -FilePath $exe -ArgumentList @('--home', "`"$AppHome`"") -WindowStyle Hidden -PassThru
# The lock names the owner of this home, so a launcher that lost a race reports the winner rather
# than the pid of a helper that is about to exit. A held lock is not readable, so this falls through
# to the pid we started, which is the one that matters.
$lock = Join-Path $AppHome 'data\media\helper.lock'
$owner = $null
for ($i = 0; $i -lt 20 -and -not $owner; $i++) {
  $owner = "$(Get-Content $lock -Raw -ErrorAction SilentlyContinue)".Trim()
  if (-not $owner) { Start-Sleep -Milliseconds 100 }
}
if ($owner -match '^\d+$' -and [int]$owner -ne $spawned.Id) { $owner; exit 0 }
$spawned.Id

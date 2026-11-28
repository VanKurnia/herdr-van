# Live A/B of mods/media: baseline (577e392c) against current HEAD, on the same machine and track.
# Measures what only a running helper can show: process CPU, real publish cadence, torn reads, and how
# many frames actually change on screen. Restores HEAD at the end either way.

param(
  [string]$Baseline = "$env:TEMP\bench-baseline\mods\media",
  [string]$Head = "$env:USERPROFILE\herdr-van\mods\media",
  [string]$Live = "$env:USERPROFILE\.config\herdr-app\mods\media",
  [int]$SampleSeconds = 20
)
$py = "C:\Users\Ivan Kurniawan\AppData\Local\Programs\Python\Python313\python.exe"
$files = @("levels.py", "helper.py", "store.py", "main.js", "sky.js")

function Deploy([string]$src) {
  foreach ($f in $files) { Copy-Item (Join-Path $src $f) (Join-Path $Live $f) -Force }
  Get-ChildItem $Live -Filter "__pycache__" -Directory -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force
  Start-Sleep -Seconds 3
}

function RestartHelper {
  Get-CimInstance Win32_Process -Filter "Name like 'python%'" |
    Where-Object { $_.CommandLine -like "*helper.py*" } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  foreach ($i in 1..25) {
    Start-Sleep -Seconds 1
    if (Get-CimInstance Win32_Process -Filter "Name like 'python%'" | Where-Object { $_.CommandLine -like "*helper.py*" }) { break }
  }
  Start-Sleep -Seconds 8   # let it settle and play a few seconds
}

function HelperCpu([int]$s) {
  $p = Get-CimInstance Win32_Process -Filter "Name like 'python%'" | Where-Object { $_.CommandLine -like "*helper.py*" } | Select-Object -First 1
  if (-not $p) { return -1 }
  $a = (Get-Process -Id $p.ProcessId).CPU; Start-Sleep -Seconds $s; $b = (Get-Process -Id $p.ProcessId).CPU
  [math]::Round((($b - $a) / $s * 100), 1)
}

function AppCpu([int]$s) {
  $p = Get-Process "herdr-app" -ErrorAction SilentlyContinue | Select-Object -First 1
  if (-not $p) { return -1 }
  $a = $p.CPU; Start-Sleep -Seconds $s; $b = (Get-Process -Id $p.Id).CPU
  [math]::Round((($b - $a) / $s * 100), 1)
}

function StreamStats([int]$seconds = 10) {
  $script = @'
import json, os, time
p = os.path.expanduser(r"~/.config/herdr-app/data/media/levels.json")
writes = []; last = None; torn = 0; t0 = time.time()
while time.time() - t0 < SECONDS:
    try:
        body = open(p, encoding="utf-8").read()
    except Exception:
        time.sleep(0.002); continue
    if body != last:
        last = body
        try: writes.append((time.time(), json.loads(body)["l"]))
        except Exception: torn += 1
    time.sleep(0.002)
if len(writes) < 2:
    print(json.dumps({"hz": 0, "torn": torn, "rows": 0})); raise SystemExit
el = writes[-1][0] - writes[0][0]
print(json.dumps({"hz": round(len(writes)/el, 1), "torn": torn, "elapsed": round(el, 1)}))
'@.Replace("SECONDS", $seconds)
  $tmp = Join-Path $env:TEMP "stream_stats.py"
  Set-Content -Path $tmp -Value $script -Encoding utf8
  $out = & $py $tmp 2>&1 | Select-Object -Last 1
  $out | ConvertFrom-Json
}

function SectionMotion([int]$seconds = 10) {
  $script = @'
import json, os, time
p = os.path.expanduser(r"~/.config/herdr-app/data/media/levels.json")
rows = ROWS
SECTIONS = [("sub", 0, 2), ("bass", 2, 6), ("lmid", 6, 10), ("voice", 10, 15), ("pres", 15, 19), ("treb", 19, 24), ("air", 24, 28)]
writes = []; last = None; t0 = time.time()
while time.time() - t0 < SECONDS:
    try:
        body = open(p, encoding="utf-8").read()
    except Exception:
        time.sleep(0.002); continue
    if body != last:
        last = body
        try: writes.append(json.loads(body)["l"])
        except Exception: pass
    time.sleep(0.002)
el = SECONDS
arr = list(zip(*writes))
out = {}
for name, a, b in SECTIONS:
    mean = [sum(v)/len(v) for v in zip(*(arr[i] for i in range(a, min(b, len(arr)))))]
    dots = [round(x*rows) for x in mean]
    out[name] = round(sum(1 for i in range(1, len(dots)) if dots[i] != dots[i-1]) / el, 1)
print(json.dumps(out))
'@
  $rowsFromSky = (Select-String -Path (Join-Path $Live "sky.js") -Pattern "^const PITCH_Y = (\d+)" | Select-Object -First 1)
  $pitch = if ($rowsFromSky) { [int]$rowsFromSky.Matches[0].Groups[1].Value } else { 6 }
  $rows = [math]::Max(2, [math]::Min(12, [math]::Floor((71.4 - 10 - $pitch - 4) / $pitch)))
  $tmp = Join-Path $env:TEMP "section_motion.py"
  Set-Content -Path $tmp -Value $script.Replace("SECONDS", $seconds).Replace("ROWS", $rows) -Encoding utf8
  $out = & $py $tmp 2>&1 | Select-Object -Last 1
  $out | ConvertFrom-Json
}

$results = @{}
foreach ($pair in @(@("A (baseline 577e392)", $Baseline), @("B (HEAD)", $Head))) {
  $label = $pair[0]; $src = $pair[1]
  Write-Host "=== $label ===" -ForegroundColor Cyan
  Deploy $src
  RestartHelper
  $helper = HelperCpu $SampleSeconds
  $app = AppCpu $SampleSeconds
  $stream = StreamStats 10
  $sections = SectionMotion 10
  $results[$label] = [pscustomobject]@{
    HelperCpu = $helper
    AppCpu = $app
    PublishHz = $stream.hz
    TornReads = $stream.torn
    Sections = $sections
  }
  Write-Host ("  helper {0}%  app {1}%  publish {2} Hz  torn {3}" -f $helper, $app, $stream.hz, $stream.torn)
}

# restore HEAD
Deploy $Head
RestartHelper

Write-Host "`n=== summary ===" -ForegroundColor Cyan
$results.Keys | ForEach-Object {
  $r = $results[$_]
  Write-Host ("  {0,-22} helper {1,5}%  app {2,5}%  publish {3,5} Hz  torn {4}" -f $_, $r.HelperCpu, $r.AppCpu, $r.PublishHz, $r.TornReads)
}
$names = @("sub", "bass", "lmid", "voice", "pres", "treb", "air")
Write-Host "`n  per-section motion (dot changes/s)"
Write-Host ("  {0,-22} {1}" -f "version", ($names -join "  "))
$results.Keys | ForEach-Object {
  $s = $results[$_].Sections
  Write-Host ("  {0,-22} {1}" -f $_, (($names | ForEach-Object { "{0,5}" -f $s.$_ }) -join "  "))
}
$results | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $env:TEMP "live_ab.json")
Write-Host "`n  raw: $env:TEMP\live_ab.json  (HEAD restored and running)"

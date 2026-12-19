# pcc-ocr.ps1 — OCR for pcc via Windows.Media.Ocr.
#
# Windows PowerShell 5.1 loads the WinRT projections; PowerShell 7 on this
# machine cannot, and csc has no Windows.winmd/Facades to compile against, so
# this runs under powershell.exe as a helper of pcc.exe.
#
# Capture is done by pcc itself (PrintWindow, so a covered window still works);
# this script only recognises the text in a PNG handed to it.
#
# Usage (called by pcc):
#   powershell.exe -File pcc-ocr.ps1 -Hwnd 12345 [-Find "文本"] [-Words] [-Lang zh-Hans-CN]
#   powershell.exe -File pcc-ocr.ps1 -Region 0,0,800,600 [-Find "文本"] [-Words]
#   powershell.exe -File pcc-ocr.ps1 -Png C:\path\to\shot.png [-Find "文本"] [-Words]

param(
  [string]$Hwnd = "",
  [string]$Region = "",
  [string]$Png = "",
  [string]$Find = "",
  [string]$Lang = "",
  [int]$Index = 0,
  [switch]$Words,
  [string]$Pcc = ""
)

$ErrorActionPreference = 'Stop'

# --- WinRT projections -------------------------------------------------------
[Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime] | Out-Null
[Windows.Graphics.Imaging.BitmapDecoder, Windows.Foundation, ContentType = WindowsRuntime] | Out-Null
[Windows.Storage.StorageFile, Windows.Foundation, ContentType = WindowsRuntime] | Out-Null

# Await helper: IAsyncOperation<T> -> T
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and
    $_.GetParameters().Count -eq 1 -and
    $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
  })[0]

function Await($WinRtTask, $ResultType) {
  $asTask = $asTaskGeneric.MakeGenericMethod($ResultType)
  $netTask = $asTask.Invoke($null, @($WinRtTask))
  $netTask.Wait(-1) | Out-Null
  $netTask.Result
}

# --- Locate pcc.exe so we can reuse its PrintWindow capture -----------------
if (-not $Pcc) {
  $here = Split-Path -Parent $MyInvocation.MyCommand.Path
  $candidates = @(
    (Join-Path $here 'out\pcc.exe'),
    (Join-Path $here 'pcc.exe')
  )
  foreach ($c in $candidates) { if (Test-Path $c) { $Pcc = $c; break } }
}

# --- Produce a PNG ----------------------------------------------------------
$tmpPng = Join-Path ([System.IO.Path]::GetTempPath()) ("pcc-ocr-" + [Guid]::NewGuid().ToString('N') + ".png")
$originX = 0
$originY = 0

if ($Png) {
  if (-not (Test-Path $Png)) { Write-Error "no such png: $Png"; exit 3 }
  $tmpPng = $Png
} elseif ($Hwnd) {
  if (-not $Pcc) { Write-Error "cannot find pcc.exe to capture the window"; exit 3 }
  & $Pcc shot --hwnd $Hwnd --out $tmpPng | Out-Null
  if ($LASTEXITCODE -ne 0 -or -not (Test-Path $tmpPng)) { Write-Error "pcc shot failed"; exit 3 }
} elseif ($Region) {
  $parts = $Region.Split(',')
  if ($parts.Count -ne 4) { Write-Error "-Region needs x,y,w,h"; exit 3 }
  $originX = [int]$parts[0]; $originY = [int]$parts[1]
  $w = [int]$parts[2]; $h = [int]$parts[3]
  Add-Type -AssemblyName System.Drawing
  $bmp = New-Object System.Drawing.Bitmap($w, $h)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($originX, $originY, 0, 0, (New-Object System.Drawing.Size($w, $h)))
  $g.Dispose()
  $bmp.Save($tmpPng, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
} else {
  # Full screen
  Add-Type -AssemblyName System.Drawing
  Add-Type -AssemblyName System.Windows.Forms
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $originX = $b.X; $originY = $b.Y
  $bmp = New-Object System.Drawing.Bitmap($b.Width, $b.Height)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.X, $b.Y, 0, 0, (New-Object System.Drawing.Size($b.Width, $b.Height)))
  $g.Dispose()
  $bmp.Save($tmpPng, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
}

# --- Recognise ---------------------------------------------------------------
$langs = [Windows.Media.Ocr.OcrEngine]::AvailableRecognizerLanguages
if ($langs.Count -eq 0) {
  Write-Error "no OCR language installed (Settings > Time & Language > Language > Options > OCR)"
  exit 3
}

$engine = $null
if ($Lang) {
  $want = $langs | Where-Object { $_.LanguageTag -ieq $Lang } | Select-Object -First 1
  if ($want) { $engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage($want) }
}
if (-not $engine) {
  foreach ($tag in @('zh-Hans-CN', 'zh-Hans', 'zh-Hant', 'en-US', 'en')) {
    $hit = $langs | Where-Object { $_.LanguageTag -ieq $tag } | Select-Object -First 1
    if ($hit) { $engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage($hit); break }
  }
}
if (-not $engine) { $engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages() }
if (-not $engine) { Write-Error "could not create an OCR engine"; exit 3 }

$file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($tmpPng)) ([Windows.Storage.StorageFile])
$stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
$decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
$bitmap = Await ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
$result = Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])

if (-not $Png) { Remove-Item $tmpPng -ErrorAction SilentlyContinue }

# --- Report ------------------------------------------------------------------
$allWords = @()
$allLines = @()
$lineIndex = 0
foreach ($line in $result.Lines) {
  $ws = @()
  foreach ($w in $line.Words) {
    $r = $w.BoundingRect
    $item = [pscustomobject]@{
      Text = $w.Text
      X = [double]$r.X; Y = [double]$r.Y
      W = [double]$r.Width; H = [double]$r.Height
      Line = $lineIndex
    }
    $allWords += $item
    $ws += $item
  }
  $allLines += ,@($ws)
  $lineIndex++
}

if ($Find) {
  $hits = @()

  # 1. Exact word match first: this is the reliable case (Windows OCR keeps a
  #    short CJK phrase as one word, e.g. "此脑").
  foreach ($w in $allWords) {
    if ($w.Text.IndexOf($Find, [StringComparison]::OrdinalIgnoreCase) -ge 0) { $hits += $w }
  }

  # 2. Only if nothing matched, join neighbours *within one line*. Joining across
  #    lines produces a rectangle spanning unrelated rows and reports a phrase
  #    that is not really on screen (verified: "回站" matched "此脑回站").
  if ($hits.Count -eq 0) {
    foreach ($ws in $allLines) {
      if ($ws.Count -lt 2) { continue }
      for ($i = 0; $i -lt $ws.Count; $i++) {
        $joined = $ws[$i].Text
        $x = $ws[$i].X; $y = $ws[$i].Y
        $right = $ws[$i].X + $ws[$i].W
        $bottom = $ws[$i].Y + $ws[$i].H
        for ($j = $i + 1; $j -lt $ws.Count; $j++) {
          $joined += $ws[$j].Text
          if ($ws[$j].X + $ws[$j].W -gt $right) { $right = $ws[$j].X + $ws[$j].W }
          if ($ws[$j].Y + $ws[$j].H -gt $bottom) { $bottom = $ws[$j].Y + $ws[$j].H }
          if ($joined.IndexOf($Find, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            $hits += [pscustomobject]@{
              Text = $joined; X = $x; Y = $y; W = ($right - $x); H = ($bottom - $y)
            }
            break
          }
        }
        if ($hits.Count -gt 0) { break }
      }
      if ($hits.Count -gt 0) { break }
    }
  }

  if ($hits.Count -eq 0) {
    Write-Output ("FAIL no word matching '{0}' (language {1}, {2} words)" -f $Find, $engine.RecognizerLanguage.LanguageTag, $allWords.Count)
    exit 1
  }
  if ($Index -lt 0 -or $Index -ge $hits.Count) {
    Write-Error ("-Index {0} is out of range: {1} word(s) matched '{2}'" -f $Index, $hits.Count, $Find)
    exit 3
  }
  $hit = $hits[$Index]
  $cx = $originX + $hit.X + $hit.W / 2
  $cy = $originY + $hit.Y + $hit.H / 2
  Write-Output ("OK   '{0}' at screen ({1},{2})  window-relative ({3},{4})  rect=({5},{6},{7},{8})  [{9} match(es)]" -f `
      $hit.Text, [int]$cx, [int]$cy, [int]($hit.X + $hit.W / 2), [int]($hit.Y + $hit.H / 2), `
      [int]$hit.X, [int]$hit.Y, [int]$hit.W, [int]$hit.H, $hits.Count)
  exit 0
}

Write-Output ("language: {0}   words: {1}" -f $engine.RecognizerLanguage.LanguageTag, $allWords.Count)
if ($Words) {
  foreach ($w in $allWords) {
    Write-Output ("  ({0},{1},{2},{3}) {4}" -f [int]$w.X, [int]$w.Y, [int]$w.W, [int]$w.H, $w.Text)
  }
}
Write-Output $result.Text
if ([string]::IsNullOrWhiteSpace($result.Text)) { exit 1 }
exit 0

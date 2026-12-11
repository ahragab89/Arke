# HoverPeek - unattended Windows test
#
# Run from the repo root:
#   powershell -ExecutionPolicy Bypass -File scripts\test-hoverpeek.ps1
#
# It generates its own sample files, starts the app, opens the sample folder in
# Explorer, hovers each sample with the real pointer, presses the arrow keys on
# the video, and screenshots every state into shots\. No external files needed.

param(
    [string]$Exe = "",
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

Add-Type @"
using System;
using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  // dx and dy are signed: the wiggle moves the pointer back by two pixels.
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
}
"@

$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
if ($Exe -eq "") { $Exe = Join-Path $root "dist\hoverpeek.exe" }
if ($OutDir -eq "") { $OutDir = Join-Path $root "shots" }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$samples = Join-Path $env:TEMP "hoverpeek-samples"
if (Test-Path $samples) { Remove-Item -Recurse -Force $samples }
New-Item -ItemType Directory -Force -Path $samples | Out-Null

# ---------- sample: image (24-bit BMP, written byte by byte) ----------
$iw = 1200; $ih = 800
$rowBytes = [int]([math]::Ceiling(($iw * 3) / 4.0) * 4)
$pixelBytes = $rowBytes * $ih
$fileSize = 54 + $pixelBytes
$fs = [System.IO.File]::Create((Join-Path $samples "sample-image.bmp"))
$bw = New-Object System.IO.BinaryWriter($fs)
$bw.Write([byte[]](0x42, 0x4D))
$bw.Write([int]$fileSize); $bw.Write([int]0); $bw.Write([int]54)
$bw.Write([int]40); $bw.Write([int]$iw); $bw.Write([int]$ih)
$bw.Write([int16]1); $bw.Write([int16]24); $bw.Write([int]0); $bw.Write([int]$pixelBytes)
$bw.Write([int]2835); $bw.Write([int]2835); $bw.Write([int]0); $bw.Write([int]0)
for ($y = 0; $y -lt $ih; $y++) {
    $row = New-Object byte[] $rowBytes
    for ($x = 0; $x -lt $iw; $x++) {
        $row[$x*3]     = [byte](255 - (($x * 255) / $iw))
        $row[$x*3 + 1] = [byte](255 - (($y * 255) / $ih))
        $row[$x*3 + 2] = [byte](128 + 100 * [math]::Sin($x / 40.0))
    }
    $bw.Write($row)
}
$bw.Close()

# ---------- sample: PDF (plain-text PDF, A4, three pages) ----------
function New-PdfPage {
    param([int]$PageNo, [string]$Body)
    $content = "BT /F1 48 Tf 72 760 Td (HoverPeek test page $PageNo) Tj ET`nBT /F1 20 Tf 72 700 Td ($Body) Tj ET"
    return $content
}
$objects = @()
$objects += "<< /Type /Catalog /Pages 2 0 R >>"
$objects += "<< /Type /Pages /Kids [3 0 R 5 0 R 7 0 R] /Count 3 >>"
for ($p = 0; $p -lt 3; $p++) {
    $pageObj = 3 + ($p * 2)
    $contentObj = $pageObj + 1
    $objects += "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 9 0 R >> >> /Contents $contentObj 0 R >>"
    $body = New-PdfPage -PageNo ($p + 1) -Body "A4 page, portrait, 595 x 842 points"
    $objects += "<< /Length $($body.Length) >>`nstream`n$body`nendstream"
}
$objects += "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"

$sb = New-Object System.Text.StringBuilder
[void]$sb.Append("%PDF-1.4`n")
$offsets = @()
for ($i = 0; $i -lt $objects.Count; $i++) {
    $offsets += $sb.Length
    [void]$sb.Append("$($i + 1) 0 obj`n$($objects[$i])`nendobj`n")
}
$xref = $sb.Length
[void]$sb.Append("xref`n0 $($objects.Count + 1)`n0000000000 65535 f `n")
foreach ($o in $offsets) { [void]$sb.Append(("{0:D10} 00000 n `n" -f $o)) }
[void]$sb.Append("trailer`n<< /Size $($objects.Count + 1) /Root 1 0 R >>`nstartxref`n$xref`n%%EOF`n")
[System.IO.File]::WriteAllText((Join-Path $samples "sample-document.pdf"), $sb.ToString(), [System.Text.Encoding]::ASCII)

# ---------- sample: video (ffmpeg if present, else a tiny one from Windows) ----------
$video = Join-Path $samples "sample-video.mp4"
$ffmpeg = (Get-Command ffmpeg -ErrorAction SilentlyContinue)
if ($ffmpeg) {
    # Through Start-Process: ffmpeg writes its banner on stderr, and with $ErrorActionPreference
    # 'Stop' a native command's stderr is an error, which ended the run before any shot was taken.
    Start-Process -FilePath $ffmpeg.Source -Wait -NoNewWindow -PassThru `
      -RedirectStandardError (Join-Path $env:TEMP 'hoverpeek-ffmpeg.err') `
      -ArgumentList @('-y', '-f', 'lavfi', '-i', 'testsrc=size=1280x720:rate=30:duration=12',
        '-pix_fmt', 'yuv420p', '-c:v', 'libx264', '-preset', 'veryfast', $video) | Out-Null
} else {
    # No ffmpeg: use the Media Foundation sample encoder through the app itself
    # is not possible, so leave a note; the runner should install ffmpeg.
    Write-Warning "ffmpeg not found: no video sample generated (install ffmpeg, or drop an mp4 in $samples)"
}

# ---------- screenshots ----------
function Shot {
    param([string]$Name)
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.X, $b.Y, 0, 0, $bmp.Size)
    $path = Join-Path $OutDir "$Name.png"
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    Write-Host "shot: $path"
}

function Hover-FirstItem {
    # Move the pointer over the first tile of the Explorer listing and wiggle it,
    # which is what a person does when they hover a file.
    param([int]$X, [int]$Y)
    [W]::SetCursorPos($X, $Y) | Out-Null
    Start-Sleep -Milliseconds 120
    [W]::mouse_event(0x0001, 2, 2, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 60
    [W]::mouse_event(0x0001, -2, -2, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 900
}

function Press {
    param([byte]$Vk, [bool]$Ctrl = $false)
    if ($Ctrl) { [W]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 30 }
    [W]::keybd_event($Vk, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 40
    [W]::keybd_event($Vk, 0, 2, [UIntPtr]::Zero)
    if ($Ctrl) { [W]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero) }
    Start-Sleep -Milliseconds 250
}

# ---------- run ----------
$report = Join-Path $OutDir "report.txt"
$lines = @()
$lines += "HoverPeek test run $(Get-Date -Format o)"
if (Test-Path $Exe) {
    $lines += "exe: $Exe"
    $lines += "exe size: $((Get-Item $Exe).Length) bytes"
} else {
    $lines += "EXE MISSING: $Exe"
}
$lines += "samples: $samples"

$outFile = Join-Path $root "dist\app-out.txt"
$errFile = Join-Path $root "dist\app-err.txt"
$app = Start-Process -FilePath $Exe -PassThru -RedirectStandardOutput $outFile -RedirectStandardError $errFile
Start-Sleep -Seconds 3
$lines += "process running: $(-not $app.HasExited)"

# open the sample folder in Explorer and put it in a known place
Start-Process explorer.exe $samples
Start-Sleep -Seconds 3

# bring Explorer forward
$shell = New-Object -ComObject Shell.Application
$window = $shell.Windows() | Where-Object { $_.LocationURL -like "*hoverpeek-samples*" } | Select-Object -First 1
if ($window) {
    [W]::SetForegroundWindow([IntPtr]$window.HWND) | Out-Null
    Start-Sleep -Milliseconds 500
    # size the window so tiles are predictable
    $hwnd = [IntPtr]$window.HWND
    [W]::ShowWindow($hwnd, 9) | Out-Null
    Start-Sleep -Milliseconds 500
}

# hover the first tile (top-left of the listing, below the ribbon)
Add-Type @"
using System;
using System.Runtime.InteropServices;
public struct RECT { public int Left, Top, Right, Bottom; }
public class W2 { [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r); }
"@
$r = New-Object RECT
[void][W2]::GetWindowRect([IntPtr]$window.HWND, [ref]$r)

# The pointer has to land on a tile, not on the navigation pane: a fixed offset from the window's
# edge put it 27 pixels left of the items view, where there is no file under it and no preview can
# be raised. The tile's own box, from the accessibility tree, is where a person would put it.
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$rootEl = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$window.HWND)
$itemCond = New-Object System.Windows.Automation.PropertyCondition(
  [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
  [System.Windows.Automation.ControlType]::ListItem)
$tiles = @()
foreach ($tile in $rootEl.FindAll([System.Windows.Automation.TreeScope]::Descendants, $itemCond)) {
  $tiles += @{ name = $tile.Current.Name; box = $tile.Current.BoundingRectangle }
  $lines += "tile: $($tile.Current.Name) at $([int]$tile.Current.BoundingRectangle.X),$([int]$tile.Current.BoundingRectangle.Y) $([int]$tile.Current.BoundingRectangle.Width)x$([int]$tile.Current.BoundingRectangle.Height)"
}
if ($tiles.Count -eq 0) { throw 'no file tile in the Explorer window' }
function TilePoint([string] $name) {
  $hit = $tiles | Where-Object { $_.name -like "*$name*" } | Select-Object -First 1
  if (-not $hit) { $hit = $tiles[0] }
  return @{ x = [int]($hit.box.X + $hit.box.Width / 2); y = [int]($hit.box.Y + $hit.box.Height / 2) }
}
$first = TilePoint 'sample-image'
$x = $first.x
$y = $first.y
$lines += "hovering the image tile at $x,$y"

Hover-FirstItem -X $x -Y $y
Shot "01-image-preview"

# pointer resting on the preview: move onto it and hold
[W]::SetCursorPos($x + 120, $y + 120) | Out-Null
Start-Sleep -Milliseconds 1200
Shot "02-pointer-resting-on-preview"

# back to the listing, hover the PDF tile
$pdfTile = TilePoint 'sample-document'
[W]::SetCursorPos($pdfTile.x, $pdfTile.y) | Out-Null
Start-Sleep -Milliseconds 900
Shot "03-pdf-page"

# page down with the right arrow
Press -Vk 0x27
Shot "04-pdf-second-page"

# hover the video tile
$videoTile = TilePoint 'sample-video'
[W]::SetCursorPos($videoTile.x, $videoTile.y) | Out-Null
Start-Sleep -Milliseconds 1500
Shot "05-video-first-frame"

# two arrow presses: seek forward, twice
Press -Vk 0x27
Press -Vk 0x27
Shot "06-video-after-two-seeks"

# ctrl+arrow: the longer step
Press -Vk 0x27 -Ctrl $true
Shot "07-video-ctrl-seek"

# move the pointer across the preview: it must not vanish
[W]::SetCursorPos($videoTile.x + 80, $videoTile.y + 90) | Out-Null
Start-Sleep -Milliseconds 700
Shot "08-pointer-moved-across-preview"

# leave everything alone: the preview should disappear
[W]::SetCursorPos(20, 20) | Out-Null
Start-Sleep -Milliseconds 1500
Shot "09-after-pointer-left"

$lines += ""
$lines += "app log:"
$log = Join-Path $env:LOCALAPPDATA "HoverPeek\hoverpeek.log"
if (Test-Path $log) { $lines += Get-Content $log } else { $lines += "(no log written)" }
if ($app.HasExited) { $lines += "exit code: $($app.ExitCode)" }
$lines += "stderr:"
if (Test-Path $errFile) { $lines += Get-Content $errFile } else { $lines += "(none)" }
$lines += "stdout:"
if (Test-Path $outFile) { $lines += Get-Content $outFile } else { $lines += "(none)" }
$lines | Set-Content -Path $report
Write-Host "report: $report"

if (-not $app.HasExited) { Stop-Process -Id $app.Id -Force }

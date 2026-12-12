# Photographs of our own document window.
#
# The window is opened through `RHP_SHOTS_VIEWER` — the app's own switch for exactly this, which
# opens the viewer over one document and nothing else — and then photographed with `PrintWindow`,
# which asks the window to paint itself into a bitmap rather than copying pixels off a desktop the
# runner may not be showing.
#
# What it photographs: the same document as one page and as two facing pages, right to left on both,
# which is the reading a user gets by default. The page numbers are drawn as that many black squares,
# so a photograph says which page is where without needing a font.
#
# Usage: shots-our-viewer.ps1 -Exe <path to rust-hover-preview.exe> -Out <folder>
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Out
)

$ErrorActionPreference = 'Stop'

New-Item -ItemType Directory -Force -Path $Out | Out-Null

# A three page document, each page carrying as many black squares as its number. Written by hand
# rather than with a library because a PDF is four objects and a stream, and a fixture that needs a
# toolchain is a fixture that goes missing.
function Write-ThreePagePdf([string]$path) {
    $objects = New-Object System.Collections.Generic.List[string]
    $objects.Add('1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj')
    $objects.Add('2 0 obj<</Type/Pages/Kids[3 0 R 5 0 R 7 0 R]/Count 3>>endobj')
    $pages = @()
    for ($page = 1; $page -le 3; $page++) {
        $content = ''
        for ($square = 0; $square -lt $page; $square++) {
            $x = 60 + (($square % 3) * 170)
            $y = 500 - ([math]::Floor($square / 3) * 170)
            $content += "$x $y 140 140 re f`n"
        }
        $content = "0 0 0 rg`n" + $content
        $pageObj = 3 + (($page - 1) * 2)
        $streamObj = $pageObj + 1
        $objects.Add("$pageObj 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents $streamObj 0 R>>endobj")
        $objects.Add("$streamObj 0 obj<</Length $($content.Length)>>stream`n$content" + "endstream`nendobj")
    }
    $pdf = "%PDF-1.4`n" + (($objects -join "`n") + "`n") + "trailer<</Root 1 0 R>>`n%%EOF`n"
    [System.IO.File]::WriteAllText($path, $pdf)
}

# The window's class, as `engines::pdfium_viewer` registers it.
Add-Type -Namespace RhpShots -Name Native -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern IntPtr FindWindowW(string lpClassName, string lpWindowName);
[DllImport("user32.dll")]
public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdcBlt, uint nFlags);
[DllImport("user32.dll")]
public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
[DllImport("user32.dll")]
public static extern bool GetClientRect(IntPtr hWnd, out RECT lpRect);
[DllImport("user32.dll")]
public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
[DllImport("user32.dll")]
public static extern bool InvalidateRect(IntPtr hWnd, IntPtr lpRect, bool bErase);
[StructLayout(LayoutKind.Sequential)]
public struct POINT { public int X; public int Y; }
[StructLayout(LayoutKind.Sequential)]
public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
'@

function Save-TheWindow([string]$name, $process) {
    $hwnd = [IntPtr]::Zero
    for ($try = 0; $try -lt 40 -and $hwnd -eq [IntPtr]::Zero; $try++) {
        Start-Sleep -Milliseconds 250
        $hwnd = [RhpShots.Native]::FindWindowW('RustHoverPreviewPdfiumViewer', $null)
        if ($hwnd -eq [IntPtr]::Zero) {
            # A window that never comes is either a process that has gone or one that never made
            # one: the two are told apart here, because the second is a bug and the first is a
            # build that cannot find its dll.
            $process.Refresh()
            if ($process.HasExited) {
                Write-Host "the process exited with $($process.ExitCode) before a window appeared"
                foreach ($log in @("$Out\$name.out", "$Out\$name.err")) {
                    if (Test-Path $log) { Write-Host "--- $log"; Get-Content $log | Select-Object -Last 40 }
                }
                throw "the viewer process exited for $name"
            }
        }
    }
    if ($hwnd -eq [IntPtr]::Zero) {
        # The class lookup can come up empty on a window that is there — it is asked for by name
        # against a window that may still be in its first message — so the process's own main
        # window is taken instead, and which of the two answered is said out loud rather than
        # assumed.
        $process.Refresh()
        if ($process.MainWindowHandle -ne [IntPtr]::Zero) {
            Write-Host "no window of our class by name; the process's main window is $($process.MainWindowHandle), and that is what is photographed"
            $hwnd = $process.MainWindowHandle
        }
    }
    if ($hwnd -eq [IntPtr]::Zero) {
        throw "the viewer window never appeared for $name"
    }
    # A moment for the first paint: the pages are rasterised on the window's own thread, and a
    # photograph taken before that is a photograph of a dark sheet.
    Start-Sleep -Seconds 3
    # The client area is what the window paints, so it is what is photographed: the window rect of
    # a popup can be a few pixels wider than the strip it has drawn, and a picture of that is a
    # picture with a black edge in it.
    # The window is asked to change size by one pixel and back, which is a resize and so a full
    # repaint: a window whose first paint ran before it had its size keeps whatever it drew then,
    # and a picture of that is a picture of a half-drawn window.
    $window = New-Object RhpShots.Native+RECT
    [void][RhpShots.Native]::GetWindowRect($hwnd, [ref]$window)
    $wide = $window.Right - $window.Left
    $tall = $window.Bottom - $window.Top
    $flags = 0x0002 -bor 0x0004 -bor 0x0010
    [void][RhpShots.Native]::SetWindowPos($hwnd, [IntPtr]::Zero, 0, 0, $wide - 1, $tall, $flags)
    Start-Sleep -Milliseconds 400
    [void][RhpShots.Native]::SetWindowPos($hwnd, [IntPtr]::Zero, 0, 0, $wide, $tall, $flags)
    [void][RhpShots.Native]::InvalidateRect($hwnd, [IntPtr]::Zero, $true)
    Start-Sleep -Seconds 1
    $client = New-Object RhpShots.Native+RECT
    [void][RhpShots.Native]::GetClientRect($hwnd, [ref]$client)
    Write-Host "window $wide x $tall, client $($client.Right - $client.Left) x $($client.Bottom - $client.Top)"
    $rect = New-Object RhpShots.Native+RECT
    [void][RhpShots.Native]::GetClientRect($hwnd, [ref]$rect)
    $width = $rect.Right - $rect.Left
    $height = $rect.Bottom - $rect.Top
    $bitmap = New-Object System.Drawing.Bitmap $width, $height
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $hdc = $graphics.GetHdc()
    # 2 is PW_RENDERFULLCONTENT: ask the window to paint itself whole, which is the only way a
    # window is photographed on a session nobody is looking at.
    [void][RhpShots.Native]::PrintWindow($hwnd, $hdc, 2)
    $graphics.ReleaseHdc($hdc)
    $graphics.Dispose()
    $target = Join-Path $Out "$name.png"
    $bitmap.Save($target, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    Write-Host "wrote $target ($width x $height)"
}

$pdf = Join-Path $Out 'three-pages.pdf'
Write-ThreePagePdf $pdf

# One page, right to left, which is what a user gets first.
$env:RHP_SHOTS_VIEWER = $pdf
$env:RHP_SHOTS_TWO = $null
$one = Start-Process -FilePath $Exe -PassThru -RedirectStandardOutput "$Out\one.out" -RedirectStandardError "$Out\one.err"
try {
    Save-TheWindow 'our-viewer-one-page-rtl' $one
} finally {
    if (-not $one.HasExited) { $one.Kill() }
    $one.WaitForExit()
}

# Two facing pages: page one stands on the right, and the pair is the reading.
$env:RHP_SHOTS_VIEWER = $pdf
$env:RHP_SHOTS_TWO = '1'
$two = Start-Process -FilePath $Exe -PassThru -RedirectStandardOutput "$Out\two.out" -RedirectStandardError "$Out\two.err"
try {
    Save-TheWindow 'our-viewer-two-page-rtl' $two
} finally {
    if (-not $two.HasExited) { $two.Kill() }
    $two.WaitForExit()
}

Get-ChildItem $Out | Select-Object Name, Length

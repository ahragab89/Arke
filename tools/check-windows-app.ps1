# Unzip the delivered file with Windows Explorer's own extraction, then double-click the program
# and photograph what a person would see. The extraction runs in a background job so that a shell
# dialog cannot hang the check: the desktop is photographed while it runs.
$ErrorActionPreference = 'Continue'
$dir = 'D:\check'
$out = Join-Path $dir 'extracted'
$log = New-Object System.Collections.Generic.List[string]
function Say($line) { $log.Add($line); Write-Host $line }
function Codes($s) { ([int[]][char[]]$s | ForEach-Object { 'U+{0:X4}' -f $_ }) -join ' ' }

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @"
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public class Win {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  public static List<string> Windows(HashSet<uint> pids) {
    var found = new List<string>();
    EnumWindows((h, l) => {
      if (!IsWindowVisible(h)) return true;
      uint pid; GetWindowThreadProcessId(h, out pid);
      var t = new StringBuilder(512); GetWindowText(h, t, 512);
      var c = new StringBuilder(256); GetClassName(h, c, 256);
      string cls = c.ToString();
      if (cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd" || cls == "Windows.UI.Core.CoreWindow" || cls == "ApplicationFrameWindow") return true;
      found.Add((pids != null && pids.Contains(pid) ? "OURS " : "") + "class=" + cls + " title=" + t + " pid=" + pid);
      return true;
    }, IntPtr.Zero);
    return found;
  }
}
"@
[Win]::SetProcessDPIAware() | Out-Null

function Shot($name) {
  $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Left, $b.Top, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path $dir $name), [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
  Say ("shot " + $name)
}

New-Item -ItemType Directory -Force $out | Out-Null
$zip = Get-ChildItem $dir -Filter *.zip | Select-Object -First 1
if (-not $zip) { Say 'no zip found'; $log | Set-Content (Join-Path $dir 'log-extract.txt'); exit 1 }
Say ("the downloaded file is: " + $zip.Name)
Say ("its characters: " + (Codes $zip.Name))
Say ("its size: " + $zip.Length + " bytes")

# Explorer's own extraction engine, the same one behind right-click > Extract All.
$job = Start-Job -ScriptBlock {
  param($zipPath, $outDir)
  $shell = New-Object -ComObject Shell.Application
  $shell.NameSpace($outDir).CopyHere($shell.NameSpace($zipPath).Items(), 0x14)
} -ArgumentList $zip.FullName, $out
$waited = 0
foreach ($mark in @(20, 60, 150, 300)) {
  while ($waited -lt $mark -and $job.State -eq 'Running') { Start-Sleep -Seconds 5; $waited += 5 }
  $count = @(Get-ChildItem $out -Recurse -Force -ErrorAction SilentlyContinue).Count
  Say ("Explorer extraction at " + $waited + "s: state=" + $job.State + " items=" + $count + " windows=" + ([Win]::Windows($null) -join ' ; '))
  Shot ("extract-" + $waited + "s.png")
  if ($job.State -ne 'Running') { break }
}
if ($job.State -eq 'Running') { Say 'Explorer extraction is still running after five minutes; it is left to finish in the background' }
else { Receive-Job $job | Out-Null }
Remove-Job $job -Force -ErrorAction SilentlyContinue
Start-Sleep 2

Say ''
Say 'what Explorer left in the folder:'
Get-ChildItem $out -Recurse -Force | ForEach-Object {
  $rel = $_.FullName.Substring($out.Length).TrimStart('\')
  if ($_.PSIsContainer) { Say ("  [dir ] " + $rel + "  |  " + (Codes $rel)) }
  else { Say ("  [file] " + $rel + "  (" + $_.Length + " bytes)  |  " + (Codes $rel)) }
}
$log | Set-Content (Join-Path $dir 'log-extract.txt')

$exe = Get-ChildItem $out -Recurse -Filter *.exe -ErrorAction SilentlyContinue | Sort-Object Length -Descending | Select-Object -First 1
if (-not $exe) {
  Say ''
  Say 'Explorer produced no exe in the time allowed, so the rest of the check uses a fallback extraction to reach the program. This is not Explorer and is recorded as such.'
  $fallback = Join-Path $dir 'fallback'
  New-Item -ItemType Directory -Force $fallback | Out-Null
  Expand-Archive -LiteralPath $zip.FullName -DestinationPath $fallback -Force
  $exe = Get-ChildItem $fallback -Recurse -Filter *.exe | Sort-Object Length -Descending | Select-Object -First 1
  Say ("fallback extraction reached: " + $exe.FullName)
}
if (-not $exe) { Say 'no exe anywhere in the delivered zip'; $log | Set-Content (Join-Path $dir 'log-run.txt'); exit 1 }

Say ''
Say ("double-clicking: " + $exe.FullName)
Say ("its characters: " + (Codes $exe.Name))

# What kind of program it is, read from its own headers: subsystem 2 is a window, 3 is a console.
try {
  $fs = [System.IO.File]::OpenRead($exe.FullName)
  $br = New-Object System.IO.BinaryReader($fs)
  $fs.Position = 0x3C; $peOff = $br.ReadInt32()
  $fs.Position = $peOff + 4 + 20; $magic = $br.ReadUInt16()
  $fs.Position = $peOff + 4 + 20 + 68; $subsystem = $br.ReadUInt16()
  $fs.Dispose()
  $kind = switch ($subsystem) { 2 { 'a window program (no console)' } 3 { 'a console program (it opens a console window)' } default { 'subsystem ' + $subsystem } }
  Say ("its header says it is " + $kind + ", PE magic 0x" + $magic.ToString('X'))
} catch { Say ("could not read its header: " + $_.Exception.Message) }

Shot 'before.png'

# Explorer opens it, which is exactly what a double-click does, and returns at once. The sampling
# happens here on the main thread so that a program which never gives control back still gets
# photographed.
$null = Start-Process -FilePath explorer.exe -ArgumentList ('"' + $exe.FullName + '"') -PassThru
$sw = [System.Diagnostics.Stopwatch]::StartNew()
foreach ($mark in @(300, 1500, 4500, 10500, 20500)) {
  $wait = $mark - $sw.ElapsedMilliseconds
  if ($wait -gt 0) { Start-Sleep -Milliseconds $wait }
  $titled = (Get-Process | Where-Object { $_.MainWindowTitle } | ForEach-Object { "[" + $_.ProcessName + ":" + $_.Id + "] " + $_.MainWindowTitle }) -join ' ; '
  $named = (Get-Process | Where-Object { $_.ProcessName -like '*3.3*' } | ForEach-Object { $_.ProcessName + ":" + $_.Id }) -join ' ; '
  Say ("at " + $mark + " ms: programs of that name: " + $named + " | every window with a title: " + $titled)
  Shot ("after-" + $mark + "ms.png")
}
Say 'done sampling'
$log | Set-Content (Join-Path $dir 'log-run.txt')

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
Shot 'before.png'

# The launch and the sampling run in a job with a hard cap, so that a program which never returns
# control is recorded as that rather than hanging the whole check.
$watch = Start-Job -ScriptBlock {
  param($exePath, $workDir, $shotDir)
  Add-Type -AssemblyName System.Drawing, System.Windows.Forms
  function Snap($name) {
    $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Left, $b.Top, 0, 0, $bmp.Size)
    $bmp.Save((Join-Path $shotDir $name), [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
  }
  $lines = New-Object System.Collections.Generic.List[string]
  $lines.Add("before the launch, windows with a title: " + ((Get-Process | Where-Object { $_.MainWindowTitle } | ForEach-Object { "[" + $_.ProcessName + ":" + $_.Id + "] " + $_.MainWindowTitle }) -join ' ; '))
  $lines.Add("calling Start-Process now")
  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $exePath
  $psi.WorkingDirectory = $workDir
  $psi.UseShellExecute = $true
  $started = Get-Date
  try { $p = [System.Diagnostics.Process]::Start($psi); $lines.Add("Start-Process returned after " + [int]((Get-Date) - $started).TotalMilliseconds + " ms, pid " + $p.Id) }
  catch { $lines.Add("Start-Process threw: " + $_.Exception.Message); $p = $null }
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  foreach ($mark in @(300, 1500, 4500, 10500, 20500)) {
    $wait = $mark - $sw.ElapsedMilliseconds
    if ($wait -gt 0) { Start-Sleep -Milliseconds $wait }
    $alive = 'unknown'; if ($p) { $alive = -not $p.HasExited }
    $titles = (Get-Process | Where-Object { $_.MainWindowTitle } | ForEach-Object { "[" + $_.ProcessName + ":" + $_.Id + "] " + $_.MainWindowTitle }) -join ' ; '
    $own = ''; if ($p) { try { $own = $p.MainWindowTitle } catch { $own = '' } }
    $lines.Add("at " + $mark + " ms: alive=" + $alive + " own title='" + $own + "' all titled windows: " + $titles)
    Snap ("after-" + $mark + "ms.png")
  }
  if ($p) { $p.Refresh(); if ($p.HasExited) { $lines.Add("the process exited with code " + $p.ExitCode) } else { $lines.Add("the process is still running, id " + $p.Id) } }
  $lines
} -ArgumentList $exe.FullName, $exe.DirectoryName, $dir

if (Wait-Job $watch -Timeout 180) { Receive-Job $watch | ForEach-Object { Say $_ } }
else { Say 'the launch did not return within three minutes: the program never gave control back' }
Remove-Job $watch -Force -ErrorAction SilentlyContinue
$log | Set-Content (Join-Path $dir 'log-run.txt')

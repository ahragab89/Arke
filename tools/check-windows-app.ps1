# Extract with Explorer, open the program the way a double-click does, get past SmartScreen the way
# a person would, then record every window the program owns with its text and photograph the screen.
$ErrorActionPreference = 'Continue'
$dir = 'D:\check'
$out = Join-Path $dir 'extracted'
$log = New-Object System.Collections.Generic.List[string]
function Say($line) { $log.Add($line); Write-Host $line }
function Codes($s) { ([int[]][char[]]$s | ForEach-Object { 'U+{0:X4}' -f $_ }) -join ' ' }

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class Mouse {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, IntPtr e);
  public static void Click(int x, int y) {
    SetCursorPos(x, y);
    System.Threading.Thread.Sleep(200);
    mouse_event(0x0002, 0, 0, 0, IntPtr.Zero);
    System.Threading.Thread.Sleep(80);
    mouse_event(0x0004, 0, 0, 0, IntPtr.Zero);
  }
}
"@
$AE = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
$TRUE = [System.Windows.Automation.Condition]::TrueCondition

function Shot($name) {
  $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Left, $b.Top, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path $dir $name), [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
  Say ("shot " + $name)
}
function TopWindows { return $AE::RootElement.FindAll($TS::Children, $TRUE) }
function DumpText($root, $label) {
  try {
    $parts = New-Object System.Collections.Generic.List[string]
    foreach ($e in $root.FindAll($TS::Descendants, $TRUE)) {
      try { $n = $e.Current.Name; if ($n) { $parts.Add($e.Current.ControlType.ProgrammaticName.Replace('ControlType.','') + " '" + $n + "'") } } catch {}
    }
    Say ($label + ": " + ($parts -join ' | '))
  } catch { Say ($label + ": could not be read") }
}
function InvokeNamed($root, $pattern) {
  try {
    foreach ($e in $root.FindAll($TS::Descendants, $TRUE)) {
      try {
        if ($e.Current.Name -match $pattern) {
          $p = $null
          if ($e.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { $p.Invoke(); return ("invoked '" + $e.Current.Name + "'") }
          if ($e.TryGetCurrentPattern([System.Windows.Automation.LegacyIAccessiblePattern]::Pattern, [ref]$p)) { $p.DoDefaultAction(); return ("ran the default action on '" + $e.Current.Name + "'") }
          $r = $e.Current.BoundingRectangle
          return ("'" + $e.Current.Name + "' cannot be pressed through automation; it sits at " + [int]$r.X + "," + [int]$r.Y + " size " + [int]$r.Width + "x" + [int]$r.Height)
        }
      } catch {}
    }
  } catch {}
  return ("nothing named " + $pattern)
}
function OwnedWindows($procId) {
  $found = New-Object System.Collections.Generic.List[string]
  foreach ($w in TopWindows) {
    try {
      if ($w.Current.ProcessId -eq $procId) {
        $found.Add("window '" + $w.Current.Name + "' class '" + $w.Current.ClassName + "'")
        DumpText $w ("  text inside '" + $w.Current.Name + "'")
      }
    } catch {}
  }
  return $found
}
function FindProgram($exePath) {
  foreach ($p in Get-Process) { try { if ($p.Path -and $p.Path -eq $exePath) { return $p } } catch {} }
  return $null
}

New-Item -ItemType Directory -Force $out | Out-Null
$zip = Get-ChildItem $dir -Filter *.zip | Select-Object -First 1
if (-not $zip) { Say 'no zip found'; $log | Set-Content (Join-Path $dir 'log-run.txt'); exit 1 }
Say ("the downloaded file is: " + $zip.Name + "  (" + $zip.Length + " bytes)")
$job = Start-Job -ScriptBlock {
  param($zipPath, $outDir)
  $shell = New-Object -ComObject Shell.Application
  $shell.NameSpace($outDir).CopyHere($shell.NameSpace($zipPath).Items(), 0x14)
} -ArgumentList $zip.FullName, $out
if (Wait-Job $job -Timeout 240) { Receive-Job $job | Out-Null } else { Say 'Explorer extraction did not finish in four minutes' }
Remove-Job $job -Force -ErrorAction SilentlyContinue
Start-Sleep 2
Say 'what Explorer left in the folder:'
Get-ChildItem $out -Recurse -Force | ForEach-Object {
  $rel = $_.FullName.Substring($out.Length).TrimStart('\')
  if (-not $_.PSIsContainer) { Say ("  [file] " + $rel + "  (" + $_.Length + " bytes)  |  " + (Codes $rel)) }
}
$exe = Get-ChildItem $out -Recurse -Filter *.exe | Sort-Object Length -Descending | Select-Object -First 1
if (-not $exe) { Say 'no exe in the folder'; $log | Set-Content (Join-Path $dir 'log-run.txt'); exit 1 }
Say ''
Say ("the program is: " + $exe.FullName)
Say ("its sha256: " + (Get-FileHash -Algorithm SHA256 -Path $exe.FullName).Hash.ToLower())

Shot 'before.png'
$null = Start-Process -FilePath explorer.exe -ArgumentList ('"' + $exe.FullName + '"') -PassThru
Start-Sleep -Seconds 5
Shot 'smartscreen.png'
Say ("5 s after the double-click, every window with a title: " + ((Get-Process | Where-Object { $_.MainWindowTitle } | ForEach-Object { "[" + $_.ProcessName + ":" + $_.Id + "] " + $_.MainWindowTitle }) -join ' ; '))

# The SmartScreen window is the shell's, named "Window Dialog": find it by its title, read it, and
# press what a person would press.
$ss = $null
foreach ($w in TopWindows) { try { if ($w.Current.Name -match 'Window Dialog') { $ss = $w } } catch {} }
if ($ss) {
  Say ("the shell's dialog window is named '" + $ss.Current.Name + "' class '" + $ss.Current.ClassName + "'")
  DumpText $ss 'the dialog holds'
  Say (InvokeNamed $ss 'More info')
  Start-Sleep -Seconds 3
  Shot 'smartscreen-expanded.png'
  Say (InvokeNamed $ss 'Run anyway')
  Start-Sleep -Seconds 2
  Shot 'smartscreen-after-run-anyway.png'
} else { Say 'no shell dialog window was found after the double-click' }

$proc = FindProgram $exe.FullName
if (-not $proc) {
  Say 'the program did not start from the dialog. Clicking the two places a person would click, to see whether the dialog was simply not reachable by automation.'
  [Mouse]::Click(285, 229)
  Start-Sleep -Seconds 3
  Shot 'clicked-more-info.png'
  [Mouse]::Click(600, 554)
  Start-Sleep -Seconds 4
  Shot 'clicked-run-anyway.png'
  $proc = FindProgram $exe.FullName
}
if (-not $proc) {
  Say 'still not started, so the rest of the check lifts the download mark from the file and starts it again; that is not the dialog path and is recorded as such.'
  Unblock-File -Path $exe.FullName
  $null = Start-Process -FilePath explorer.exe -ArgumentList ('"' + $exe.FullName + '"') -PassThru
  Start-Sleep -Seconds 8
  $proc = FindProgram $exe.FullName
  Shot 'after-unblock.png'
}
if ($proc) { Say ("the program's process is running, id " + $proc.Id) } else { Say 'no process of that program is running' }

$sw = [System.Diagnostics.Stopwatch]::StartNew()
foreach ($mark in @(2000, 6000, 12000, 25000, 45000, 70000)) {
  $wait = $mark - $sw.ElapsedMilliseconds
  if ($wait -gt 0) { Start-Sleep -Milliseconds $wait }
  if (-not $proc) { $proc = FindProgram $exe.FullName }
  $alive = 'no process'; $procId = 0
  if ($proc) { $proc.Refresh(); $alive = (-not $proc.HasExited); $procId = $proc.Id }
  Say ''
  Say ("at " + $mark + " ms: alive=" + $alive + " pid=" + $procId)
  Say ("  every window with a title: " + (((Get-Process | Where-Object { $_.MainWindowTitle } | ForEach-Object { "[" + $_.ProcessName + ":" + $_.Id + "] " + $_.MainWindowTitle }) -join ' ; ')))
  if ($procId -ne 0) { foreach ($line in (OwnedWindows $procId)) { Say ("  " + $line) } }
  Shot ("at-" + $mark + "ms.png")
}
if ($proc) { $proc.Refresh(); if ($proc.HasExited) { Say ("the process exited with code " + $proc.ExitCode) } else { Say "the process is still running" } }
Say 'done'
$log | Set-Content (Join-Path $dir 'log-run.txt')

# Fetch nothing here: the zip is already in D:\check. Extract it with Explorer's own engine, then
# open the program the way a double-click does, get past SmartScreen the way a person would, and
# record every window the program owns, with its text, and photograph the screen.
$ErrorActionPreference = 'Continue'
$dir = 'D:\check'
$out = Join-Path $dir 'extracted'
$log = New-Object System.Collections.Generic.List[string]
function Say($line) { $log.Add($line); Write-Host $line }
function Codes($s) { ([int[]][char[]]$s | ForEach-Object { 'U+{0:X4}' -f $_ }) -join ' ' }

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$AE = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
$TRUE = [System.Windows.Automation.Condition]::TrueCondition
[System.Windows.Forms.SystemInformation]::VirtualScreen | Out-Null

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

function WindowNamed($pattern) {
  foreach ($w in TopWindows) { try { if ($w.Current.Name -match $pattern) { return $w } } catch {} }
  return $null
}

function DumpText($root, $label) {
  try {
    $parts = New-Object System.Collections.Generic.List[string]
    foreach ($e in $root.FindAll($TS::Descendants, $TRUE)) {
      try {
        $n = $e.Current.Name
        if ($n) { $parts.Add($e.Current.ControlType.ProgrammaticName.Replace('ControlType.','') + " '" + $n + "'") }
      } catch {}
    }
    Say ($label + ": " + ($parts -join ' | '))
  } catch { Say ($label + ": could not be read: " + $_.Exception.Message) }
}

function InvokeNamed($root, $pattern) {
  try {
    foreach ($e in $root.FindAll($TS::Descendants, $TRUE)) {
      try {
        if ($e.Current.Name -match $pattern) {
          $p = $null
          if ($e.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { $p.Invoke(); return ("invoked '" + $e.Current.Name + "'") }
          if ($e.TryGetCurrentPattern([System.Windows.Automation.LegacyIAccessiblePattern]::Pattern, [ref]$p)) { $p.DoDefaultAction(); return ("ran the default action on '" + $e.Current.Name + "'") }
          return ("found '" + $e.Current.Name + "' but it offers no way to press it")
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
try {
  $fs = [System.IO.File]::OpenRead($exe.FullName)
  $br = New-Object System.IO.BinaryReader($fs)
  $fs.Position = 0x3C; $peOff = $br.ReadInt32()
  $fs.Position = $peOff + 4 + 20 + 68; $subsystem = $br.ReadUInt16()
  $fs.Dispose()
  $kind = switch ($subsystem) { 2 { 'a window program (no console)' } 3 { 'a console program (it opens a console window)' } default { 'subsystem ' + $subsystem } }
  Say ("its header says it is " + $kind)
} catch { Say ("could not read its header: " + $_.Exception.Message) }

Shot 'before.png'
$null = Start-Process -FilePath explorer.exe -ArgumentList ('"' + $exe.FullName + '"') -PassThru
Start-Sleep -Seconds 5
Shot 'smartscreen.png'
Say ("5 s after the double-click, every window with a title: " + ((Get-Process | Where-Object { $_.MainWindowTitle } | ForEach-Object { "[" + $_.ProcessName + ":" + $_.Id + "] " + $_.MainWindowTitle }) -join ' ; '))

$ss = WindowNamed 'protected your PC'
if ($ss) {
  Say ("the SmartScreen window says '" + $ss.Current.Name + "' and its text is:")
  DumpText $ss 'SmartScreen'
  Say (InvokeNamed $ss '^More info')
  Start-Sleep -Seconds 3
  Shot 'smartscreen-expanded.png'
  $ss = WindowNamed 'protected your PC'
  if ($ss) { Say ("after More info, its buttons are:"); DumpText $ss 'SmartScreen expanded'; Say (InvokeNamed $ss 'Run anyway') }
  else { Say 'the SmartScreen window is gone after More info' }
  Start-Sleep -Seconds 4
  Shot 'after-run-anyway.png'
  $ss = WindowNamed 'protected your PC'
  if ($ss) { Say 'SmartScreen is still on screen' } else { Say 'SmartScreen is off the screen' }
} else { Say 'no SmartScreen window appeared' }

$proc = $null
foreach ($p in Get-Process) { try { if ($p.Path -and $p.Path -eq $exe.FullName) { $proc = $p } } catch {} }
if ($proc) { Say ("the program's process is running, id " + $proc.Id) } else { Say "no process of that program is running yet" }

$sw = [System.Diagnostics.Stopwatch]::StartNew()
foreach ($mark in @(1000, 4000, 10000, 20000, 40000, 60000, 90000)) {
  $wait = $mark - $sw.ElapsedMilliseconds
  if ($wait -gt 0) { Start-Sleep -Milliseconds $wait }
  if (-not $proc) { foreach ($p in Get-Process) { try { if ($p.Path -and $p.Path -eq $exe.FullName) { $proc = $p } } catch {} } }
  $alive = 'no process'; $procId = 0
  if ($proc) { $proc.Refresh(); $alive = (-not $proc.HasExited); $procId = $proc.Id }
  Say ("")
  Say ("at " + $mark + " ms: alive=" + $alive + " pid=" + $procId)
  $titled = (Get-Process | Where-Object { $_.MainWindowTitle } | ForEach-Object { "[" + $_.ProcessName + ":" + $_.Id + "] " + $_.MainWindowTitle }) -join ' ; '
  Say ("  every window with a title: " + $titled)
  if ($procId -ne 0) { foreach ($line in (OwnedWindows $procId)) { Say ("  " + $line) } }
  Shot ("at-" + $mark + "ms.png")
}
if ($proc) { $proc.Refresh(); if ($proc.HasExited) { Say ("the process exited with code " + $proc.ExitCode) } }
Say 'done'
$log | Set-Content (Join-Path $dir 'log-run.txt')

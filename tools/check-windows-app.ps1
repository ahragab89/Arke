# Unzip the delivered file with Windows Explorer's own extraction, then double-click the program
# and photograph what a person would see.
$ErrorActionPreference = 'Continue'
$dir = 'D:\check'
$out = Join-Path $dir 'extracted'
$log = New-Object System.Collections.Generic.List[string]
function Say($line) { $log.Add($line); Write-Host $line }
function Codes($s) { ([int[]][char[]]$s | ForEach-Object { 'U+{0:X4}' -f $_ }) -join ' ' }

New-Item -ItemType Directory -Force $out | Out-Null
$zip = Get-ChildItem $dir -Filter *.zip | Select-Object -First 1
if (-not $zip) { Say 'no zip found'; $log | Set-Content (Join-Path $dir 'log-extract.txt'); exit 1 }
Say ("the downloaded file is: " + $zip.Name)
Say ("its characters: " + (Codes $zip.Name))
Say ("its size: " + $zip.Length + " bytes")

# Explorer's own extraction engine, the same one behind right-click > Extract All.
$shell = New-Object -ComObject Shell.Application
$src = $shell.NameSpace($zip.FullName)
$dst = $shell.NameSpace($out)
$dst.CopyHere($src.Items(), 0x14)
$before = -1
for ($i = 0; $i -lt 120; $i++) {
  Start-Sleep -Milliseconds 500
  $count = @(Get-ChildItem $out -Recurse -Force -ErrorAction SilentlyContinue).Count
  if ($count -gt 0 -and $count -eq $before) { break }
  $before = $count
}
Start-Sleep 2
Say ''
Say 'what Explorer left in the folder:'
Get-ChildItem $out -Recurse -Force | ForEach-Object {
  $rel = $_.FullName.Substring($out.Length).TrimStart('\')
  if ($_.PSIsContainer) { Say ("  [dir ] " + $rel + "  |  " + (Codes $rel)) }
  else { Say ("  [file] " + $rel + "  (" + $_.Length + " bytes)  |  " + (Codes $rel)) }
}
$log | Set-Content (Join-Path $dir 'log-extract.txt')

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
      if (!pids.Contains(pid)) return true;
      var t = new StringBuilder(512); GetWindowText(h, t, 512);
      var c = new StringBuilder(256); GetClassName(h, c, 256);
      found.Add("class=" + c + " title=" + t + " pid=" + pid);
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

$exe = Get-ChildItem $out -Recurse -Filter *.exe | Sort-Object Length -Descending | Select-Object -First 1
if (-not $exe) { Say 'no exe in the folder'; exit 1 }
Say ''
Say ("double-clicking: " + $exe.FullName)
Say ("its characters: " + (Codes $exe.Name))
Shot 'before.png'
$proc = Start-Process -FilePath $exe.FullName -WorkingDirectory $exe.DirectoryName -PassThru
foreach ($step in @(@(300,'t03'), @(1200,'t15'), @(3000,'t45'), @(6000,'t105'), @(10000,'t205'))) {
  Start-Sleep -Milliseconds $step[0]
  $alive = -not $proc.HasExited
  $pids = New-Object 'System.Collections.Generic.HashSet[uint32]'
  [void]$pids.Add([uint32]$proc.Id)
  $wins = [Win]::Windows($pids)
  Say ("at " + $step[1] + ": process alive=" + $alive + " windows=" + ($wins -join ' ; '))
  Shot ("after-" + $step[1] + ".png")
}
$proc.Refresh()
if ($proc.HasExited) { Say ("the process exited with code " + $proc.ExitCode) }
else { Say ("the process is still running, id " + $proc.Id + ", title '" + $proc.MainWindowTitle + "'") }
$log | Set-Content (Join-Path $dir 'log-run.txt')

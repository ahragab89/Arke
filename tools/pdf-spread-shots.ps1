# Starts a built Arke (target\debug\arke.exe) on folders of numbered PDFs and screenshots the
# window, so the page-to-half assignment of a two-page view can be seen instead of argued from the
# code: the first spread, the spread after one Right press, after two, single-page mode, and the
# last spread of an even page count, of an odd one, and of a 334-page book. A Word document is
# opened in the pane at the end. Used by pdf-spread-shots.yml.
$ErrorActionPreference = 'Stop'
$out = Join-Path $PWD 'shots'
New-Item -ItemType Directory -Force $out | Out-Null
function Log($m) { Write-Host $m; Add-Content "$out\log.txt" $m }
# The browser puts the page into its window a few seconds after the pane opens a document, and until
# it does the pane still shows the page Arke draws itself. A shot waits for the browser's page, so
# what is captured is the browser rather than the reader underneath it.
function PageCount() {
  if ($script:logs.Count -eq 0) { return 0 }
  $log = $script:logs[-1]
  if (-not (Test-Path $log)) { return 0 }
  @(Get-Content $log | Select-String -SimpleMatch 'the page is in the browser').Count
}
function Wait-Page([int] $was = 0) {
  for ($i = 0; $i -lt 60; $i++) {
    if ((PageCount) -gt $was) { return }
    Start-Sleep -Milliseconds 500
  }
  Log 'the page never came into the browser'
}
$build = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').CurrentBuild
$script:logs = @()
Log "OS build $build"

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class W {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [StructLayout(LayoutKind.Sequential)] public struct R { public int l, t, r, b; }
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out R r, int s);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each f, IntPtr l);
  static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
  public static R Frame(IntPtr h) { R r; DwmGetWindowAttribute(h, 9, out r, 16); return r; }
  // Closing the window, the way he closes it: Alt+F4 on the frame, not a process kill, so the app
  // gets to write what he set before it goes.
  [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static void CloseWindow(IntPtr h) { SendMessage(h, 0x0010, IntPtr.Zero, IntPtr.Zero); }
  public static int HideConsoles() {
    int n = 0;
    EnumWindows((h, l) => { if (IsWindowVisible(h) && Class(h) == "ConsoleWindowClass") { ShowWindow(h, 6); n++; } return true; }, IntPtr.Zero);
    return n;
  }
  public static IntPtr WindowOf(uint pid) {
    IntPtr best = IntPtr.Zero; long area = 0;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h) && Class(h) != "ConsoleWindowClass") {
        R r; GetWindowRect(h, out r); long a = (long)(r.r - r.l) * (r.b - r.t);
        if (a > area) { area = a; best = h; }
      }
      return true;
    }, IntPtr.Zero);
    return best;
  }
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, int data, UIntPtr extra);
  // The pointer onto a spot, so the pane under it takes the focus and the wheel.
  public static void MoveTo(int x, int y) { SetCursorPos(x, y); }
  public static void Down() { mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero); }
  public static void Up() { mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero); }
  public static void Click() {
    mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
    System.Threading.Thread.Sleep(60);
    mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
  }
  // Positive notches scroll down: one row of the page list each.
  public static void Wheel(int notches) {
    for (int i = 0; i < Math.Abs(notches); i++) {
      mouse_event(0x0800, 0, 0, notches > 0 ? -120 : 120, UIntPtr.Zero);
      System.Threading.Thread.Sleep(60);
    }
  }
  // A key press to whatever holds the focus: Right turns the PDF page, End goes to the last spread.
  public static void Key(byte vk) {
    keybd_event(vk, 0, 1, UIntPtr.Zero);
    System.Threading.Thread.Sleep(40);
    keybd_event(vk, 0, 3, UIntPtr.Zero);
  }
}
'@
[W]::SetProcessDPIAware() | Out-Null

$root = Join-Path $env:RUNNER_TEMP 'arke-rtl'
Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue

# One folder per document: the folder's first item is the one the pane opens.
function Fixture([string] $name, [int] $pages) {
  $dir = Join-Path $root $name
  New-Item -ItemType Directory -Force $dir | Out-Null
  python tools/make-test-pdf.py $pages (Join-Path $dir 'numbers.pdf') | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "the test PDF was not written: $name" }
  return $dir
}
$twelve = Fixture 'twelve' 12
$book = Fixture 'book' 334
$even = Fixture 'even' 4
$odd = Fixture 'odd' 5
$word = Join-Path $root 'word'
New-Item -ItemType Directory -Force $word | Out-Null
python tools/make-test-docx.py (Join-Path $word 'word-test.docx')
if ($LASTEXITCODE -ne 0) { throw 'the test docx was not written' }

# Why the video host refuses, said out loud: the app starts a second copy of itself with
# --video-host and throws its stderr away, so the one thing that knows why a film will not open is
# the one thing nobody hears. This runs it on its own and keeps what it says.
function Probe-VideoHost {
  $exe = Join-Path $PWD 'target\debug\arke.exe'
  if (-not (Test-Path $exe)) { Log 'video host probe: no exe'; return }
  # Not `$out`: that is the shots folder the log writes into.
  $hostOut = Join-Path $env:RUNNER_TEMP 'host-probe.out'
  $hostErr = Join-Path $env:RUNNER_TEMP 'host-probe.err'
  $p = Start-Process $exe -ArgumentList '--video-host' -PassThru -RedirectStandardOutput $hostOut -RedirectStandardError $hostErr
  Start-Sleep 4
  if (-not $p.HasExited) { try { $p.Kill() } catch { } }
  Log "video host probe: exited=$($p.HasExited) code=$($p.ExitCode)"
  foreach ($f in @($hostOut, $hostErr)) {
    if (Test-Path $f) { Get-Content $f -ErrorAction SilentlyContinue | Select-Object -First 25 | ForEach-Object { Log "host says: $_" } }
  }
}

# The second video engine, put in place before the app starts: the app keeps it under
# %LOCALAPPDATA%\Arke\mpv\<stamp>\ and uses it when the stamp file says it is that one, so a test
# machine plays films instead of showing the picture that stands for them. Downloaded once per run.
$script:mpvReady = $false
function Install-Mpv([string] $local) {
  # Each launch is given its own LOCALAPPDATA, so the engine goes under that one, not the machine's:
  # the app looks for it beside its own settings.
  $stamp = 'mpv-20261210'
  $url = 'https://github.com/ahragab89/Arke/releases/download/mpv-20261210/libmpv-2.zip'
  $dir = Join-Path $local "Arke\mpv\$stamp"
  New-Item -ItemType Directory -Force $dir | Out-Null
  $zip = Join-Path $env:RUNNER_TEMP 'libmpv-2.zip'
  try {
    if (-not (Test-Path $zip)) { Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing }
    $unpacked = Join-Path $env:RUNNER_TEMP 'mpv-unpacked'
    Remove-Item -Recurse -Force $unpacked -ErrorAction SilentlyContinue
    Expand-Archive -Path $zip -DestinationPath $unpacked -Force
    # The archive may keep the DLL in a folder of its own: it goes where the app looks for it.
    $dll = Get-ChildItem -Path $unpacked -Recurse -Filter 'libmpv-2.dll' | Select-Object -First 1
    if ($null -ne $dll) { Copy-Item $dll.FullName (Join-Path $dir 'mpv-2.dll') -Force }
    [IO.File]::WriteAllText((Join-Path $dir 'stamp.txt'), $stamp)
    $script:mpvReady = (Test-Path (Join-Path $dir 'mpv-2.dll'))
    Log "video engine in place: $script:mpvReady"
  } catch {
    Log "the video engine could not be fetched: $_"
  }
}

function Start-Arke([string] $folder, [bool] $single, [hashtable] $extra = @{}, [string] $profile = '', [bool] $writePageMode = $true, [int] $windowY = 10) {
  # A profile given back starts on what the last launch left there: that is how a choice is tested
  # across a restart.
  $dir = if ($profile -eq '') { Join-Path $env:RUNNER_TEMP ("arke-profile-" + [guid]::NewGuid().ToString('N')) } else { $profile }
  # ArkeInstinct, not Arke: the app moved its folder, and settings written to the old one are
  # never read, so the app came up on its welcome page and every shot showed that instead.
  New-Item -ItemType Directory -Force "$dir\Roaming\ArkeInstinct", "$dir\Local" | Out-Null
  # The window has to clear the taskbar: one that reaches under it hides the pane's bottom row,
  # which is where the controls the shots are about live.
  Add-Type -AssemblyName System.Windows.Forms
  $wa = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
  $winW = [Math]::Min(1100, $wa.Width - 40)
  $winH = [Math]::Min(760, $wa.Height - 40)
  Log "work area $($wa.Width)x$($wa.Height), window ${winW}x${winH}"
  $settings = @{ whats_new_auto = $false; keep_running = $false; update_auto = $false
    open_folders_in_arke = $false; welcome_seen = $true; theme = 'light'
    preview_pane = $true; preview_on_select = $true; pdf_single_page = $single; preview_details = $true
    sidebar_collapsed = $true; preview_width = 640
    window = @{ x = 10; y = $windowY; width = $winW; height = $winH; maximized = $false } }
  # A block that is about one setting opens with it already on, so the picture is of the behaviour
  # rather than of a click that a screen reader's names may not reach.
  foreach ($key in $extra.Keys) { $settings[$key] = $extra[$key] }
  # A block that is testing the default must not write the setting at all, or the picture is of the
  # test's own value rather than of what a new install does.
  if (-not $writePageMode) { $settings.Remove('pdf_single_page') }
  $settingsPath = "$dir\Roaming\ArkeInstinct\settings.json"
  if (-not (Test-Path $settingsPath)) {
    [IO.File]::WriteAllText($settingsPath, ($settings | ConvertTo-Json -Depth 4))
  }
  $env:APPDATA = "$dir\Roaming"; $env:LOCALAPPDATA = "$dir\Local"
  Install-Mpv "$dir\Local"
  # The video host's own complaints go to this file, so a film that will not open says why.
  $env:ARKE_VIDEO_HOST_LOG = "$dir\video-host.log"
  $env:ARKE_NO_FOLDER_HANDLER = '1'; $env:ARKE_UNINSTALL_SANDBOX = '1'
  $err = Join-Path $env:RUNNER_TEMP ("arke-" + [guid]::NewGuid().ToString('N') + ".err")
  $outf = "$err.out"
  $proc = Start-Process (Join-Path $PWD 'target\debug\arke.exe') $folder -PassThru -RedirectStandardError $err -RedirectStandardOutput $outf
  $script:logs += $err
  $window = [IntPtr]::Zero
  for ($i = 0; $i -lt 120 -and $window -eq [IntPtr]::Zero; $i++) {
    Start-Sleep -Milliseconds 500; $window = [W]::WindowOf([uint32]$proc.Id)
  }
  if ($window -eq [IntPtr]::Zero) { throw "no Arke window for $folder" }
  Start-Sleep 7
  Log "consoles minimized: $([W]::HideConsoles())"
  Start-Sleep 1
  # Nothing is selected when the folder opens, so the pane says "Select an item to preview it".
  # Down selects the first item and the pane opens it.
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  [W]::Key(0x28)
  Start-Sleep 4
  return @{ proc = $proc; window = $window; err = $err }
}

# The whole screen, not Arke's window: the card's own window sits at the top of the screen, and a
# picture cropped to Arke's window cannot show it.
function DeskShot($name) {
  Add-Type -AssemblyName System.Windows.Forms
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object Drawing.Bitmap $b.Width, $b.Height; $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.X, $b.Y, 0, 0, $bmp.Size); $bmp.Save("$out\$name.png")
  $g.Dispose(); $bmp.Dispose()
  Log "desk shot $name ($($b.Width) x $($b.Height))"
}

# The card's own window is not Arke's: find it as the process's other visible top-level window.
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class W2 {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, System.Text.StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int l, t, r, b; }
  // The card, not the pane's pdf surface: the surface is a WebView2 window of the same process, so
  // it is skipped by its class, and the card is the largest of what is left.
  public static IntPtr CardOf(int pid, IntPtr main) {
    IntPtr best = IntPtr.Zero; long area = 0;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p != (uint)pid || h == main || !IsWindowVisible(h)) { return true; }
      var name = new System.Text.StringBuilder(256);
      GetClassNameW(h, name, 256);
      string c = name.ToString();
      if (c.Contains("Chrome") || c.Contains("WebView")) { return true; }
      RECT r; if (!GetWindowRect(h, out r)) { return true; }
      long a = (long)(r.r - r.l) * (r.b - r.t);
      if (a > area) { area = a; best = h; }
      return true;
    }, IntPtr.Zero);
    return best;
  }
}
'@

# A click at a point on the screen: the card's own bar is drawn inside its own window, which the
# automation tree does not describe, so its buttons are clicked where they are.
function ClickAt([int] $x, [int] $y) {
  [W]::MoveTo($x, $y)
  Start-Sleep -Milliseconds 300
  [W]::Click()
  Start-Sleep -Milliseconds 300
  Log "clicked $x,$y"
}

# One of the card's four edges, dragged 40 px outward: the card takes the new size and the window
# follows it.
function DragEdge($card, [string] $edge) {
  $f = [W]::Frame($card)
  $mx = [int](($f.l + $f.r) / 2); $my = [int](($f.t + $f.b) / 2)
  switch ($edge) {
    'left'   { $x = [int]($f.l + ($f.r - $f.l) * 0.07); $y = $my; $dx = 60;  $dy = 0 }
    'right'  { $x = [int]($f.r - ($f.r - $f.l) * 0.07); $y = $my; $dx = -60; $dy = 0 }
    'top'    { $x = $mx; $y = [int]($f.t + ($f.b - $f.t) * 0.02); $dx = 0; $dy = 60 }
    default  { $x = $mx; $y = [int]($f.b - ($f.b - $f.t) * 0.16); $dx = 0; $dy = -60 }
  }
  Log "frame before: $($f.l),$($f.t) - $($f.r),$($f.b)"
  [W]::MoveTo($x, $y); Start-Sleep -Milliseconds 400
  [W]::Down(); Start-Sleep -Milliseconds 250
  [W]::MoveTo($x + [int]($dx / 2), $y + [int]($dy / 2)); Start-Sleep -Milliseconds 200
  [W]::MoveTo($x + $dx, $y + $dy); Start-Sleep -Milliseconds 250
  [W]::Up(); Start-Sleep 1
  $after = [W]::Frame($card)
  Log "dragged the $edge edge; frame after: $($after.l),$($after.t) - $($after.r),$($after.b)"
}

function Shot($window, $name) {
  Wait-Page 0
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  $f = [W]::Frame($window); $pad = 24
  $width = $f.r - $f.l + 2 * $pad; $height = $f.b - $f.t + 2 * $pad
  $bmp = New-Object Drawing.Bitmap $width, $height; $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($f.l - $pad, $f.t - $pad, 0, 0, $bmp.Size); $bmp.Save("$out\$name.png")
  $g.Dispose(); $bmp.Dispose()
  Log "shot $name ($width x $height)"
}

# The same picture without waiting for the browser's page. `Shot` waits, because most of these
# shots are of the browser; this one is of what is on screen while the browser is still loading,
# which is exactly the state being photographed.
function RawShot($window, $name) {
  [W]::SetForegroundWindow($window) | Out-Null
  $f = [W]::Frame($window); $pad = 24
  $width = $f.r - $f.l + 2 * $pad; $height = $f.b - $f.t + 2 * $pad
  $bmp = New-Object Drawing.Bitmap $width, $height; $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($f.l - $pad, $f.t - $pad, 0, 0, $bmp.Size); $bmp.Save("$out\$name.png")
  $g.Dispose(); $bmp.Dispose()
  Log "raw shot $name ($width x $height)"
}

# The pane's own controls, by the name they give a screen reader: the pointer onto the middle of
# the control's box, one click, then a shot of what the pane does.
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
function ClickControl($window, [string] $name, [string] $shot) {
  $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
  $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $name)
  $el = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
  if ($null -eq $el) { Log "no control named $name"; return }
  # Invoke first: a control at the window's bottom edge can sit outside the screen, where a mouse
  # click would land on nothing. The pointer click is the fallback for controls that cannot invoke.
  $r = $el.Current.BoundingRectangle
  $x = [int]($r.X + $r.Width / 2); $y = [int]($r.Y + $r.Height / 2)
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  $invoked = $false
  $was = PageCount
  try {
    $pattern = $el.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $pattern.Invoke()
    $invoked = $true
  } catch {
    [W]::MoveTo($x, $y)
    Start-Sleep 1
    [W]::Click()
  }
  Start-Sleep 3
  Log "clicked $name at $x,$y invoked=$invoked"
  # One page and Two pages load the document again in the browser.
  if ($name -match 'page') { Wait-Page $was }
  Shot $window $shot
}

# A control found by part of its name: the row's buttons name themselves with their tooltip, and a
# screen reader may report the whole sentence, so an exact name misses them.
function ClickControlLike($window, [string] $name, [string] $shot) {
  $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
  $all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
    [System.Windows.Automation.Condition]::TrueCondition)
  # The row's buttons are named once it has been measured: a look straight after a shot can miss
  # them, so the tree is asked again for a few seconds.
  $hit = $null
  for ($try = 0; $try -lt 10 -and $null -eq $hit; $try++) {
    $all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
      [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($el in $all) {
      $n = $el.Current.Name
      if ($n -and $n -like "*$name*") { $hit = $el; break }
    }
    if ($null -eq $hit) { Start-Sleep -Milliseconds 400 }
  }
  if ($null -eq $hit) { Log "no control like $name"; return }
  $r = $hit.Current.BoundingRectangle
  $x = [int]($r.X + $r.Width / 2); $y = [int]($r.Y + $r.Height / 2)
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  $invoked = $false
  try {
    $pattern = $hit.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $pattern.Invoke()
    $invoked = $true
  } catch {
    [W]::MoveTo($x, $y); Start-Sleep 1; [W]::Click()
  }
  Start-Sleep 2
  Log "clicked '$($hit.Current.Name)' at $x,$y invoked=$invoked"
  RawShot $window $shot
}

function Press($window, [byte] $vk, [string] $name) {
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  [W]::Key($vk)
  Start-Sleep 2
  Shot $window $name
}

# The pointer over the preview pane, which is the right-hand part of the window, and one click so
# the pane takes the focus the wheel and the keys need.
function PanePoint($window) {
  $f = [W]::Frame($window)
  $x = [int]($f.l + ($f.r - $f.l) * 0.80)
  $y = [int]($f.t + ($f.b - $f.t) * 0.45)
  [W]::MoveTo($x, $y)
  Start-Sleep 1
  [W]::Click()
  Start-Sleep 1
  Log "pointer on the pane at $x,$y"
}

# The pane's Right key turns one spread, which is how the reader moves through the document; the
# key goes to the browser's window now, so this is also the check that the viewer took the key.
function Turn($window, [int] $turns, [string] $name) {
  [W]::SetForegroundWindow($window) | Out-Null
  PanePoint $window
  for ($i = 0; $i -lt $turns; $i++) {
    [W]::Key(0x27)
    Start-Sleep -Milliseconds 400
  }
  Start-Sleep 2
  Shot $window $name
}

$VK_RIGHT = 0x27; $VK_END = 0x23

# Space belongs to the file list, not to the browser page: with the pointer on the pane the key
# goes to the page and Quick Look never opens, which is why every shot that meant to show Quick
# Look showed the pane. The list is given the focus through the accessibility tree, not by a
# click: a click on the row that is already selected opens its rename box, and the Space that
# follows renames the file instead of opening Quick Look.
function ListPoint($window) {
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
  $cond = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
    [System.Windows.Automation.ControlType]::List)
  $list = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
  if ($null -eq $list) {
    # No list to focus: the pointer goes into the empty part of the listing, below the rows.
    $f = [W]::Frame($window)
    [W]::MoveTo([int]($f.l + ($f.r - $f.l) * 0.18), [int]($f.t + ($f.b - $f.t) * 0.80))
    Start-Sleep 1
    [W]::Click()
    Start-Sleep 1
    Log 'no list control: the pointer went into the empty part of the listing'
    return
  }
  try { $list.SetFocus() } catch { Log "the list would not take the focus: $_" }
  Start-Sleep 1
  Log "the list has the focus: $($list.Current.Name)"
}

# Two pages at a time, twelve pages: (1,2), then (3,4), then (5,6).
$a = Start-Arke $twelve $false
Shot $a.window '1-spread-open'
# Quick Look shows the same spread across the whole window, where both halves are large enough to
# read at a glance.
ListPoint $a.window
[W]::Key(0x20)
Start-Sleep 3
Shot $a.window '1b-quicklook-spread'
# One turn in Quick Look: the next spread must be 3 on the right and 4 on the left.
[W]::Key(0x22)
Start-Sleep 3
Shot $a.window '1c-quicklook-after-one-next'
[W]::Key(0x1B)
Start-Sleep 2
Turn $a.window 1 '2-spread-after-one-next'
Turn $a.window 1 '3-spread-after-two-next'
# The pane's own layout control: one page, back to two, then the details hidden and back.
ClickControl $a.window 'One page' '1d-one-page-control'
ClickControl $a.window 'Two pages' '1e-two-pages-control'
ClickControl $a.window 'Details under the preview' '1f-details-hidden'
ClickControl $a.window 'Details under the preview' '1g-details-shown'
Stop-Process -Id $a.proc.Id -Force -ErrorAction SilentlyContinue

# One page at a time: the same document, page 1 alone.
$b = Start-Arke $twelve $true
Shot $b.window '4-single-page'
Stop-Process -Id $b.proc.Id -Force -ErrorAction SilentlyContinue

# The last spread: an even page count ends on a full spread, an odd one leaves the last page on
# the right, and the 334-page book ends on 333 right, 334 left.
$c = Start-Arke $even $false
Turn $c.window 6 '5-last-spread-even-4'
Stop-Process -Id $c.proc.Id -Force -ErrorAction SilentlyContinue
$d = Start-Arke $odd $false
Turn $d.window 6 '6-last-spread-odd-5'
Stop-Process -Id $d.proc.Id -Force -ErrorAction SilentlyContinue
$e = Start-Arke $book $false
PanePoint $e.window
[W]::Key($VK_END)
Start-Sleep 3
Shot $e.window '7-last-spread-334'
# The same book's last spread in Quick Look, where both halves are large: 333 right, 334 left.
ListPoint $e.window
[W]::Key(0x20)
Start-Sleep 3
[W]::Key($VK_END)
Start-Sleep 3
Shot $e.window '7b-quicklook-334-end'
[W]::Key(0x1B)
Start-Sleep 2
Stop-Process -Id $e.proc.Id -Force -ErrorAction SilentlyContinue

# ── His stuck card, the way he actually meets it: rest the mouse on the book ────────────────────
# He never pressed space. The card opens by resting the pointer on the file, and what he photographed
# is that card with the browser's own toolbar in it, standing there while the pointer went to other
# files and then to empty space. So: hover the book's row, wait for the card, then take the pointer
# off it and across empty space, and photograph what the card does at one second and at three.
# Two files in the folder, because the card refuses the item that is already selected: the small
# one is selected when the folder opens, and the book is the row the pointer rests on.
$hoverdir = Join-Path $root 'hover'
New-Item -ItemType Directory -Force $hoverdir | Out-Null
python tools/make-test-pdf.py 334 (Join-Path $hoverdir 'a-book.pdf') | Out-Null
python tools/make-test-pdf.py 2 (Join-Path $hoverdir 'b-small.pdf') | Out-Null
$h = Start-Arke $hoverdir $false
# The card refuses the item that is selected, and opening a folder selects the first one: Down
# again puts the selection on the small file, which leaves the book free to be hovered.
[W]::SetForegroundWindow($h.window) | Out-Null
Start-Sleep 1
[W]::Key(0x28)
Start-Sleep 2
$hf = [W]::Frame($h.window)
# The book's row: the first of the two, a row above the selected one.
[W]::MoveTo([int]($hf.l + ($hf.r - $hf.l) * 0.16), [int]($hf.t + ($hf.b - $hf.t) * 0.29))
Start-Sleep 5
RawShot $h.window '30-hover-card-on-the-book'
# **A hand does not jump.** The pointer is walked in small steps off the row, across the card's own
# body and out to empty space, which is the path that lets the browser inside the card see the
# pointer at all: a jump never enters it, and a surface that takes the mouse as the pointer crosses
# it is exactly the thing that could leave the card with no idea the pointer has gone.
$rowX = [int]($hf.l + ($hf.r - $hf.l) * 0.16)
$rowY = [int]($hf.t + ($hf.b - $hf.t) * 0.29)
$endX = [int]($hf.l + ($hf.r - $hf.l) * 0.16)
$endY = [int]($hf.t + ($hf.b - $hf.t) * 0.86)
for ($step = 1; $step -le 12; $step++) {
  $t = $step / 12.0
  [W]::MoveTo([int]($rowX + ($endX - $rowX) * $t), [int]($rowY + ($endY - $rowY) * $t))
  Start-Sleep -Milliseconds 60
}
Start-Sleep 1
RawShot $h.window '31-one-second-after-leaving'
Start-Sleep 2
RawShot $h.window '32-three-seconds-after-leaving'
# And the list takes the pointer again: Down moves the selection if the card is not holding it.
[W]::Key(0x28)
Start-Sleep 2
RawShot $h.window '33-list-after-down'
Stop-Process -Id $h.proc.Id -Force -ErrorAction SilentlyContinue
Start-Sleep 2

# ── A video in its own frame, not fitted ────────────────────────────────────────────────────────
# He asked for every video shown in its own frame: the card a video opens in takes the video's own
# size, so the picture fills it whole instead of being fitted into a shape chosen for it. Two films,
# a tall one and a wide one, because a card that is a fixed shape shows the difference plainly. The
# runner has no video engine, so what the shots show is the picture that stands for the film - the
# same shape, and the same card, as when it plays.
Probe-VideoHost
$film = Join-Path $root 'film'
New-Item -ItemType Directory -Force $film | Out-Null
Copy-Item (Join-Path $PWD 'tools\fixtures\film-tall.mp4') (Join-Path $film 'a-tall.mp4') -Force
Copy-Item (Join-Path $PWD 'tools\fixtures\film-wide.mp4') (Join-Path $film 'b-wide.mp4') -Force
$v = Start-Arke $film $false
$vf = [W]::Frame($v.window)
# The card refuses the item that is already selected: the selection goes to the wide film, and the
# pointer rests on the tall one's row.
[W]::SetForegroundWindow($v.window) | Out-Null
Start-Sleep 1
[W]::Key(0x28)
Start-Sleep 2
[W]::MoveTo([int]($vf.l + ($vf.r - $vf.l) * 0.16), [int]($vf.t + ($vf.b - $vf.t) * 0.29))
Start-Sleep 5
RawShot $v.window '40-hover-video-tall'
# Quick Look on each film in turn: the card is the film's own size there too.
ListPoint $v.window
[W]::Key(0x26)
Start-Sleep 2
[W]::Key(0x20)
Start-Sleep 4
RawShot $v.window '41-quicklook-video-tall'
[W]::Key(0x1B)
Start-Sleep 2
[W]::Key(0x28)
Start-Sleep 2
[W]::Key(0x20)
Start-Sleep 4
RawShot $v.window '42-quicklook-video-wide'
# What the host said when the film would not open, if it would not.
$hostLog = Join-Path $env:APPDATA '..\..\video-host.log'
if (Test-Path $hostLog) {
  Get-Content $hostLog -ErrorAction SilentlyContinue | Select-Object -First 30 | ForEach-Object { Log "video host says: $_" }
} else {
  Log 'video host says: nothing (no log written)'
}
[W]::Key(0x1B)
Start-Sleep 2
Stop-Process -Id $v.proc.Id -Force -ErrorAction SilentlyContinue
Start-Sleep 2

# ── His stuck window: Quick Look opened while the browser is busy with a book ───────────────────
# What he photographed: the browser standing over Quick Look's own card, every click going into it,
# the list behind it dead, and the whole thing slow. The surface is a window of its own thread, and
# a 334-page book read two pages at a time is what keeps that thread busy — so this is that book,
# and the shots are taken while the browser is still loading it rather than after it has settled.
$s = Start-Arke $book $false
PanePoint $s.window
# The last spread: 334 pages, the longest load the book has.
[W]::Key($VK_END)
Start-Sleep -Milliseconds 400
ListPoint $s.window
[W]::Key(0x20)
Start-Sleep -Milliseconds 400
RawShot $s.window '20-quicklook-the-instant-space-lands'
Start-Sleep 2
RawShot $s.window '21-quicklook-two-seconds-later'
# The card answers its own keys: Escape takes it down, which is what did nothing for him.
[W]::Key(0x1B)
Start-Sleep 2
RawShot $s.window '22-quicklook-after-escape'
# And the list is alive again behind it: Down moves the selection and the pane follows.
[W]::Key(0x28)
Start-Sleep 3
RawShot $s.window '23-list-alive-after-quicklook'
Stop-Process -Id $s.proc.Id -Force -ErrorAction SilentlyContinue
Start-Sleep 2

# A Word document in the pane, which is where the pencil that edits its text lives.
$f = Start-Arke $word $false
Shot $f.window '8-word-in-pane'
Stop-Process -Id $f.proc.Id -Force -ErrorAction SilentlyContinue

# The pane's own Close (the x in its corner), then the hover card where the pane was: the two surfaces are separate, and
# the card's page fills its area instead of sitting in a dark band.
$g = Start-Arke $twelve $false
[W]::SetForegroundWindow($g.window) | Out-Null
Start-Sleep 1
$gframe = [W]::Frame($g.window)
[W]::MoveTo([int]($gframe.r - 22), [int]($gframe.t + 162))
Start-Sleep 1
[W]::Click()
Start-Sleep 2
Shot $g.window '9-pane-closed'
[W]::MoveTo([int]($gframe.l + ($gframe.r - $gframe.l) * 0.30), [int]($gframe.t + ($gframe.b - $gframe.t) * 0.225))
Start-Sleep 3
Shot $g.window '10-hover-pdf-card'
Stop-Process -Id $g.proc.Id -Force -ErrorAction SilentlyContinue

# The hover card takes the pane's surface down while it is up, and the pane has to come back to it
# when the card goes: the same document, still drawn by pdf.js with its toolbar and its spread,
# not the single raster page the pane falls back to when the browser is not drawing.
# Two documents in one folder, so a row that is not the selected one can be hovered: the card opens
# over the pane, and when the card goes the pane has to come back to the page it kept.
$pair = Join-Path $env:RUNNER_TEMP 'arke-pair'
New-Item -ItemType Directory -Force $pair | Out-Null
Copy-Item (Join-Path $twelve 'numbers.pdf') (Join-Path $pair 'a-twelve.pdf') -Force
Copy-Item (Join-Path $even 'numbers.pdf') (Join-Path $pair 'b-even.pdf') -Force
$h = Start-Arke $pair $false
[W]::SetForegroundWindow($h.window) | Out-Null
Start-Sleep 3
Shot $h.window '11-pane-before-hover'
$hframe = [W]::Frame($h.window)
# The pointer has to come onto the row from somewhere else: one that is already there never enters
# it, and the card never opens.
[W]::MoveTo([int]($hframe.l + ($hframe.r - $hframe.l) * 0.85), [int]($hframe.t + ($hframe.b - $hframe.t) * 0.45))
Start-Sleep 1
[W]::MoveTo([int]($hframe.l + ($hframe.r - $hframe.l) * 0.30), [int]($hframe.t + ($hframe.b - $hframe.t) * 0.297))
Start-Sleep 3
Shot $h.window '12-card-pdf-page-1'
# The card's own page: a click inside it gives the browser the focus, and one turn shows a page
# that is not the first - the surface's toolbar and its own paging, not a picture of page one.
[W]::MoveTo([int]($hframe.l + ($hframe.r - $hframe.l) * 0.50), [int]($hframe.t + ($hframe.b - $hframe.t) * 0.51))
Start-Sleep 1
[W]::Click()
Start-Sleep 1
[W]::Key(0x27)
Start-Sleep 3
Shot $h.window '13-card-pdf-next-page'
Stop-Process -Id $h.proc.Id -Force -ErrorAction SilentlyContinue

# ── Sorting by height, and the group toggle ────────────────────────────────────────────────────
# He asked for sorting by height so tall media (reels) come out together, and for an icon that
# splits the group. Four items of two shapes: sorted by Dimensions the tall pair comes first and
# the wide pair after it, and the group toggle beside the views cuts the list into its sections.
$media = Join-Path $root 'media'
New-Item -ItemType Directory -Force $media | Out-Null
Copy-Item (Join-Path $PWD 'tools\fixtures\pic-tall.png') (Join-Path $media 'a-tall.png') -Force
Copy-Item (Join-Path $PWD 'tools\fixtures\pic-wide.png') (Join-Path $media 'b-wide.png') -Force
Copy-Item (Join-Path $PWD 'tools\fixtures\film-tall.mp4') (Join-Path $media 'c-tall.mp4') -Force
Copy-Item (Join-Path $PWD 'tools\fixtures\film-wide.mp4') (Join-Path $media 'd-wide.mp4') -Force
# Grouped by kind, which is what the new icon beside the views switches on: the tall films (reels)
# in their own section, then the wide ones, then the pictures. The icon itself is in the row of
# these shots, between the view buttons and the view options button.
$m = Start-Arke $media $false @{ group_rows = $true; group_by_kind = $true }
RawShot $m.window '51-grouped-reels-then-video'
# The icon itself: once takes the folder back to a plain list, once again groups it.
ClickControlLike $m.window 'Group' '52-ungrouped-by-the-icon'
ClickControlLike $m.window 'Group' '53-grouped-again-by-the-icon'
Stop-Process -Id $m.proc.Id -Force -ErrorAction SilentlyContinue
Start-Sleep 2

# ── His PDF choices, across a restart ──────────────────────────────────────────────────────────
# He asked for whatever he last set to come back the same way next time: one or two pages, the
# direction, the card's size and where it sits. This drives it: a fresh profile, one page, then two
# pages and the other direction and a bigger card, then the app is killed and started again on the
# same profile, and the same PDF is opened.
$keep = Join-Path $env:RUNNER_TEMP ("arke-keep-" + [guid]::NewGuid().ToString('N'))
# Fresh settings, one page: the app's own default, and the block sets it explicitly so the shot
# does not depend on what the default happens to be.
$k = Start-Arke $twelve $true @{} $keep $false
ListPoint $k.window
[W]::Key(0x20)
Start-Sleep 4
RawShot $k.window '60-fresh-quicklook-one-page'
# The one/two pages control is the side pane's, not the card's: the card is closed, the pane sets
# it, and the card is opened again on the same document.
[W]::Key(0x1B)
Start-Sleep 2
# The pane's own two-pages button, under the preview: the browser's toolbar has a button with the
# same name, and that one only changes the page in the browser, not what Arke saves.
$kf0 = [W]::Frame($k.window)
[W]::MoveTo([int]($kf0.l + ($kf0.r - $kf0.l) * 0.833), [int]($kf0.t + ($kf0.b - $kf0.t) * 0.742))
Start-Sleep 1
[W]::Click()
Start-Sleep 2
RawShot $k.window '61-two-pages-chosen-in-pane'
[W]::Key(0x20)
Start-Sleep 4
# The card itself, reopened on the same document: it must draw the two pages the pane was set to.
RawShot $k.window '62-card-shows-two-pages'
# What the card itself said it decided by.
if (Test-Path $k.err) {
  Get-Content $k.err -ErrorAction SilentlyContinue | Select-String -Pattern 'ql pdf' | Select-Object -Last 6 | ForEach-Object { Log "card says: $_" }
}
ClickControl $k.window 'Reading direction' '63-direction-flipped'
# The card's bottom edge, dragged down: the size he set.
$kf = [W]::Frame($k.window)
$x = [int]($kf.l + ($kf.r - $kf.l) * 0.5)
$y = [int]($kf.t + ($kf.b - $kf.t) * 0.88)
[W]::MoveTo($x, $y)
Start-Sleep 1
[W]::Down()
for ($step = 1; $step -le 8; $step++) {
  [W]::MoveTo($x, $y + $step * 6)
  Start-Sleep -Milliseconds 60
}
[W]::Up()
Start-Sleep 2
RawShot $k.window '63b-card-dragged-bigger'
# Closed the way he closes it, so the app writes what he set before it goes.
[W]::CloseWindow($k.window)
Start-Sleep 6
if (-not $k.proc.HasExited) { Log 'the window did not close; the app is still running'; Stop-Process -Id $k.proc.Id -Force -ErrorAction SilentlyContinue } else { Log 'closed the way he closes it' }
Start-Sleep 2
# The same profile again: nothing set in this launch.
$k2 = Start-Arke $twelve $false @{} $keep
ListPoint $k2.window
[W]::Key(0x20)
Start-Sleep 5
RawShot $k2.window '64-after-restart-his-choices-back'
Stop-Process -Id $k2.proc.Id -Force -ErrorAction SilentlyContinue
Start-Sleep 2

# ---- The card in a window of its own, at the top of the screen ----
# Arke sits low on the screen, so the top of the screen and the top of Arke's window are different
# places: the card must start at the screen's top.
$t = Start-Arke $pair $false @{} '' $true 220
Shot $t.window '70-arke-low-on-the-screen'
ListPoint $t.window
[W]::Key(0x20)
Start-Sleep 5
DeskShot '71-card-at-the-top-of-the-screen'
$card = [W2]::CardOf($t.proc.Id, $t.window)
Log "card window: $card"
$cf = [W]::Frame($card)
Log "card frame $($cf.l),$($cf.t) - $($cf.r),$($cf.b)"
# Onto the card, then out to the desktop: the card goes, as it does in Arke's window.
[W]::MoveTo([int](($cf.l + $cf.r) / 2), [int](($cf.t + $cf.b) / 2))
Start-Sleep 1
[W]::MoveTo(1014, 420)
Start-Sleep 3
DeskShot '73-card-gone-for-empty-space'
# Up again, and the pointer onto the other file: the card goes too.
ListPoint $t.window
[W]::Key(0x20)
Start-Sleep 5
DeskShot '74-card-up-again'
$tf = [W]::Frame($t.window)
[W]::MoveTo([int]($tf.l + ($tf.r - $tf.l) * 0.16), [int]($tf.t + ($tf.b - $tf.t) * 0.36))
Start-Sleep 3
DeskShot '75-card-gone-for-another-file'
# Pin: its button in the card's own bar, then the pointer to the desktop; a pinned card stays.
ListPoint $t.window
[W]::Key(0x20)
Start-Sleep 5
$card = [W2]::CardOf($t.proc.Id, $t.window)
$cf = [W]::Frame($card)
Log "card window for the pin: $card at $($cf.l),$($cf.t) - $($cf.r),$($cf.b)"
ClickAt ([int]($cf.l + ($cf.r - $cf.l) * 0.87)) ([int]($cf.t + 24))
Start-Sleep 2
[W]::MoveTo(1014, 420)
Start-Sleep 3
DeskShot '76-pinned-card-stays'
# Close: the x in the same bar.
$card = [W2]::CardOf($t.proc.Id, $t.window)
$cf = [W]::Frame($card)
Log "card window for the close: $card at $($cf.l),$($cf.t) - $($cf.r),$($cf.b)"
ClickAt ([int]($cf.l + ($cf.r - $cf.l) * 0.925)) ([int]($cf.t + 24))
Start-Sleep 3
DeskShot '77-card-closed'
# Four edges, one drag each.
ListPoint $t.window
[W]::Key(0x20)
Start-Sleep 5
$card = [W2]::CardOf($t.proc.Id, $t.window)
Log "card window for the edges: $card"
DragEdge $card 'left'
DeskShot '78-edge-left'
DragEdge $card 'right'
DeskShot '79-edge-right'
DragEdge $card 'top'
DeskShot '80-edge-top'
DragEdge $card 'bottom'
DeskShot '81-edge-bottom'
# Escape, last: the card leaves with Quick Look.
[W]::Key(0x1B)
Start-Sleep 3
DeskShot '72-card-gone-with-quick-look'
Stop-Process -Id $t.proc.Id -Force -ErrorAction SilentlyContinue
Start-Sleep 2

Log 'done'

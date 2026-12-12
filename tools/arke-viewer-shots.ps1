# Screenshots of a real Arke window showing what the viewer and the file list do, so each thing he
# asked for can be seen instead of argued from the code: a spread that fills the surface with the
# two pages touching, full screen in the pane's own viewer, the page count and the direction
# control, the funnel's Video row, and the place a dragged tab will land in. Used by
# arke-viewer-shots.yml.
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
  public static void Click() {
    mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
    System.Threading.Thread.Sleep(60);
    mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
  }
  // The button held down, for a drag that has to be photographed before it is let go.
  public static void Down() { mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero); }
  public static void Up() { mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero); }
  public static void Combo(byte mod, byte key) {
    keybd_event(mod, 0, 0, UIntPtr.Zero);
    System.Threading.Thread.Sleep(80);
    keybd_event(key, 0, 0, UIntPtr.Zero);
    System.Threading.Thread.Sleep(80);
    keybd_event(key, 0, 2, UIntPtr.Zero);
    System.Threading.Thread.Sleep(80);
    keybd_event(mod, 0, 2, UIntPtr.Zero);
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

function Start-Arke([string] $folder, [bool] $single, [string] $layout = 'vertical') {
  $dir = Join-Path $env:RUNNER_TEMP ("arke-profile-" + [guid]::NewGuid().ToString('N'))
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
    sidebar_collapsed = $true; preview_width = 640; tab_layout = $layout; one_tab_per_folder = $false
    # The hover card is where a video plays outside Quick Look, and where he watches one: the
    # pointer resting on an item, no key held, a fifth of a second later.
    hover = @{ on = $true; requires_space = $false; delay_ms = 200; media = $true }
    window = @{ x = 10; y = 10; width = $winW; height = $winH; maximized = $false } }
  [IO.File]::WriteAllText("$dir\Roaming\ArkeInstinct\settings.json", ($settings | ConvertTo-Json -Depth 4))
  $env:APPDATA = "$dir\Roaming"; $env:LOCALAPPDATA = "$dir\Local"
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
  return @{ proc = $proc; window = $window }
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


# A key with a modifier held, for Ctrl+T: a new tab.
function Combo($window, [byte] $mod, [byte] $key) {
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  [W]::Combo($mod, $key)
  Start-Sleep 2
}

# The tabs on the strip, by the name they give a screen reader, with the box each one occupies.
function Tabs($window) {
  $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
  $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::TabItem)
  $found = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
  $out = @()
  foreach ($el in $found) { $out += @{ name = $el.Current.Name; box = $el.Current.BoundingRectangle } }
  return $out
}

# One tab dragged along the strip and held there, so the place it will land in is in the shot
# before the button comes up.
function DragTab($window, [int] $from, [int] $to, [string] $name) {
  $tabs = Tabs $window
  Log "tabs: $($tabs.Count)"
  foreach ($t in $tabs) { Log ("  tab " + $t.name + " at " + $t.box.X + "," + $t.box.Y) }
  if ($tabs.Count -le [Math]::Max($from, $to)) { Log "not enough tabs to drag $from to $to"; return }
  $a = $tabs[$from].box; $b = $tabs[$to].box
  $ax = [int]($a.X + $a.Width / 2); $ay = [int]($a.Y + $a.Height / 2)
  $bx = [int]($b.X + $b.Width / 2); $by = [int]($b.Y + $b.Height / 2)
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  [W]::MoveTo($ax, $ay)
  Start-Sleep 1
  [W]::Down()
  Start-Sleep 1
  # Steps, so the drag starts and the strip sees the pointer move across the tabs.
  for ($i = 1; $i -le 10; $i++) {
    $x = [int]($ax + ($bx - $ax) * $i / 10)
    $y = [int]($ay + ($by - $ay) * $i / 10)
    [W]::MoveTo($x, $y)
    Start-Sleep -Milliseconds 120
  }
  Start-Sleep 1
  Shot $window $name
  [W]::Up()
  Start-Sleep 2
  Shot $window ($name + '-dropped')
}

# A shot of the window as it is this instant, without waiting for the browser: the state worth
# seeing after a turn is the one that is gone a second later.
function FastShot($window, $name) {
  [W]::SetForegroundWindow($window) | Out-Null
  $f = [W]::Frame($window); $pad = 24
  $width = $f.r - $f.l + 2 * $pad; $height = $f.b - $f.t + 2 * $pad
  $bmp = New-Object Drawing.Bitmap $width, $height; $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($f.l - $pad, $f.t - $pad, 0, 0, $bmp.Size); $bmp.Save("$out\$name.png")
  $g.Dispose(); $bmp.Dispose()
  Log "fast shot $name"
}

# One key, then the shot: Right and Left turn one spread, which is how he reads.
function Step($window, [byte] $vk, [string] $name) {
  # The keys belong to the browser page, not to the window: the pointer goes back onto the pane and
  # clicks it before each key, the way a reader would. Nothing raises the window afterwards - that
  # takes the keyboard back off the page, which is why only the first turn used to land.
  PanePoint $window
  [W]::Key($vk)
  Start-Sleep 2
  FastShot $window $name
}

# ── Every spread of a twelve-page document, forward to the end and back ─────────────────────────
$a = Start-Arke $twelve $false
Shot $a.window 'p1-spread-1-2'
PanePoint $a.window
# The turn itself: the window straight after Right, before the next spread has painted.
[W]::Key(0x27)
Start-Sleep -Milliseconds 150
FastShot $a.window 'p2-flip-in-progress'
Start-Sleep 2
FastShot $a.window 'p3-spread-3-4'
Step $a.window 0x27 'p4-spread-5-6'
Step $a.window 0x27 'p5-spread-7-8'
Step $a.window 0x27 'p6-spread-9-10'
Step $a.window 0x27 'p7-spread-11-12'
Step $a.window 0x27 'p8-past-the-end'
Step $a.window 0x25 'p9-back-9-10'
Step $a.window 0x25 'p10-back-7-8'
Step $a.window 0x25 'p11-back-5-6'
Step $a.window 0x25 'p12-back-3-4'
Step $a.window 0x25 'p13-back-1-2'

# ── Full screen mid-document, with a turn inside it ─────────────────────────────────────────────
Step $a.window 0x27 'p14-forward-3-4'
Step $a.window 0x27 'p15-forward-5-6'
PanePoint $a.window
[W]::Key(0x46)
Start-Sleep 2
FastShot $a.window 'p16-full-screen-mid'
PanePoint $a.window
[W]::Key(0x27)
Start-Sleep -Milliseconds 150
FastShot $a.window 'p17-full-screen-flip'
Start-Sleep 2
FastShot $a.window 'p18-full-screen-after'
# Leaving full screen is a key to the page like any other: the pointer goes back on the pane first.
PanePoint $a.window
[W]::Key(0x46)
Start-Sleep 2
FastShot $a.window 'p19-left-full-screen'

# ── Quick Look mid-document ─────────────────────────────────────────────────────────────────────
PanePoint $a.window
[W]::Key(0x20)
Start-Sleep 3
Shot $a.window 'p20-quicklook-mid'
[W]::Key(0x1B)
Start-Sleep 1
Stop-Process -Id $a.proc.Id -Force

# ── A tall picture in the pane: the whole of it, never cropped, with its bar ─────────────────────
# The picture is 715 x 1280, the size of the one he sent, and every 100 pixels is a labelled band
# with TOP and BOTTOM spelled out: a cropped picture loses a band at once, and the shot says so
# without anyone having to measure it.
$tall = Join-Path $root 'tall'
New-Item -ItemType Directory -Force $tall | Out-Null
$picture = New-Object Drawing.Bitmap 715, 1280
$pg = [Drawing.Graphics]::FromImage($picture)
$pg.Clear([Drawing.Color]::White)
$band = New-Object Drawing.Font 'Segoe UI', 30, ([Drawing.FontStyle]::Bold)
$white = New-Object Drawing.SolidBrush ([Drawing.Color]::White)
for ($y = 0; $y -lt 1280; $y += 100) {
  $c = if ((($y / 100) % 2) -eq 0) { [Drawing.Color]::FromArgb(255, 37, 99, 235) } else { [Drawing.Color]::FromArgb(255, 234, 88, 12) }
  $pg.FillRectangle((New-Object Drawing.SolidBrush $c), 0, $y, 715, 100)
  $pg.DrawString("y $y", $band, $white, 24, ($y + 24))
}
$pg.DrawString('TOP 0', $band, [Drawing.Brushes]::Black, 24, 2)
$pg.DrawString('BOTTOM 1280', $band, [Drawing.Brushes]::Black, 24, 1236)
$pg.Dispose()
$picture.Save((Join-Path $tall 'tall.png'), [Drawing.Imaging.ImageFormat]::Png)
$picture.Dispose()
Log 'tall picture written (715 x 1280)'

$t = Start-Arke $tall $false
# No browser page to wait for here: a picture is read by the app itself.
FastShot $t.window 'p21-picture-tall'
# The pointer onto the picture: its bar shows over the bottom of the pane, and the picture still
# fits the room above it.
PanePoint $t.window
Start-Sleep 1
FastShot $t.window 'p22-picture-bar'
Stop-Process -Id $t.proc.Id -Force
Start-Sleep 2

# ── A PDF page at the pane's width, one page at a time ──────────────────────────────────────────
$w = Start-Arke $twelve $true
Shot $w.window 'p23-pdf-width'
Stop-Process -Id $w.proc.Id -Force
Start-Sleep 2

# ── A video in the hover card: the arrows seek inside it, and moving the pointer keeps it ───────
# The clip is 20 seconds of testsrc, which draws its own running clock, so a seek shows in the shot
# as the clock jumping. Three pictures sit after it in the same folder: an arrow that moves the
# list instead of seeking shows at once, because the card would turn into a picture.
$video = Join-Path $root 'video'
New-Item -ItemType Directory -Force $video | Out-Null
# The clip carries its own clock, burned into every frame: a seek shows as the clock jumping, so
# the shot proves the seek landed without anyone reading a label in the bar.
$clip = Join-Path $video 'a-clip.mp4'
$stamp = "drawtext=fontfile='C\:/Windows/Fonts/arial.ttf':text='%{pts\:hms}':fontsize=96:fontcolor=white:box=1:boxcolor=black@0.7:x=40:y=40"
& ffmpeg -y -loglevel error -f lavfi -i 'testsrc2=size=1280x720:rate=30' -t 20 -vf $stamp -pix_fmt yuv420p $clip
if ($LASTEXITCODE -ne 0) {
  # No drawtext in this build: the pattern still moves, so the run carries on.
  & ffmpeg -y -loglevel error -f lavfi -i 'testsrc2=size=1280x720:rate=30' -t 20 -pix_fmt yuv420p $clip
}
if ($LASTEXITCODE -ne 0) { throw 'ffmpeg did not write the test clip' }
foreach ($n in @('b', 'c', 'd')) {
  $bmp = New-Object Drawing.Bitmap 800, 600
  $g = [Drawing.Graphics]::FromImage($bmp)
  $g.Clear([Drawing.Color]::FromArgb(255, 37, 99, 235))
  $f = New-Object Drawing.Font 'Segoe UI', 90, ([Drawing.FontStyle]::Bold)
  $g.DrawString($n.ToUpper(), $f, [Drawing.Brushes]::White, 300, 240)
  $g.Dispose(); $bmp.Save((Join-Path $video "$n.png"), [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}
Log 'test clip written (1280x720, 20s) with three pictures after it'

# A row in the list, by the name it gives a screen reader: its box, so the pointer can rest on it.
function RowPoint($window, [string] $name) {
  $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
  $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $name)
  $el = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
  if ($null -eq $el) {
    # A row's name can carry more than the file name (its size, say), so fall back to the first
    # name that contains it, and log what the rows are so a miss says why.
    $all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
      (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::ListItem)))
    $names = @()
    foreach ($it in $all) {
      $n = $it.Current.Name; $names += $n
      if ($n -like "*$name*") { $el = $it; break }
    }
    Log ("rows: " + ($names -join ' | '))
  }
  if ($null -eq $el) { Log "no row named $name"; return $null }
  $r = $el.Current.BoundingRectangle
  return @{ x = [int]($r.X + $r.Width / 2); y = [int]($r.Y + $r.Height / 2) }
}

$v = Start-Arke $video $false
$row = RowPoint $v.window 'a-clip.mp4'
if ($null -eq $row) { throw 'the clip has no row in the list' }
$f = [W]::Frame($v.window)
$px = [int]($f.l + ($f.r - $f.l) * 0.80); $py = [int]($f.t + ($f.b - $f.t) * 0.40)
# One row down first, so the clip is not the item the pane already shows: the card is what draws
# an item the pane is not showing.
[W]::Key(0x28)
Start-Sleep 2
# The pointer onto the clip's row: the card opens there and the clip plays in it, which is where
# he watches one. The clock burned into the clip is what the arrows have to move.
[W]::MoveTo($row.x, $row.y)
Start-Sleep 3
FastShot $v.window 'p30-video-playing'
# Right seeks 2 seconds forward: the clock in the clip jumps, and the list keeps the clip.
[W]::Key(0x27)
Start-Sleep 1
FastShot $v.window 'p31-video-seek-right'
[W]::Key(0x27)
Start-Sleep 1
FastShot $v.window 'p32-video-seek-right-2'
# Ctrl+Right is the 5 second step.
[W]::Combo(0x11, 0x27)
Start-Sleep 1
FastShot $v.window 'p33-video-seek-ctrl'
# The pointer moves across the card: the video has to stay where it is.
[W]::MoveTo($row.x + 40, $row.y + 20)
Start-Sleep 1
[W]::MoveTo($row.x + 90, $row.y + 40)
Start-Sleep 2
FastShot $v.window 'p34-video-after-mouse-move'
# And the seek still lands after the pointer has moved.
[W]::Key(0x27)
Start-Sleep 1
FastShot $v.window 'p35-video-seek-after-move'
# Leaving the card closes it, as it did: the pointer goes off the item and off the card.
[W]::MoveTo($row.x, $row.y + 320)
Start-Sleep 2
FastShot $v.window 'p36-video-card-closed'
Log 'video shots done'
Stop-Process -Id $v.proc.Id -Force
Start-Sleep 2

# ── A PDF page in the hover card: the pointer goes into the card and the card stays ─────────────
# The page in the card is another window's surface (the browser's own), so the list never hears
# where the pointer went once it is over the page: the card's own box is what has to keep it up.
# Two documents, so the row under the pointer is not the one the pane is showing, which the card
# stays away from by design.
$cardpdf = Join-Path $root 'cardpdf'
New-Item -ItemType Directory -Force $cardpdf | Out-Null
Copy-Item (Join-Path $twelve 'numbers.pdf') (Join-Path $cardpdf 'a-twelve.pdf') -Force
python tools/make-test-pdf.py 4 (Join-Path $cardpdf 'b-four.pdf') | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'the second test PDF was not written' }

$k = Start-Arke $cardpdf $false
# Down moves the list's cursor to the second document, so the pane shows that one and the card is
# free to open on the first.
[W]::Key(0x28)
Start-Sleep 3
FastShot $k.window 'p50-pdf-card-before'
$krow = RowPoint $k.window 'a-twelve.pdf'
if ($null -eq $krow) { throw 'the first PDF has no row in the list' }
$kf = [W]::Frame($k.window)
# Onto the row from the pane, the way the pointer came for the video: one already resting on the
# row never enters it, and the card never opens.
[W]::MoveTo([int]($kf.l + ($kf.r - $kf.l) * 0.80), [int]($kf.t + ($kf.b - $kf.t) * 0.40))
Start-Sleep 1
[W]::MoveTo($krow.x, $krow.y)
Start-Sleep 4
FastShot $k.window 'p51-pdf-card-open'
# Into the card, in the steps a hand makes, until the pointer is over the page itself: this is
# where the card used to close under the pointer.
foreach ($step in @(@(30, 10), @(70, 30), @(140, 60), @(220, 90))) {
  [W]::MoveTo($krow.x + $step[0], $krow.y + $step[1])
  Start-Sleep -Milliseconds 400
}
Start-Sleep 3
FastShot $k.window 'p52-pdf-card-pointer-inside'
# Onto the middle of the page: still the card, and the page fills it instead of sitting in a band.
[W]::MoveTo([int]($kf.l + ($kf.r - $kf.l) * 0.62), [int]($kf.t + ($kf.b - $kf.t) * 0.60))
Start-Sleep 3
FastShot $k.window 'p53-pdf-card-page-middle'
# Off the card and off the row: now it closes, which is the other half of the same behaviour.
# The card is most of the window, so off the card means the far corner of the window, not a spot
# just below the row: a pointer still inside the card's box keeps it, as it should.
[W]::MoveTo([int]($kf.l + ($kf.r - $kf.l) * 0.94), [int]($kf.t + ($kf.b - $kf.t) * 0.94))
Start-Sleep 3
FastShot $k.window 'p54-pdf-card-closed'
Stop-Process -Id $k.proc.Id -Force
Start-Sleep 2

# ── A picture in the hover card: the same pointer move, the same rule ───────────────────────────
# A picture is drawn by the app rather than by another window, but the rule he asked for is the
# same one: the card holds while the pointer is on it, and goes when the pointer leaves it.
# The picture goes in the same folder as the two PDFs, as a short name: a folder of its own came
# up with no rows at all in the last run, and a row that is not there cannot be hovered.
Copy-Item (Join-Path $tall 'tall.png') (Join-Path $cardpdf 'c-tall.png') -Force
Log 'the tall picture is in the PDF folder as c-tall.png'

$n = Start-Arke $cardpdf $false
Start-Sleep 3
FastShot $n.window 'p55-image-card-before'
$irow = RowPoint $n.window 'c-tall.png'
if ($null -eq $irow) { throw 'the tall picture has no row in the list' }
$nf = [W]::Frame($n.window)
[W]::MoveTo([int]($nf.l + ($nf.r - $nf.l) * 0.80), [int]($nf.t + ($nf.b - $nf.t) * 0.40))
Start-Sleep 1
[W]::MoveTo($irow.x, $irow.y)
Start-Sleep 4
FastShot $n.window 'p56-image-card-open'
foreach ($step in @(@(30, 10), @(70, 30), @(140, 60), @(220, 90))) {
  [W]::MoveTo($irow.x + $step[0], $irow.y + $step[1])
  Start-Sleep -Milliseconds 400
}
Start-Sleep 3
FastShot $n.window 'p57-image-card-pointer-inside'
[W]::MoveTo([int]($nf.l + ($nf.r - $nf.l) * 0.94), [int]($nf.t + ($nf.b - $nf.t) * 0.94))
Start-Sleep 3
FastShot $n.window 'p58-image-card-closed'
Stop-Process -Id $n.proc.Id -Force
Start-Sleep 2



# Space belongs to the file list, not to the browser page: the list is given the focus through
# the accessibility tree, not by a click - a click on the row that is already selected opens its
# rename box, and the Space that follows renames the file.
function ListPoint($window) {
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
  $cond = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
    [System.Windows.Automation.ControlType]::List)
  $list = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
  if ($null -eq $list) {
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

# ── His case: a hover card up on a PDF, then Quick Look opened over it
# The state that shipped him a browser window he could not click away: the card's page surface
# standing over Quick Look's own card. Nothing of the browser may be left on top here.
$m = Start-Arke $cardpdf $false
[W]::SetForegroundWindow($m.window) | Out-Null
Start-Sleep 3
$mf = [W]::Frame($m.window)
[W]::MoveTo([int]($mf.l + ($mf.r - $mf.l) * 0.80), [int]($mf.t + ($mf.b - $mf.t) * 0.40))
Start-Sleep 1
$mrow = RowPoint $m.window 'a-twelve.pdf'
if ($null -ne $mrow) {
  [W]::MoveTo($mrow.x, $mrow.y)
  Start-Sleep 4
  FastShot $m.window 'p60-card-up-then-quicklook'
}
ListPoint $m.window
[W]::Key(0x20)
Start-Sleep 4
FastShot $m.window 'p61-quicklook-over-card'
[W]::Key(0x1B)
Start-Sleep 3
FastShot $m.window 'p62-after-escape'
ListPoint $m.window
[W]::Key(0x20)
Start-Sleep 3
FastShot $m.window 'p63-quicklook-again'
[W]::Key(0x74)
Start-Sleep 3
FastShot $m.window 'p64-after-f5'
ListPoint $m.window
[W]::Key(0x20)
Start-Sleep 3
FastShot $m.window 'p65-quicklook-for-pin'
[W]::Key(0x1B)
Start-Sleep 2
Stop-Process -Id $m.proc.Id -Force
Start-Sleep 2

# ── A file Windows' own engine refuses: the second engine is fetched, once ──────────────────────
# VP9 in Matroska is not something the media engine on Server 2022 plays, which is exactly the
# case the download exists for: the pane says where the component is, then the file plays.
$extra = Join-Path $root 'extra'
New-Item -ItemType Directory -Force $extra | Out-Null
& ffmpeg -y -loglevel error -f lavfi -i 'testsrc=size=1280x720:rate=30' -t 12 -c:v libvpx-vp9 -pix_fmt yuv420p (Join-Path $extra 'a-refused.mkv')
if ($LASTEXITCODE -ne 0) { throw 'ffmpeg did not write the refused test clip' }
Log 'refused clip written (VP9 in Matroska)'

$x = Start-Arke $extra $false
# Quick Look is where the file is handed to the video host, so it is where the second engine is
# asked for.
[W]::Key(0x20)
Start-Sleep 1
FastShot $x.window 'p40-extra-fetching'
Start-Sleep 4
FastShot $x.window 'p40b-extra-fetching-later'
# 49 MB from the project's own release: long enough to land and start playing.
Start-Sleep 40
FastShot $x.window 'p41-extra-playing'
Stop-Process -Id $x.proc.Id -Force
Start-Sleep 2

# The fetch that cannot arrive: pointed at a file that is not there, the pane has to say so.
$env:ARKE_MPV_URL = 'https://github.com/ahragab89/Arke/releases/download/mpv-20261210/not-here.zip'
$f = Start-Arke $extra $false
[W]::Key(0x20)
Start-Sleep 10
FastShot $f.window 'p42-extra-failed'
Remove-Item Env:\ARKE_MPV_URL -ErrorAction SilentlyContinue
Log 'extra engine shots done'
Stop-Process -Id $f.proc.Id -Force
Start-Sleep 2

# ── What the app itself said ────────────────────────────────────────────────────────────────────
# The stderr of every run goes back with the shots: a refused file, a fetch that failed and the
# second engine starting all say so there, and a picture alone cannot always tell why.
$i = 0
foreach ($log in $script:logs) {
  if (Test-Path $log) {
    $i++
    Copy-Item $log (Join-Path $out ("app-{0:D2}.log" -f $i))
    if (Test-Path "$log.out") { Copy-Item "$log.out" (Join-Path $out ("app-{0:D2}.out" -f $i)) }
  }
}
Log "app logs collected: $i"

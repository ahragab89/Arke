# Starts a built Arke (target\debug\arke.exe) on folders of numbered PDFs and screenshots the
# window, so the page-to-half assignment of a two-page view can be seen instead of argued from the
# code: the first spread, the spread after one Right press, after two, single-page mode, and the
# last spread of an even page count, of an odd one, and of a 334-page book. A Word document is
# opened in the pane at the end. Used by pdf-spread-shots.yml.
$ErrorActionPreference = 'Stop'
$out = Join-Path $PWD 'shots'
New-Item -ItemType Directory -Force $out | Out-Null
function Log($m) { Write-Host $m; Add-Content "$out\log.txt" $m }
$build = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').CurrentBuild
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
  python tools/make-test-pdf.py $pages (Join-Path $dir 'numbers.pdf')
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

function Start-Arke([string] $folder, [bool] $single) {
  $dir = Join-Path $env:RUNNER_TEMP ("arke-profile-" + [guid]::NewGuid().ToString('N'))
  New-Item -ItemType Directory -Force "$dir\Roaming\Arke", "$dir\Local" | Out-Null
  $settings = @{ whats_new_auto = $false; keep_running = $false; update_auto = $false
    open_folders_in_arke = $false; welcome_seen = $true; theme = 'light'
    preview_pane = $true; preview_on_select = $true; pdf_single_page = $single
    window = @{ x = 40; y = 30; width = 1400; height = 920; maximized = $false } }
  [IO.File]::WriteAllText("$dir\Roaming\Arke\settings.json", ($settings | ConvertTo-Json -Depth 4))
  $env:APPDATA = "$dir\Roaming"; $env:LOCALAPPDATA = "$dir\Local"
  $env:ARKE_NO_FOLDER_HANDLER = '1'; $env:ARKE_UNINSTALL_SANDBOX = '1'
  $proc = Start-Process (Join-Path $PWD 'target\debug\arke.exe') $folder -PassThru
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
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  $f = [W]::Frame($window); $pad = 24
  $width = $f.r - $f.l + 2 * $pad; $height = $f.b - $f.t + 2 * $pad
  $bmp = New-Object Drawing.Bitmap $width, $height; $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($f.l - $pad, $f.t - $pad, 0, 0, $bmp.Size); $bmp.Save("$out\$name.png")
  $g.Dispose(); $bmp.Dispose()
  Log "shot $name ($width x $height)"
}

function Press($window, [byte] $vk, [string] $name) {
  [W]::SetForegroundWindow($window) | Out-Null
  Start-Sleep 1
  [W]::Key($vk)
  Start-Sleep 2
  Shot $window $name
}

$VK_RIGHT = 0x27; $VK_END = 0x23

# Two pages at a time, twelve pages: (1,2), then (3,4), then (5,6).
$a = Start-Arke $twelve $false
Shot $a.window '1-spread-open'
Press $a.window $VK_RIGHT '2-spread-after-one-next'
Press $a.window $VK_RIGHT '3-spread-after-two-next'
Stop-Process -Id $a.proc.Id -Force

# One page at a time: the same document, page 1 alone.
$b = Start-Arke $twelve $true
Shot $b.window '4-single-page'
Stop-Process -Id $b.proc.Id -Force

# The last spread: an even page count ends on a full spread, an odd one leaves the last page on
# the right, and the 334-page book ends on 333 right, 334 left.
$c = Start-Arke $even $false
Press $c.window $VK_END '5-last-spread-even-4'
Stop-Process -Id $c.proc.Id -Force
$d = Start-Arke $odd $false
Press $d.window $VK_END '6-last-spread-odd-5'
Stop-Process -Id $d.proc.Id -Force
$e = Start-Arke $book $false
Press $e.window $VK_END '7-last-spread-334'
Stop-Process -Id $e.proc.Id -Force

# A Word document in the pane, which is where the pencil that edits its text lives.
$f = Start-Arke $word $false
Shot $f.window '8-word-in-pane'
Stop-Process -Id $f.proc.Id -Force

Log 'done'

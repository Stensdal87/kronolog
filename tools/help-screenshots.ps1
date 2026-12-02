# Takes the screenshots for the help window (assets/help/<lang>/<scene>.png).
# Needs a debug build (`cargo build`); each scene starts a fresh test copy
# (KRONOLOG_DATA_DIR in a temp folder) with made-up data, see src/app/demo.rs.
# Windows only. Usage: powershell -File tools\help-screenshots.ps1 [-Scenes start,bar] [-Langs da]
param(
    [string[]]$Scenes = @('start', 'move', 'call', 'history', 'week', 'lists', 'export', 'bar', 'shortcuts', 'away', 'breathing'),
    [string[]]$Langs = @('da', 'en'),
    [string]$Exe = (Join-Path $PSScriptRoot '..\target\debug\kronolog.exe'),
    [int]$WaitSeconds = 4
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -Name W -Namespace HelpShots -MemberDefinition @'
public delegate bool EnumProc(System.IntPtr h, System.IntPtr l);
[DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, System.IntPtr l);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr h, out uint pid);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(System.IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(System.IntPtr h, int attr, out RC r, int size);
[DllImport("user32.dll")] public static extern System.IntPtr SetProcessDpiAwarenessContext(System.IntPtr v);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(System.IntPtr h);
public struct RC { public int L, T, R, B; }
'@
[HelpShots.W]::SetProcessDpiAwarenessContext([IntPtr]-4) | Out-Null

# The scene's window: the main window, or the extra window for some scenes.
$extra = @{ lists = 'Nordlys'; breathing = '' }

function Get-Windows([int]$ProcessId) {
    $found = New-Object System.Collections.ArrayList
    $cb = [HelpShots.W+EnumProc]{ param($h, $l)
        $p = 0; [HelpShots.W]::GetWindowThreadProcessId($h, [ref]$p) | Out-Null
        if ($p -eq $ProcessId -and [HelpShots.W]::IsWindowVisible($h)) { [void]$found.Add($h) }
        $true }
    [HelpShots.W]::EnumWindows($cb, [IntPtr]::Zero) | Out-Null
    foreach ($h in $found) {
        $sb = New-Object Text.StringBuilder 256; [HelpShots.W]::GetWindowText($h, $sb, 256) | Out-Null
        # The visible frame without the invisible resize border (DWMWA_EXTENDED_FRAME_BOUNDS).
        $r = New-Object HelpShots.W+RC
        [HelpShots.W]::DwmGetWindowAttribute($h, 9, [ref]$r, 16) | Out-Null
        [pscustomobject]@{ Handle = $h; Title = $sb.ToString(); Rect = $r }
    }
}

foreach ($lang in $Langs) {
    $outDir = Join-Path $PSScriptRoot "..\assets\help\$lang"
    New-Item -ItemType Directory -Force $outDir | Out-Null
    foreach ($scene in $Scenes) {
        $data = Join-Path $env:TEMP "kronolog-help-$lang-$scene"
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
        New-Item -ItemType Directory $data | Out-Null
        $env:KRONOLOG_DATA_DIR = $data
        $env:KRONOLOG_DEMO = $scene
        $env:KRONOLOG_DEMO_LANG = $lang
        $p = Start-Process -FilePath $Exe -PassThru
        $wait = if ($scene -eq 'breathing') { $WaitSeconds + 5 } else { $WaitSeconds }
        Start-Sleep -Seconds $wait
        $windows = @(Get-Windows $p.Id | Where-Object { ($_.Rect.R - $_.Rect.L) -gt 20 -and ($_.Rect.B - $_.Rect.T) -gt 20 })
        $window = if ($extra.ContainsKey($scene)) {
            $windows | Where-Object { $_.Title -ne 'KronoLog' } | Select-Object -First 1
        } else {
            $windows | Where-Object { $_.Title -eq 'KronoLog' } | Select-Object -First 1
        }
        if (-not $window) { Write-Warning "$lang/${scene}: window not found"; Stop-Process -Id $p.Id; continue }
        [HelpShots.W]::SetForegroundWindow($window.Handle) | Out-Null
        Start-Sleep -Milliseconds 400
        $r = $window.Rect
        $bmp = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
        $g = [Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
        $out = Join-Path $outDir "$scene.png"
        $bmp.Save($out, [Drawing.Imaging.ImageFormat]::Png)
        $g.Dispose(); $bmp.Dispose()
        "{0}  {1} x {2}  '{3}'" -f (Resolve-Path $out), ($r.R - $r.L), ($r.B - $r.T), $window.Title
        Stop-Process -Id $p.Id
        Start-Sleep -Milliseconds 500
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
    }
}
Remove-Item Env:KRONOLOG_DEMO, Env:KRONOLOG_DEMO_LANG, Env:KRONOLOG_DATA_DIR -ErrorAction SilentlyContinue

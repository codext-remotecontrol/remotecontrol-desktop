# What the tests of the Windows service share. They need an administrator and a throwaway computer.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

$name = 'RemoteControlService'
$base = Join-Path $env:ProgramFiles 'RemoteControl Service'
$exe = Join-Path $base 'remotecontrol.exe'
$state = Join-Path $base 'state'
$policies = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System'

Add-Type -AssemblyName System.Drawing.Common
Add-Type -Name Wts -Namespace Rc -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint WTSGetActiveConsoleSessionId();'

function Step($title) { Write-Host "`n== $title" }
function Assert($what, $ok) {
  if (-not $ok) { throw "FAILED: $what" }
  Write-Host "  ok: $what"
}
function Until($what, $seconds, [scriptblock]$test) {
  $watch = [Diagnostics.Stopwatch]::StartNew()
  while ($watch.Elapsed.TotalSeconds -lt $seconds) {
    $r = & $test
    if ($r) { Write-Host ("  ok: {0} ({1:n1} s)" -f $what, $watch.Elapsed.TotalSeconds); return $r }
    Start-Sleep -Milliseconds 100
  }
  throw "FAILED: $what, not within $seconds s"
}
function Service { Get-CimInstance Win32_Service -Filter "Name='$name'" }
function Hosts { Get-CimInstance Win32_Process -Filter "Name='remotecontrol.exe'" | Where-Object CommandLine -Match '--login-host' }
function Console { [Rc.Wts]::WTSGetActiveConsoleSessionId() }
function Lock { rundll32.exe user32.dll,LockWorkStation }

# Shows a sign-in screen in a new session on the console.
function Switch-User {
  # Or Windows signs in again at once.
  Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon' AutoAdminLogon '0'
  $script:mine = (Get-Process -Id $PID).SessionId
  tsdiscon $mine
  Until 'another session on the console' 20 { $c = Console; $c -ne $mine -and $c -ne [uint32]::MaxValue } | Out-Null
}
# Back to the session this runs in, without its password.
function Switch-Back {
  $action = New-ScheduledTaskAction -Execute tscon.exe -Argument "$mine /dest:console"
  Register-ScheduledTask rcback -Action $action -User SYSTEM -RunLevel Highest -Force | Out-Null
  Start-ScheduledTask rcback
  Until 'our session is on the console' 15 { (Console) -eq $mine } | Out-Null
}

# Part of the picture (fractions of its width and height) that differs between two files, from 0 to 1.
function Difference($file, $other, $left = 0, $top = 0, $right = 1, $bottom = 1) {
  $a = [Drawing.Bitmap]::new($file); $b = [Drawing.Bitmap]::new($other)
  try {
    if ($a.Size -ne $b.Size) { return 1 }
    $all = 0; $changed = 0
    for ($y = [int]($a.Height * $top); $y -lt $a.Height * $bottom; $y += 4) {
      for ($x = [int]($a.Width * $left); $x -lt $a.Width * $right; $x += 4) {
        $p = $a.GetPixel($x, $y); $q = $b.GetPixel($x, $y)
        $all++
        # Video is not exact.
        if ([Math]::Abs($p.R - $q.R) + [Math]::Abs($p.G - $q.G) + [Math]::Abs($p.B - $q.B) -gt 48) { $changed++ }
      }
    }
    $changed / $all
  } finally { $a.Dispose(); $b.Dispose() }
}

function Show-State($problem) {
  Write-Host "::error::$problem"
  Write-Host $problem.ScriptStackTrace
  Get-Content "$state\log.txt" -Tail 60 -ErrorAction Ignore | Write-Host
  Get-Content "$state\probe.txt", "$base\status.json", "$base\install.json" -ErrorAction Ignore | Write-Host
  Service | Format-List Name, State, StartMode, ProcessId, ExitCode, ServiceSpecificExitCode | Out-String | Write-Host
  Get-CimInstance Win32_Process -Filter "Name='remotecontrol.exe'" | Format-Table ProcessId, SessionId, CommandLine | Out-String | Write-Host
  query user
}

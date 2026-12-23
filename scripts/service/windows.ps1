# End-to-end test of the Windows service with crates/rc-service/examples/service_probe.rs standing in for the app.
# Run as an administrator on a throwaway computer: it locks and disconnects the session on the console, adds a user
# and trusts a test certificate.
#
#   pwsh scripts/service/windows.ps1 -Probe <service_probe.exe, 2.1.0> -Update <the same, 2.2.0> -Out <folder>
param([Parameter(Mandatory)][string]$Probe, [Parameter(Mandatory)][string]$Update, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

$name = 'RemoteControlService'
$base = Join-Path $env:ProgramFiles 'RemoteControl Service'
$exe = Join-Path $base 'remotecontrol.exe'
$state = Join-Path $base 'state'
$policies = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System'
$public = 'C:\rcprobe'
New-Item -ItemType Directory -Force $Out, $public | Out-Null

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
# What the running host last wrote.
function Report {
  $h = @(Hosts)
  if ($h.Count -ne 1) { return }
  try { $r = Get-Content "$state\probe.txt" -Raw | ConvertFrom-Json } catch { return }
  if ($r.pid -eq $h[0].ProcessId) { $r }
}
function Console { (Add-Type -PassThru -Name Wts -Namespace Rc -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint WTSGetActiveConsoleSessionId();')::WTSGetActiveConsoleSessionId() }
function Lock { rundll32.exe user32.dll,LockWorkStation }
function Session { & $Probe session }
function Value { (Get-ItemProperty $policies).SoftwareSASGeneration }
function Goodbye($id) { Until "host $id said goodbye" 2 { (Get-Content "$state\goodbye.txt" -ErrorAction Ignore) -eq "$id" } | Out-Null }

# Runs a script block as an ordinary user and returns what it wrote as JSON.
function As-User([string]$body) {
  Remove-Item "$public\out.json" -ErrorAction Ignore
  Set-Content "$public\run.ps1" "`$ErrorActionPreference='Stop'; `$r = & { $body }; `$r | ConvertTo-Json | Set-Content $public\out.new; Rename-Item $public\out.new out.json"
  Start-Process powershell.exe -Credential $credential -WorkingDirectory C:\ -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "$public\run.ps1"
  Until 'ran as an ordinary user' 60 { Test-Path "$public\out.json" } | Out-Null
  Get-Content "$public\out.json" -Raw | ConvertFrom-Json
}
function Screenshot($file) {
  New-Item "$state\do-screenshot" -Force | Out-Null
  Until "screenshot $file" 10 { (Test-Path "$state\screenshot.bmp") -and -not (Test-Path "$state\do-screenshot") } | Out-Null
  Start-Sleep -Milliseconds 300
  Add-Type -AssemblyName System.Drawing.Common
  $image = [Drawing.Bitmap]::new("$state\screenshot.bmp")
  $image.Save("$Out\$file.png", [Drawing.Imaging.ImageFormat]::Png)
  $colors = for ($y = 0; $y -lt $image.Height; $y += 8) { for ($x = 0; $x -lt $image.Width; $x += 8) { $image.GetPixel($x, $y).ToArgb() } }
  $image.Dispose()
  Remove-Item "$state\screenshot.bmp"
  , $colors
}

try {
  Step 'This computer'
  query user
  Write-Host "console session $(Console), UAC $((Get-ItemProperty $policies).EnableLUA), SoftwareSASGeneration '$(Value)'"
  $policy = Value
  $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
  $password = ConvertTo-SecureString "Rc1!$([guid]::NewGuid())" -AsPlainText -Force
  $user = New-LocalUser rcprobe -Password $password
  Add-LocalGroupMember -SID S-1-5-32-545 -Member rcprobe -ErrorAction Ignore
  $credential = [pscredential]::new('rcprobe', $password)
  icacls $public /grant 'rcprobe:(OI)(CI)M' | Out-Null
  Copy-Item $Probe "$public\probe.exe"
  Assert 'not installed yet' ((& $Probe status) -eq 'Off')
  Assert 'the app may use this session' ((Session) -eq 'Active')

  Step 'Install'
  $log = & $Probe install
  Assert "installs $log" ($LASTEXITCODE -eq 0)
  $service = Service
  Assert "runs as $($service.StartName)" ($service.StartName -eq 'LocalSystem' -and $service.State -eq 'Running' -and $service.StartMode -eq 'Auto')
  Assert "command line $($service.PathName)" ($service.PathName -eq "`"$exe`" --service")
  Assert 'display name' ($service.DisplayName -eq 'RemoteControl')
  $failure = (sc.exe qfailure $name) -join ' '
  Assert 'restarts after 1, 1 and 5 seconds' ($failure -match 'Delay = 1000 .*Delay = 1000 .*Delay = 5000 ')
  Assert 'also when it ends with an error' (((sc.exe qfailureflag $name) -join ' ') -match 'TRUE')
  Assert 'Ctrl+Alt+Del is allowed for services' ($null -ne $policy -or (Value) -eq 1)
  $first = Get-Content "$base\install.json" | ConvertFrom-Json
  Assert 'install.json' ($first.owner -eq $me -and $first.version -eq '2.1.0')
  Write-Host "  $(& $Probe status)"

  Step 'Access rights'
  foreach ($path in $base, $state, "$base\inbox", "$base\key", $exe) { icacls $path | Where-Object { $_ -and $_ -notmatch 'Successfully' } }
  $rights = As-User @"
    `$b = '$base'
    function Can([scriptblock]`$do) { try { & `$do | Out-Null; `$true } catch { `$false } }
    @{
      admin     = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')
      install   = Can { [IO.File]::ReadAllText("`$b\install.json") }
      key       = Can { [IO.File]::ReadAllBytes("`$b\key") }
      state     = Can { [IO.Directory]::GetFiles("`$b\state") }
      inbox     = Can { [IO.Directory]::GetFiles("`$b\inbox") }
      inboxNew  = Can { [IO.File]::WriteAllText("`$b\inbox\x", 'x') }
      exe       = Can { [IO.File]::Open("`$b\remotecontrol.exe", 'Open', 'Write', 'ReadWrite').Close() }
      exeDelete = Can { [IO.File]::Delete("`$b\remotecontrol.exe") }
      new       = Can { [IO.File]::WriteAllText("`$b\version.dll", 'x') }
      rename    = Can { [IO.Directory]::Move(`$b, "`$b 2") }
      run       = (& "`$b\remotecontrol.exe" session) -join ''
      status    = (& "`$b\remotecontrol.exe" status) -join ''
    }
"@
  $rights | Format-List | Out-String | Write-Host
  Assert 'an ordinary user can read install.json and run the copy' ($rights.install -and $rights.run -and -not $rights.admin)
  Assert 'an ordinary user cannot read the key, state or inbox' (-not ($rights.key -or $rights.state -or $rights.inbox))
  Assert 'an ordinary user cannot change anything' (-not ($rights.exe -or $rights.exeDelete -or $rights.new -or $rights.rename -or $rights.inboxNew))
  Assert 'an ordinary user sees that it belongs to someone else' ($rights.status -match 'foreign: true')

  Step 'Nobody hosts while the user works'
  & $Probe publish $Probe
  Assert 'published' ($LASTEXITCODE -eq 0)
  Start-Sleep 6
  Assert 'no host' (-not (Hosts))

  Step 'Locked'
  Lock
  $r = Until 'host' 15 { Report }
  Write-Host "  $($r | ConvertTo-Json -Compress)"
  Assert "in the console session $(Console)" ($r.session -eq (Console))
  Assert 'as SYSTEM' ($r.user -eq 'SYSTEM')
  Until 'on the lock screen' 10 { (Report).desktop -eq 'Winlogon' } | Out-Null
  Assert 'reads the settings the app published' ($r.device -eq '123456789')
  Assert 'the app leaves it to the host' ((Session) -eq 'LoginScreen')
  Assert 'everyone sees that it is online' ((Get-Content "$base\status.json" | ConvertFrom-Json).online)

  Step 'Ctrl+Alt+Del'
  Start-Sleep 2
  $before = Screenshot 'locked'
  New-Item "$state\do-secure-attention" -Force | Out-Null
  Until 'the service was asked' 5 { (Report).secureAttention -eq 'Ok(())' } | Out-Null
  Start-Sleep 3
  $after = Screenshot 'locked-after-ctrl-alt-del'
  $changed = 0
  for ($i = 0; $i -lt $before.Count; $i++) { if ($before[$i] -ne $after[$i]) { $changed++ } }
  Assert ("the lock screen asks for the password, {0:p0} of the picture changed" -f ($changed / $before.Count)) ($changed -gt $before.Count / 2)

  Step 'A host that crashes starts again'
  $old = (Hosts).ProcessId
  taskkill /F /PID $old | Out-Null
  Until 'another host' 10 { $r = Report; if ($r -and $r.pid -ne $old) { $r } } | Out-Null

  Step 'A service that crashes takes its host along and starts again'
  $old = (Hosts).ProcessId
  taskkill /F /PID (Service).ProcessId | Out-Null
  Until 'its host is gone' 2 { -not (Get-Process -Id $old -ErrorAction Ignore) } | Out-Null
  Until 'another host' 15 { $r = Report; if ($r -and $r.pid -ne $old) { $r } } | Out-Null

  Step 'Stopping the service'
  $old = (Hosts).ProcessId
  Stop-Service $name
  Assert 'no host' (-not (Hosts))
  Goodbye $old

  Step 'Updates'
  New-Item -ItemType Directory -Force "$public\app" | Out-Null
  $app = "$public\app\remotecontrol.exe"
  function Certificate($subject) {
    $c = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject -CertStoreLocation Cert:\LocalMachine\My
    $root = [Security.Cryptography.X509Certificates.X509Store]::new('Root', 'LocalMachine')
    $root.Open('ReadWrite'); $root.Add($c); $root.Close()
    $c
  }
  function Offer([string]$why) {
    & $Probe publish $app
    Remove-Item "$state\log.txt"
    Restart-Service $name
    $r = Until 'host' 15 { Report }
    Get-Content "$state\log.txt" | Write-Host
    Assert "refused: $why" ($r.version -eq '2.1.0' -and (Get-Content "$state\log.txt" -Raw) -match "staying on 2.1.0: .*$why")
    Assert 'the copy is the same' ((Get-FileHash $exe).Hash -eq (Get-FileHash $Probe).Hash)
    Assert 'nothing is left behind' (-not (Test-Path "$state\new.exe") -and -not (Test-Path "$base\new.exe"))
  }
  Copy-Item $Update $app
  Offer 'signature'
  Set-AuthenticodeSignature $app (Certificate 'CN=Codext GmbH Test') | Out-Null
  Offer 'signed by Codext GmbH Test'
  Copy-Item $Update $app -Force
  $signed = Set-AuthenticodeSignature $app (Certificate 'O=Codext, CN=Codext GmbH')
  Assert "signed: $($signed.Status)" ($signed.Status -eq 'Valid')
  & $Probe publish $app
  Restart-Service $name
  $r = Until 'the host of the new version' 20 { $r = Report; if ($r.version -eq '2.2.0') { $r } }
  Assert 'the copy is the new one' ((Get-FileHash $exe).Hash -eq (Get-FileHash $app).Hash)
  Assert 'install.json' ((Get-Content "$base\install.json" | ConvertFrom-Json).version -eq '2.2.0')
  Assert 'the service runs the new copy' ((Service).State -eq 'Running' -and (Get-Process -Id (Service).ProcessId).Path -eq $exe)
  Until 'the old copy is gone' 5 { -not (Get-ChildItem $base -Filter 'old-*') } | Out-Null
  Get-Content "$state\log.txt" -Tail 12 | Write-Host

  Step 'Switching users: a sign-in screen in another session'
  $mine = (Get-Process -Id $PID).SessionId
  # Or Windows signs in again at once.
  Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon' AutoAdminLogon '0'
  tsdiscon $mine
  Until 'another session on the console' 20 { $c = Console; $c -ne $mine -and $c -ne [uint32]::MaxValue } | Out-Null
  $r = Until 'host at the sign-in screen' 20 { $r = Report; if ($r.session -eq (Console)) { $r } }
  Write-Host "  $($r | ConvertTo-Json -Compress)"
  query user
  Until 'on the sign-in screen' 10 { (Report).desktop -eq 'Winlogon' } | Out-Null
  Assert 'the app leaves it to the host' ((Session) -eq 'LoginScreen')
  $seen = As-User "& $public\probe.exe session"
  Assert "also without administrator rights: $seen" ($seen -eq 'LoginScreen')
  Start-Sleep 2
  Screenshot 'sign-in' | Out-Null

  Step 'Back on the desktop'
  $old = (Hosts).ProcessId
  $task = New-ScheduledTaskAction -Execute tscon.exe -Argument "$mine /dest:console"
  Register-ScheduledTask rcprobe -Action $task -User SYSTEM -RunLevel Highest -Force | Out-Null
  Start-ScheduledTask rcprobe
  Until 'our session is on the console' 15 { (Console) -eq $mine } | Out-Null
  query user
  Until 'the app may use this session' 10 { (Session) -eq 'Active' } | Out-Null
  Until 'no host' 10 { -not (Hosts) } | Out-Null

  Step 'Install again, for another user'
  Lock
  Until 'host' 15 { Report } | Out-Null
  $run = Start-Process $Probe -ArgumentList '--service-install', $user.SID.Value -Wait -PassThru
  Assert 'installs over the running service' ($run.ExitCode -eq 0 -and (Service).State -eq 'Running')
  $second = Get-Content "$base\install.json" | ConvertFrom-Json
  Assert 'the key stays' ($second.publicKey -eq $first.publicKey -and $second.owner -eq $user.SID.Value -and $second.version -eq '2.1.0')
  Assert 'the settings of the owner before are gone' (-not (Test-Path "$base\inbox\config.sealed"))
  Assert 'only the owner publishes' (((& $Probe publish $Probe) -join '') -match 'another user')
  $r = As-User "& $public\probe.exe publish $public\probe.exe; & $public\probe.exe publish $public\probe.exe; `$LASTEXITCODE; & $public\probe.exe status"
  Assert "the ordinary user owns it now: $r" ($r[0] -eq 0 -and $r[1] -match 'foreign: false')
  Restart-Service $name
  Until 'the host reads the settings of the ordinary user' 15 { (Report).device -eq '123456789' } | Out-Null

  Step 'Install again, for the same user'
  function Again {
    $run = Start-Process $Probe -ArgumentList '--service-install', $user.SID.Value -Wait -PassThru
    Assert 'installs' ($run.ExitCode -eq 0)
  }
  Again
  Until 'the host still has the settings' 15 { (Report).device -eq '123456789' } | Out-Null
  # The user can turn an empty folder of theirs into a link.
  New-Item -ItemType Directory "$public\victim" | Out-Null
  $rights = (Get-Acl "$public\victim").Sddl
  Remove-Item "$base\inbox" -Recurse
  New-Item -ItemType Junction "$base\inbox" -Target "$public\victim" | Out-Null
  Again
  Assert 'a linked inbox is replaced' (-not (Get-Item "$base\inbox").LinkType)
  Assert 'what it led to is untouched' ((Get-Acl "$public\victim").Sddl -eq $rights)

  Step 'Uninstall'
  & $Probe uninstall
  Assert 'uninstalls' ($LASTEXITCODE -eq 0)
  Assert 'no service' (-not (Service))
  Assert 'no processes' (-not (Get-Process remotecontrol -ErrorAction Ignore))
  Assert 'no folder' (-not (Test-Path $base))
  Assert 'the policy is as it was' ((Value) -eq $policy)
  Assert 'off' ((& $Probe status) -eq 'Off')
  & $Probe uninstall
  Assert 'twice does no harm' ($LASTEXITCODE -eq 0)

  Step 'Failures tell why'
  New-Item -ItemType Directory $base | Out-Null
  Set-Content $state 'in the way'
  $said = & $Probe install
  Assert "install fails: $said" ($LASTEXITCODE -ne 0 -and $said -match 'RemoteControl Service.*state: ')
  Remove-Item $base -Recurse
  Write-Host "`nall passed"
  exit 0
} catch {
  Write-Host "::error::$_"
  Write-Host $_.ScriptStackTrace
  Get-Content "$state\log.txt" -Tail 60 -ErrorAction Ignore | Write-Host
  Get-Content "$state\probe.txt", "$base\error.txt" -ErrorAction Ignore | Write-Host
  Service | Format-List Name, State, ProcessId, ExitCode, ServiceSpecificExitCode | Out-String | Write-Host
  Get-CimInstance Win32_Process -Filter "Name='remotecontrol.exe'" | Format-Table ProcessId, SessionId, CommandLine | Out-String | Write-Host
  query user
  exit 1
}

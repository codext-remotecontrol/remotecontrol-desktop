# The real app at the lock and sign-in screen of Windows: turns the service on in the app, looks at the lock screen with
# a viewer through a relay on this computer, and signs in there by typing the password.
# Run as an administrator on a throwaway computer: it changes this user's password and locks the session.
#
#   pwsh scripts/service/windows-app.ps1 -Bin <folder with remotecontrol.exe, rc-cli.exe, rc-relay.exe> -Out <folder>
param([Parameter(Mandatory)][string]$Bin, [Parameter(Mandatory)][string]$Out)
. "$PSScriptRoot/windows-lib.ps1"

$app = Join-Path $Bin 'remotecontrol.exe'
$relay = 'ws://127.0.0.1:8080'
New-Item -ItemType Directory -Force $Out | Out-Null

# Runs one of the app's commands like its window does.
function App($command, $arguments = @{}) {
  $page = Invoke-RestMethod http://127.0.0.1:9333/json | ForEach-Object { $_ } | Where-Object { $_.type -eq 'page' -and $_.url -match 'tauri\.localhost' } | Select-Object -First 1
  $call = "window.__TAURI_INTERNALS__.invoke('$command', $($arguments | ConvertTo-Json -Compress)).then(v => JSON.stringify({ value: v ?? null }), e => JSON.stringify({ error: e }))"
  $request = @{ id = 1; method = 'Runtime.evaluate'; params = @{ expression = $call; awaitPromise = $true } } | ConvertTo-Json -Compress -Depth 5
  $socket = [Net.WebSockets.ClientWebSocket]::new()
  $never = [Threading.CancellationToken]::None
  try {
    $socket.ConnectAsync($page.webSocketDebuggerUrl, $never).Wait()
    $socket.SendAsync([ArraySegment[byte]]::new([Text.Encoding]::UTF8.GetBytes($request)), 'Text', $true, $never).Wait()
    $buffer = [byte[]]::new(65536); $answer = [IO.MemoryStream]::new()
    do {
      $part = $socket.ReceiveAsync([ArraySegment[byte]]::new($buffer), $never).Result
      $answer.Write($buffer, 0, $part.Count)
    } until ($part.EndOfMessage)
  } finally { $socket.Dispose() }
  $result = ([Text.Encoding]::UTF8.GetString($answer.ToArray()) | ConvertFrom-Json).result.result.value | ConvertFrom-Json
  if ($result.error) { throw "the app: $command`: $($result.error | ConvertTo-Json -Compress)" }
  $result.value
}
function App-State { try { App 'app_state' } catch { $script:trouble = $_ } }

# A viewer; its result, with its last picture in $Out\<name>.png.
function View($name, [string[]]$more, $key = $password) {
  $env:RC_PASSWORD = $key
  $json = & $cli connect $id --relay $relay --synthetic --frames 1 --timeout 30 --wait-online 20 --json --screenshot "$Out\$name.png" @more 2>"$Out\$name.log"
  $r = $json | ConvertFrom-Json
  Write-Host "  $name`: ok=$($r.ok) $($r.frames) frames, $($r.path), $($r.encoder), $($r.video -join 'x'), $($r.error)"
  $r
}
function See($name, [string[]]$more) {
  $r = View $name $more
  if (-not $r.ok) { Get-Content "$Out\$name.log" | Write-Host }
  Assert "picture $name" ($r.ok -and $r.connected -and $r.frames -gt 0 -and (Test-Path "$Out\$name.png"))
}
function Changed($name, $from, $least, [double[]]$area = @(0, 0, 1, 1)) {
  $d = Difference "$Out\$from.png" "$Out\$name.png" @area
  Assert ("$name differs from $from`: {0:p1}" -f $d) ($d -gt $least)
}
function Online { try { (Get-Content "$base\status.json" -Raw | ConvertFrom-Json).online } catch { } }

try {
  Step 'The app'
  query user
  # Known, to sign in with it later.
  $account = "Rc1-$([guid]::NewGuid().ToString('N').Substring(0, 12))"
  $password = [guid]::NewGuid().ToString('N')
  Write-Host "::add-mask::$account"
  Write-Host "::add-mask::$password"
  Set-LocalUser $env:USERNAME -Password (ConvertTo-SecureString $account -AsPlainText -Force)
  # Not the app's own copy: that is what the service must not need any more once installed.
  $cli = Join-Path $Bin 'rc-cli.exe'
  Start-Process (Join-Path $Bin 'rc-relay.exe') -ArgumentList '--bind', '127.0.0.1:8080', '--ephemeral' -WindowStyle Hidden -RedirectStandardOutput "$Out\relay.log" -RedirectStandardError "$Out\relay.err"
  $data = "$env:APPDATA\de.codext.remotecontrol"
  New-Item -ItemType Directory -Force $data | Out-Null
  @{ relayUrl = $relay; autoUpdate = $false; language = 'en' } | ConvertTo-Json | Set-Content "$data\settings.json"
  # The environment variable for this does not count for elevated programs.
  $webview = 'HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
  New-Item -Force $webview | Out-Null
  Set-ItemProperty $webview 'remotecontrol.exe' '--remote-debugging-port=9333'
  $env:RUST_LOG = $env:RC_LOG = 'info,rc_engine=debug'
  Start-Process $app -RedirectStandardError "$Out\app.log" -RedirectStandardOutput "$Out\app.out"
  $r = Until 'the app is online' 60 { $r = App-State; if ($r.relay.status -eq 'online') { $r } }
  $id = $r.deviceId
  Write-Host "  version $($r.version)"
  App 'set_permanent_password' @{ password = $password } | Out-Null
  See 'desktop'

  Step 'Turning it on in the app'
  App 'login_screen_enable' | Out-Null
  $r = App-State
  Assert "the app says $($r.loginScreen | ConvertTo-Json -Compress)" ($r.loginScreen.state -eq 'on')
  Assert 'the service runs' ((Service).State -eq 'Running')
  Until 'the app handed over its settings' 5 { Test-Path "$base\inbox\config.sealed" } | Out-Null
  # Its log tells more this way.
  New-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\$name" Environment -PropertyType MultiString -Value 'RUST_LOG=info,rc_engine=debug' | Out-Null
  Restart-Service $name
  Start-Sleep 3
  Assert 'the app still hosts' (-not (Hosts) -and (App-State).relay.status -eq 'online')

  Step 'Locked, with a viewer connected'
  $env:RC_PASSWORD = $password
  $follower = Start-Process $cli -PassThru -WindowStyle Hidden -RedirectStandardOutput "$Out\follow.json" -RedirectStandardError "$Out\follow.log" -ArgumentList 'connect', $id, '--relay', $relay, '--synthetic', '--reconnect', '--frames', '1000000', '--timeout', '25', '--json', '--screenshot', "$Out\follow.png"
  Until 'the viewer sees the desktop' 10 { Select-String -Quiet 'Connected' "$Out\follow.log" } | Out-Null
  Start-Sleep 2
  Lock
  Until 'the login screen host is online' 30 { Online } | Out-Null
  $process = Hosts
  Write-Host "  $($process.CommandLine -replace '[0-9a-f]{32}', '<id>') in session $($process.SessionId)"
  Assert 'the app stepped back' ((App-State).relay.status -ne 'online')
  $follower.WaitForExit(40000) | Out-Null
  Get-Content "$Out\follow.log" | Write-Host
  Changed 'follow' 'desktop' 0.5

  Step 'Seeing the lock screen'
  See 'lock'
  Changed 'lock' 'desktop' 0.5
  See 'lock-relay' '--no-direct'
  Assert 'through the relay' ((Difference "$Out\lock.png" "$Out\lock-relay.png") -lt 0.1)

  Step 'Only with the password, and no files'
  $r = View 'wrong' @() 'not the password'
  Assert 'a wrong password is refused' (-not $r.connected -and $r.error -match 'WrongPassword')
  Set-Content "$Out\upload.txt" 'no'
  $r = View 'upload' '--send-file', "$Out\upload.txt"
  Assert "a file is refused: $($r.files | ConvertTo-Json -Compress)" ($r.connected -and -not $r.ok -and $r.files[0].status -ne 'done')
  Assert 'and did not arrive' (-not (Get-ChildItem C:\Windows\System32\config\systemprofile, C:\Users -Filter upload.txt -Recurse -ErrorAction Ignore))

  Step 'Signing in through the viewer'
  See 'password' '--secure-attention'
  Changed 'password' 'lock' 0.5
  See 'typed' '--type', "wrong`n"
  Changed 'typed' 'password' 0.005 0.25, 0.4, 0.75, 0.8
  # The OK button below "The password is incorrect".
  See 'clicked' '--click', '0.5,0.6875'
  Changed 'clicked' 'typed' 0.005 0.25, 0.4, 0.75, 0.8
  View 'signed-in' '--type', "$account`n" | Out-Null
  Until 'no login screen host' 20 { -not (Hosts) } | Out-Null
  Until 'the app hosts again' 20 { (App-State).relay.status -eq 'online' } | Out-Null
  See 'desktop-again'
  Changed 'desktop-again' 'lock' 0.5
  # It could be another user's desktop.
  Changed 'signed-in' 'desktop-again' 0.5

  Step 'MEASURE'
  foreach ($n in 1..6) {
    Lock
    Until 'the login screen host is online' 30 { Online } | Out-Null
    See "m$n-password" '--secure-attention'
    View "m$n-signed-in" '--type', "$account`n" | Out-Null
    Until 'no login screen host' 20 { -not (Hosts) } | Out-Null
    Until 'the app hosts again' 20 { (App-State).relay.status -eq 'online' } | Out-Null
    Write-Host ("  MEASURED round $n`: {0:p1}" -f (Difference "$Out\desktop-again.png" "$Out\m$n-signed-in.png" 0 0 1 1))
  }

  Step 'The sign-in screen, while users switch'
  Switch-User
  Until 'the login screen host is online' 30 { (Online) -and (Hosts).SessionId -eq (Console) } | Out-Null
  See 'sign-in'
  Changed 'sign-in' 'desktop' 0.5
  Switch-Back
  Until 'no login screen host' 20 { -not (Hosts) } | Out-Null
  Until 'the app hosts again' 20 { (App-State).relay.status -eq 'online' } | Out-Null
  See 'desktop-back'

  Copy-Item "$state\host.log" "$Out\host.log"

  Step 'Turning it off in the app'
  App 'login_screen_disable' | Out-Null
  Assert 'the app says off' ((App-State).loginScreen.state -eq 'off')
  Assert 'nothing left' (-not (Service) -and -not (Test-Path $base) -and -not (Hosts))
  Write-Host "`nall passed"
  exit 0
} catch {
  Copy-Item "$state\host.log" "$Out\host.log" -ErrorAction Ignore
  Show-State $_
  Get-Content "$Out\app.log" -Tail 40 -ErrorAction Ignore | Write-Host
  Write-Host (App-State | ConvertTo-Json -Depth 5)
  if ($trouble) { Write-Host "$trouble" }
  exit 1
}

# The uninstaller of the app takes the service along: runs apps/desktop/src-tauri/windows/hooks.nsh in a small
# installer (windows.nsi). Run as an administrator on a throwaway computer.
param([Parameter(Mandatory)][string]$Probe)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

$base = Join-Path $env:ProgramFiles 'RemoteControl Service'
$app = Join-Path $env:LOCALAPPDATA 'RemoteControlHooks'
$setup = Join-Path $env:TEMP 'hooks-setup.exe'
$hooks = Resolve-Path "$PSScriptRoot/../../apps/desktop/src-tauri/windows/hooks.nsh"

function Assert($what, $ok) {
  if (-not $ok) { throw "FAILED: $what" }
  Write-Host "ok: $what"
}
function Install { Start-Process $setup -ArgumentList '/S' -Wait; Assert 'app installed' (Test-Path "$app\remotecontrol.exe") }
# With _? the uninstaller runs in place, so that it can be waited for.
function Uninstall($flags) { (Start-Process "$app\uninstall.exe" -ArgumentList "/S $flags _?=$app" -Wait -PassThru).ExitCode }
function Service { Get-Service RemoteControlService -ErrorAction Ignore }

& 'C:\Program Files (x86)\NSIS\makensis.exe' /V3 /WX "/DHOOKS=$hooks" "/DPROBE=$(Resolve-Path $Probe)" "/DOUT=$setup" "$PSScriptRoot/windows.nsi"
Assert 'the hooks compile' ($LASTEXITCODE -eq 0)

Install
Assert 'uninstalls without a service' ((Uninstall '') -eq 0 -and -not (Test-Path "$app\remotecontrol.exe"))

Install
& "$app\remotecontrol.exe" install
Assert 'service installed' ((Service).Status -eq 'Running')
Assert 'an update leaves the service alone' ((Uninstall '/UPDATE') -eq 0 -and (Service).Status -eq 'Running')

Install
Copy-Item C:\Windows\System32\whoami.exe "$app\remotecontrol.exe" -Force
Assert 'the app stays when removing the service fails' ((Uninstall '') -ne 0 -and (Test-Path "$app\remotecontrol.exe") -and (Service))

Install
Assert 'uninstalling removes the service' ((Uninstall '') -eq 0 -and -not (Service) -and -not (Test-Path $base))
Assert 'and the app' (-not (Test-Path "$app\remotecontrol.exe"))

# "Prevent sleep" was on when the app was uninstalled.
# /qh: computers without a lid hide the setting.
function Lid { (powercfg /qh SCHEME_CURRENT SUB_BUTTONS LIDACTION | Select-String '0x([0-9a-f]{8})' | Select-Object -Last 2 | ForEach-Object { [int]$_.Matches[0].Groups[1].Value }) -join ' ' }
function SetLid($mains, $battery) {
  powercfg /setacvalueindex SCHEME_CURRENT SUB_BUTTONS LIDACTION $mains
  powercfg /setdcvalueindex SCHEME_CURRENT SUB_BUTTONS LIDACTION $battery
  powercfg /setactive SCHEME_CURRENT
}
$data = Join-Path $env:APPDATA 'RemoteControlHooks.test'
$plan = [regex]::Match((powercfg /getactivescheme), '[0-9a-f-]{36}').Value -replace '-'
function Hold { SetLid 0 0; New-Item $data -ItemType Directory -Force | Out-Null; Set-Content "$data\awake" "$plan 1 2" }

Install
Hold
Assert 'an update keeps the lid as it is' ((Uninstall '/UPDATE') -eq 0 -and (Lid) -eq '0 0')
Install
Hold
Assert 'uninstalling gives closing the lid its action back' ((Uninstall '') -eq 0 -and (Lid) -eq '1 2')

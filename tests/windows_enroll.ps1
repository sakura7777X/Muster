# Run from an interactive Windows session after building the desktop release and web/dist.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$repo = Split-Path $PSScriptRoot
$bin = Join-Path $repo 'target\release'
$lab = Join-Path ([IO.Path]::GetTempPath()) ("muster-enroll-" + [Guid]::NewGuid())
$null = New-Item -ItemType Directory -Path $lab
$launcher = Join-Path $lab 'muster-enrollment-test.exe'
$serverExe = Join-Path $bin 'muster-server.exe'
$data = Join-Path $lab 'data'
$oldHome = $env:MUSTER_HOME
$oldProfile = $env:WEBVIEW2_USER_DATA_FOLDER
$serverProcess = $null

function Wait-For([scriptblock]$probe, [string]$description) {
    $until = [DateTime]::UtcNow.AddSeconds(25)
    do {
        $item = & $probe
        if ($item) { return $item }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $until)
    throw "Timed out: $description"
}
function Find-UI($root, $property, $value) {
    $root.FindFirst([Windows.Automation.TreeScope]::Descendants,
        [Windows.Automation.PropertyCondition]::new($property, $value))
}
function LabWindow {
    $p = Get-Process -Name 'muster-enrollment-test' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $launcher -and $_.MainWindowHandle -ne 0 } |
        Select-Object -First 1
    if ($p) { [Windows.Automation.AutomationElement]::FromHandle($p.MainWindowHandle) }
}
try {
    $env:MUSTER_HOME = Join-Path $lab 'client'
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $lab 'profile'
    Copy-Item (Join-Path $bin 'muster-desktop.exe') $launcher
    $listen = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
    $listen.Start()
    $port = $listen.LocalEndpoint.Port
    $listen.Stop()
    $url = "http://localhost:$port/muster"
    $p = [Diagnostics.ProcessStartInfo]::new($serverExe, "--data `"$data`" init LabOwner")
    $p.UseShellExecute = $false
    $p.RedirectStandardOutput = $true
    $init = [Diagnostics.Process]::Start($p)
    $invite = $init.StandardOutput.ReadToEnd().Trim()
    $init.WaitForExit()
    if ($init.ExitCode -ne 0) { throw 'Isolated init failed' }
    $serverLog = Join-Path $lab 'serve.log'
    $serverProcess = Start-Process $serverExe -PassThru -WindowStyle Hidden -RedirectStandardError $serverLog -ArgumentList (
        "--data `"$data`" serve --origin $url --port $port --web `"$repo\web\dist`"")
    $null = Wait-For {
        if ($serverProcess.HasExited) { throw ("Isolated server: " + (Get-Content -Raw $serverLog)) }
        try {
            $http = New-Object Net.WebClient
            $http.Proxy = $null
            ($http.DownloadString("http://127.0.0.1:$port/muster/api/v1/health") | ConvertFrom-Json).version -eq '0.2.2'
        } catch {}
    } 'isolated server'
    $null = Start-Process $launcher -PassThru
    $id = [Windows.Automation.AutomationElement]::AutomationIdProperty
    $form = Wait-For {
        $w = LabWindow
        if ($w -and (Find-UI $w $id 'site')) { $w }
    } 'native first-run window'
    foreach ($entry in @(@('site',$url),@('label','DeskLab'),@('invite',$invite))) {
        $field = Find-UI $form $id $entry[0]
        $field.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($entry[1])
    }
    (Find-UI $form $id 'register').GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    $null = Wait-For { Test-Path (Join-Path $env:MUSTER_HOME 'identity.json') } 'device registration'
    $null = Wait-For {
        $w = LabWindow
        if ($w) { Find-UI $w ([Windows.Automation.AutomationElement]::NameProperty) 'DeskLab' }
    } 'registered workspace window'
    $me = (& (Join-Path $bin 'muster.exe') --json status) | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $me.name -ne 'LabOwner' -or $me.devices.Count -ne 1) {
        throw 'CLI and window did not share one registered identity'
    }
    $nameProperty = [Windows.Automation.AutomationElement]::NameProperty
    $photo = -join ([char[]](0x66f4,0x6362,0x5934,0x50cf))
    $choose = -join ([char[]](0x9009,0x62e9,0x7167,0x7247))
    $edit = Wait-For { Find-UI (LabWindow) $nameProperty $photo } 'profile avatar trigger'
    $edit.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    $null = Wait-For { Find-UI (LabWindow) $nameProperty $choose } 'photo picker action'
    Write-Output 'PASS Windows/WebView2: first-run form -> shared CLI identity -> avatar editor'
} finally {
    Get-Process -Name 'muster-enrollment-test' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $launcher } | Stop-Process
    if ($serverProcess -and !$serverProcess.HasExited) { $serverProcess.Kill(); $serverProcess.WaitForExit() }
    $env:MUSTER_HOME = $oldHome
    $env:WEBVIEW2_USER_DATA_FOLDER = $oldProfile
    for ($i=0; $i -lt 10 -and (Test-Path $lab); $i++) {
        Start-Sleep -Milliseconds 300
        try { Remove-Item -LiteralPath $lab -Recurse -Force } catch { if ($i -eq 9) { throw } }
    }
}

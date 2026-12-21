<#
.SYNOPSIS
    Steam 代理启动器 / Steam Proxy Launcher

.DESCRIPTION
    当网络对 api.steampowered.com 整体阻断（hosts 固定 IP 也无效）时，
    临时启用 Windows 的 IE/WinINet 系统代理，启动 Steam，等启动完成后再还原代理设置。

    适用于本机已有 HTTP 代理（如 v2rayN / xray 的 127.0.0.1:10808）的情况。
    重启 Steam 时默认追加 -websocket，避免 Steam 选到不通的 UDP CM 后每次等 30 秒。
    不修改 hosts，不修改 Steam 安装目录、存档或账号数据。

.PARAMETER Proxy
    本地 HTTP 代理地址，例如 127.0.0.1:10808。不填则自动探测常见端口。

.PARAMETER SteamPath
    手动指定 Steam 安装目录。

.PARAMETER TimeoutSec
    等待 Steam 启动完成的最长秒数，默认 180。

.PARAMETER KeepProxy
    启动完成后不还原系统代理（整个会话都走代理）。

.PARAMETER RestoreProxy
    只还原上一次保存的系统代理设置，不启动 Steam。

.PARAMETER NoWebSocket
    重启 Steam 时不追加 -websocket 参数。

.PARAMETER Force
    跳过交互确认。

.EXAMPLE
    .\Start-Steam-WithProxy.ps1
    自动探测代理，临时开启系统代理并启动 Steam。

.EXAMPLE
    .\Start-Steam-WithProxy.ps1 -Proxy 127.0.0.1:10808

.EXAMPLE
    .\Start-Steam-WithProxy.ps1 -RestoreProxy
    还原上一次临时修改前的系统代理设置。
#>

[CmdletBinding()]
param(
    [string]$Proxy,
    [string]$SteamPath,
    [int]$TimeoutSec = 180,
    [switch]$KeepProxy,
    [switch]$RestoreProxy,
    [switch]$NoWebSocket,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$script:Version = '1.1.0'
$script:LogFile = $null
$script:SnapshotPath = $null

function Initialize-Log {
    $base = Join-Path $env:LOCALAPPDATA 'SteamLoginBooster\logs'
    try {
        New-Item -ItemType Directory -Path $base -Force -ErrorAction Stop | Out-Null
    } catch {
        $base = Join-Path $env:TEMP 'SteamLoginBooster\logs'
        New-Item -ItemType Directory -Path $base -Force | Out-Null
    }
    $script:LogFile = Join-Path $base ('SteamProxyLauncher-{0}.log' -f (Get-Date -Format 'yyyyMMdd'))

    $dataDir = Join-Path $env:LOCALAPPDATA 'SteamLoginBooster'
    New-Item -ItemType Directory -Path $dataDir -Force | Out-Null
    $script:SnapshotPath = Join-Path $dataDir 'proxy-snapshot.json'
}

function Write-Log {
    param(
        [string]$Message,
        [ValidateSet('INFO', 'OK', 'WARN', 'ERROR', 'STEP')]
        [string]$Level = 'INFO'
    )
    $line = '{0} [{1}] {2}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Level, $Message
    if ($script:LogFile) {
        try { Add-Content -LiteralPath $script:LogFile -Value $line -Encoding UTF8 } catch { }
    }
    switch ($Level) {
        'OK'    { Write-Host $Message -ForegroundColor Green }
        'WARN'  { Write-Host $Message -ForegroundColor Yellow }
        'ERROR' { Write-Host $Message -ForegroundColor Red }
        'STEP'  { Write-Host $Message -ForegroundColor Cyan }
        default { Write-Host $Message }
    }
}

function Find-SteamPath {
    param([string]$Override)

    if ($Override) {
        if (Test-Path -LiteralPath (Join-Path $Override 'steam.exe')) {
            return (Resolve-Path -LiteralPath $Override).Path
        }
        throw "指定的 Steam 路径无效（未找到 steam.exe）: $Override"
    }

    $candidates = New-Object System.Collections.Generic.List[string]
    foreach ($reg in @(
        @{ Path = 'HKCU:\Software\Valve\Steam'; Name = 'SteamPath' },
        @{ Path = 'HKLM:\SOFTWARE\WOW6432Node\Valve\Steam'; Name = 'InstallPath' },
        @{ Path = 'HKLM:\SOFTWARE\Valve\Steam'; Name = 'InstallPath' }
    )) {
        try {
            $value = (Get-ItemProperty -Path $reg.Path -Name $reg.Name -ErrorAction Stop).($reg.Name)
            if ($value) { $candidates.Add($value) }
        } catch { }
    }
    $candidates.Add('C:\Program Files (x86)\Steam')
    $candidates.Add('C:\Program Files\Steam')

    foreach ($c in $candidates) {
        if ($c -and (Test-Path -LiteralPath (Join-Path $c 'steam.exe'))) {
            return (Resolve-Path -LiteralPath $c).Path
        }
    }
    return $null
}

function Test-TcpPort {
    param([string]$HostName, [int]$Port, [int]$TimeoutMs = 1500)
    $client = New-Object System.Net.Sockets.TcpClient
    try {
        $async = $client.BeginConnect($HostName, $Port, $null, $null)
        if (-not $async.AsyncWaitHandle.WaitOne($TimeoutMs, $false)) { return $false }
        $client.EndConnect($async)
        return $true
    } catch {
        return $false
    } finally {
        $client.Close()
    }
}

function Normalize-Proxy {
    param([string]$Value)
    if (-not $Value) { return $null }
    $value = $Value.Trim()
    $value = $value -replace '^https?://', ''
    if ($value -match '^(?<host>[^:]+):(?<port>\d+)$') {
        return "$($Matches.host):$($Matches.port)"
    }
    return $null
}

function Test-ProxyForSteam {
    param([string]$ProxyAddress, [int]$TimeoutMs = 8000)

    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        $request = [Net.HttpWebRequest]::Create('https://api.steampowered.com/ISteamDirectory/GetCMListForConnect/v1/?cellid=0&qoslevel=3')
        $request.Proxy = New-Object System.Net.WebProxy("http://$ProxyAddress", $true)
        $request.Timeout = $TimeoutMs
        $request.ReadWriteTimeout = $TimeoutMs
        $request.UserAgent = "SteamProxyLauncher/$script:Version"
        $response = $request.GetResponse()
        $reader = New-Object IO.StreamReader($response.GetResponseStream())
        $body = $reader.ReadToEnd()
        $reader.Close()
        $response.Close()
        return ($body -match 'serverlist')
    } catch {
        Write-Log "代理测试失败 ($ProxyAddress): $($_.Exception.Message)" 'WARN'
        return $false
    }
}

function Get-ProxyCandidates {
    param([string]$Explicit)

    $list = New-Object System.Collections.Generic.List[string]
    $explicitValue = Normalize-Proxy $Explicit
    if ($explicitValue) { $list.Add($explicitValue) }

    $ie = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
    try {
        $current = (Get-ItemProperty -Path $ie).ProxyServer
        $currentValue = Normalize-Proxy $current
        if ($currentValue -and -not ($list -contains $currentValue)) { $list.Add($currentValue) }
    } catch { }

    foreach ($port in @(10808, 10809, 7890, 7897, 2080, 8889)) {
        if (Test-TcpPort -HostName '127.0.0.1' -Port $port) {
            $candidate = "127.0.0.1:$port"
            if (-not ($list -contains $candidate)) { $list.Add($candidate) }
        }
    }

    return @($list)
}

function Get-ProxySnapshot {
    $ie = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
    $props = Get-ItemProperty -Path $ie
    return [pscustomobject]@{
        ProxyEnable   = [int]$props.ProxyEnable
        ProxyServer   = [string]$props.ProxyServer
        ProxyOverride = [string]$props.ProxyOverride
        AutoConfigURL = [string]$props.AutoConfigURL
        SavedAt       = (Get-Date).ToString('s')
    }
}

function Save-ProxySnapshot {
    param([object]$Snapshot)

    $json = $Snapshot | ConvertTo-Json
    [IO.File]::WriteAllText($script:SnapshotPath, $json, (New-Object System.Text.UTF8Encoding($false)))

    $backupDir = Join-Path $env:LOCALAPPDATA 'SteamLoginBooster\proxy-backups'
    New-Item -ItemType Directory -Path $backupDir -Force | Out-Null
    $backup = Join-Path $backupDir ('proxy-{0}.json' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
    Copy-Item -LiteralPath $script:SnapshotPath -Destination $backup -Force
    Write-Log "已备份系统代理设置: $backup"
}

function Refresh-ProxySettings {
    try {
        if (-not ('WinInetNative' -as [type])) {
            Add-Type @'
using System;
using System.Runtime.InteropServices;
public class WinInetNative {
    [DllImport("wininet.dll", SetLastError = true)]
    public static extern bool InternetSetOption(IntPtr hInternet, int dwOption, IntPtr lpBuffer, int dwBufferLength);
}
'@
        }
        [WinInetNative]::InternetSetOption([IntPtr]::Zero, 39, [IntPtr]::Zero, 0) | Out-Null
        [WinInetNative]::InternetSetOption([IntPtr]::Zero, 37, [IntPtr]::Zero, 0) | Out-Null
    } catch {
        Write-Log "通知系统代理设置变更失败（通常不影响）: $($_.Exception.Message)" 'WARN'
    }
}

function Enable-SystemProxy {
    param([string]$ProxyAddress)

    $ie = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
    Set-ItemProperty -Path $ie -Name ProxyEnable -Value 1
    Set-ItemProperty -Path $ie -Name ProxyServer -Value $ProxyAddress
    $props = Get-ItemProperty -Path $ie
    if ($props.AutoConfigURL) {
        Set-ItemProperty -Path $ie -Name AutoConfigURL -Value ''
    }
    Refresh-ProxySettings
    Write-Log "已开启系统代理: $ProxyAddress"
}

function Restore-SystemProxy {
    param([object]$Snapshot)

    $ie = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
    Set-ItemProperty -Path $ie -Name ProxyEnable -Value ([int]$Snapshot.ProxyEnable)
    Set-ItemProperty -Path $ie -Name ProxyServer -Value ([string]$Snapshot.ProxyServer)
    Set-ItemProperty -Path $ie -Name ProxyOverride -Value ([string]$Snapshot.ProxyOverride)
    Set-ItemProperty -Path $ie -Name AutoConfigURL -Value ([string]$Snapshot.AutoConfigURL)
    Refresh-ProxySettings
    Write-Log "已还原系统代理设置（ProxyEnable=$($Snapshot.ProxyEnable)）"
}

function Confirm-Action {
    param([string]$Message)
    if ($Force) { return }
    $answer = Read-Host "$Message [y/N]"
    if ($answer -notmatch '^(y|yes)$') {
        throw '用户取消操作。'
    }
}

function Restart-SteamAndMeasure {
    param(
        [string]$SteamRoot,
        [int]$Timeout = 180
    )

    $exe = Join-Path $SteamRoot 'steam.exe'
    $console = Join-Path $SteamRoot 'logs\console_log.txt'
    $conn = Join-Path $SteamRoot 'logs\connection_log.txt'

    $running = Get-Process steam -ErrorAction SilentlyContinue
    if ($running) {
        Write-Log '正在关闭 Steam...' 'STEP'
        & $exe -shutdown | Out-Null
        $deadline = (Get-Date).AddSeconds(90)
        while ((Get-Date) -lt $deadline) {
            if (-not (Get-Process steam -ErrorAction SilentlyContinue)) { break }
            Start-Sleep -Milliseconds 500
        }
    }
    Start-Sleep -Seconds 2

    $beforeLines = 0
    if (Test-Path -LiteralPath $console) { $beforeLines = (Get-Content -LiteralPath $console).Count }
    $beforeConn = 0
    if (Test-Path -LiteralPath $conn) { $beforeConn = (Get-Content -LiteralPath $conn).Count }

    $steamArgs = @()
    if (-not $NoWebSocket) { $steamArgs += '-websocket' }

    Write-Log '正在启动 Steam...' 'STEP'
    if ($steamArgs.Count -gt 0) {
        Write-Log ('启动参数: ' + ($steamArgs -join ' '))
        Start-Process -FilePath $exe -ArgumentList $steamArgs
    } else {
        Start-Process -FilePath $exe
    }

    $found = $null
    $deadline = (Get-Date).AddSeconds($Timeout)
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 1000
        if (-not (Test-Path -LiteralPath $console)) { continue }
        $lines = Get-Content -LiteralPath $console
        if ($lines.Count -gt $beforeLines) {
            $newLines = $lines[$beforeLines..($lines.Count - 1)]
            $match = $newLines | Select-String -Pattern 'System startup time: ([\d\.]+) seconds' | Select-Object -First 1
            if ($match) {
                $found = $match.Matches[0].Groups[1].Value
                break
            }
        }
    }

    if ($found) {
        Write-Log ("本次 Steam 启动耗时: {0} 秒" -f $found) 'OK'
    } else {
        Write-Log '未在限定时间内检测到启动完成（可能需要手动登录）。' 'WARN'
    }

    if (Test-Path -LiteralPath $conn) {
        $connLines = Get-Content -LiteralPath $conn
        if ($connLines.Count -gt $beforeConn) {
            $newConn = $connLines[$beforeConn..($connLines.Count - 1)]
            $newConn | Select-String -Pattern 'GetCMListForConnect -- (got|web API)' | Select-Object -Last 2 | ForEach-Object {
                Write-Log ('  ' + $_.Line)
            }
        }
    }

    return $found
}

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

Initialize-Log
Write-Log "SteamProxyLauncher v$script:Version" 'STEP'

if ($RestoreProxy) {
    if (-not (Test-Path -LiteralPath $script:SnapshotPath)) {
        Write-Log "未找到代理备份文件: $script:SnapshotPath" 'ERROR'
        exit 2
    }
    $snapshot = Get-Content -Raw -Encoding UTF8 -LiteralPath $script:SnapshotPath | ConvertFrom-Json
    Restore-SystemProxy -Snapshot $snapshot
    exit 0
}

$steamRoot = Find-SteamPath -Override $SteamPath
if (-not $steamRoot) {
    Write-Log '未找到 Steam 安装目录，请用 -SteamPath 指定。' 'ERROR'
    exit 2
}
Write-Log "Steam 路径: $steamRoot"

$snapshot = Get-ProxySnapshot
$currentText = "ProxyEnable=$($snapshot.ProxyEnable), ProxyServer=$($snapshot.ProxyServer)"
Write-Log "当前系统代理: $currentText"

Write-Log '正在探测可用的本地 HTTP 代理...' 'STEP'
$candidates = Get-ProxyCandidates -Explicit $Proxy
if ($candidates.Count -eq 0) {
    Write-Log '未探测到本地 HTTP 代理。请先启动代理客户端，或用 -Proxy 指定地址。' 'ERROR'
    exit 3
}

$workingProxy = $null
foreach ($candidate in $candidates) {
    Write-Log "  测试 $candidate ..."
    if (Test-ProxyForSteam -ProxyAddress $candidate -TimeoutMs 6000) {
        $workingProxy = $candidate
        break
    }
}

if (-not $workingProxy) {
    Write-Log '所有候选代理都无法访问 Steam API。请检查代理是否已启动、是否为 HTTP 代理。' 'ERROR'
    exit 3
}
Write-Log "使用代理: $workingProxy" 'OK'

Confirm-Action "将临时开启系统代理 $workingProxy 并重启 Steam，是否继续？"

Save-ProxySnapshot -Snapshot $snapshot

$startupTime = $null
$restoreNeeded = $true
try {
    Enable-SystemProxy -ProxyAddress $workingProxy

    $startupTime = Restart-SteamAndMeasure -SteamRoot $steamRoot -Timeout $TimeoutSec

    if (-not $startupTime) {
        # 没有检测到启动完成，保留代理以便用户手动登录
        $restoreNeeded = $false
        Write-Log '已保留系统代理，便于你手动完成登录。' 'WARN'
        Write-Log '登录完成后运行: .\Start-Steam-WithProxy.ps1 -RestoreProxy' 'WARN'
    }
} finally {
    if ($restoreNeeded -and -not $KeepProxy) {
        Restore-SystemProxy -Snapshot $snapshot
    } elseif ($KeepProxy) {
        Write-Log '按 -KeepProxy 要求，系统代理保持开启。' 'WARN'
        Write-Log '稍后可运行: .\Start-Steam-WithProxy.ps1 -RestoreProxy' 'WARN'
    }
}

if ($startupTime) {
    Write-Log '完成。Steam 已启动。' 'OK'
}
exit 0
<#
.SYNOPSIS
    Steam 登录加速工具 / Steam Login Booster

.DESCRIPTION
    已定位到两个串行的卡顿点：
    1. GetCMListForConnect 请求超时（DNS 污染/链路阻断）——通过固定 IP 解决；
    2. Steam 每次启动会随机选择 UDP 或 WebSocket 连接 CM，选到 UDP 时如果
       本机 UDP 27017 不通，每个地址要等 30 秒才超时重试——通过给 Steam 快捷方式
       和开机启动项追加 -websocket 参数，强制走 WebSocket(443) 解决。

    默认会修改系统 hosts、Steam 快捷方式与开机启动项，并在修改前自动备份；
    不接触 Steam 安装目录、userdata、steamapps、存档或账号数据，也不会删除任何缓存。

.PARAMETER Restore
    移除 hosts 中由本工具写入的标记区块，恢复为普通 DNS 解析。

.PARAMETER DryRun
    只测速并打印将要写入的 hosts 内容，不做任何修改，不需要管理员权限。

.PARAMETER Diagnose
    读取 Steam 日志，统计最近启动耗时和 CM 列表请求失败情况。

.PARAMETER FastFail
    无代理应急模式：把 api.steampowered.com 指向 127.0.0.1，让 CM 列表请求立即失败，
    Steam 随即使用缓存列表登录。启动快，但依赖该域名的部分在线功能可能不可用；
    有代理时优先使用 Start-Steam-WithProxy.ps1。

.PARAMETER RestartSteam
    写入 hosts 后自动重启 Steam 并测量本次启动耗时。
    重启会带 -websocket 参数；由非提权的父进程执行，避免 Steam 以管理员权限运行。

.PARAMETER NoWebSocket
    不修改 Steam 快捷方式/开机启动项的启动参数，重启 Steam 时也不加 -websocket
    （仅做 hosts 固定 IP）。默认会追加 -websocket 以跳过 UDP CM 的 30 秒超时。

.PARAMETER Force
    跳过交互确认（用于脚本/自动化）。

.PARAMETER NoElevate
    需要管理员权限时不自动弹 UAC，直接报错退出。

.PARAMETER Ip
    手动指定候选 IP（逗号分隔）；不指定时自动通过系统 DNS + DoH 获取。

.PARAMETER SteamPath
    手动指定 Steam 安装目录。

.PARAMETER HostsPath
    手动指定 hosts 文件路径（主要用于测试）。

.PARAMETER Top
    保留多少个最快 IP，默认 3。

.PARAMETER TimeoutMs
    单个 IP 的测速超时（毫秒），默认 4000。

.EXAMPLE
    .\SteamLoginBooster.ps1
    自动测速并写入 hosts（会弹 UAC）。

.EXAMPLE
    .\SteamLoginBooster.ps1 -DryRun
    只查看测速结果和将写入的内容。

.EXAMPLE
    .\SteamLoginBooster.ps1 -Restore
    还原 hosts。

.EXAMPLE
    .\SteamLoginBooster.ps1 -Diagnose
    查看最近启动耗时与 CM 请求失败统计。
#>

[CmdletBinding()]
param(
    [switch]$Restore,
    [switch]$DryRun,
    [switch]$Diagnose,
    [switch]$FastFail,
    [switch]$RestartSteam,
    [switch]$NoWebSocket,
    [switch]$Force,
    [switch]$NoElevate,
    [switch]$Elevated,
    [string]$Ip,
    [string]$SteamPath,
    [string]$HostsPath,
    [string]$SelectionFile,
    [int]$Top = 3,
    [int]$TimeoutMs = 4000
)

$ErrorActionPreference = 'Stop'
$script:Version = '1.1.0'
$script:SystemHosts = "$env:SystemRoot\System32\drivers\etc\hosts"
$script:MarkerBegin = '# >>> SteamLoginBooster BEGIN (auto-generated; run -Restore to remove)'
$script:MarkerEnd = '# <<< SteamLoginBooster END'
$script:LogFile = $null

function Initialize-Log {
    $base = Join-Path $env:LOCALAPPDATA 'SteamLoginBooster\logs'
    try {
        New-Item -ItemType Directory -Path $base -Force -ErrorAction Stop | Out-Null
    } catch {
        $base = Join-Path $env:TEMP 'SteamLoginBooster\logs'
        New-Item -ItemType Directory -Path $base -Force | Out-Null
    }
    $script:LogFile = Join-Path $base ('SteamLoginBooster-{0}.log' -f (Get-Date -Format 'yyyyMMdd'))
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

function Test-IsAdmin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($id)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Get-DataDir {
    $dir = Join-Path $env:ProgramData 'SteamLoginBooster'
    try {
        New-Item -ItemType Directory -Path $dir -Force -ErrorAction Stop | Out-Null
        return $dir
    } catch {
        $dir = Join-Path $env:LOCALAPPDATA 'SteamLoginBooster'
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
        return $dir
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

function Get-ApiCandidates {
    param([string]$Extra)

    $set = New-Object 'System.Collections.Generic.HashSet[string]'
    $ipv4 = '^\d{1,3}(\.\d{1,3}){3}$'

    if ($Extra) {
        foreach ($x in ($Extra -split ',')) {
            $x = $x.Trim()
            if ($x -match $ipv4) { [void]$set.Add($x) }
        }
    }

    try {
        $sys = Resolve-DnsName -Name 'api.steampowered.com' -Type A -ErrorAction Stop
        foreach ($a in $sys) {
            if ($a.IPAddress -match $ipv4) { [void]$set.Add($a.IPAddress) }
        }
    } catch {
        Write-Log "系统 DNS 解析失败: $($_.Exception.Message)" 'WARN'
    }

    # 指定 DNS 服务器查询可以绕过 hosts，确保已写入 hosts 后仍能发现新 IP
    foreach ($server in @('223.5.5.5', '119.29.29.29')) {
        try {
            $r = Resolve-DnsName -Name 'api.steampowered.com' -Type A -Server $server -ErrorAction Stop
            foreach ($a in $r) {
                if ($a.IPAddress -match $ipv4) { [void]$set.Add($a.IPAddress) }
            }
        } catch {
            Write-Log "DNS $server 查询失败: $($_.Exception.Message)" 'WARN'
        }
    }

    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    } catch { }

    $endpoints = @(
        @{ Url = 'https://dns.alidns.com/resolve?name=api.steampowered.com&type=A'; Headers = @{} },
        @{ Url = 'https://cloudflare-dns.com/dns-query?name=api.steampowered.com&type=A'; Headers = @{ accept = 'application/dns-json' } },
        @{ Url = 'https://dns.google/resolve?name=api.steampowered.com&type=A'; Headers = @{} }
    )

    foreach ($e in $endpoints) {
        try {
            $r = Invoke-RestMethod -Uri $e.Url -Headers $e.Headers -TimeoutSec 4 -ErrorAction Stop
            foreach ($a in $r.Answer) {
                if ($a.type -eq 1 -and $a.data -match $ipv4) { [void]$set.Add($a.data) }
            }
        } catch {
            Write-Log "DoH 查询失败 ($($e.Url)): $($_.Exception.Message)" 'WARN'
        }
    }

    return @($set)
}

function Test-ApiIp {
    param(
        [string]$IpAddress,
        [int]$Timeout = 4000
    )

    $sw = [Diagnostics.Stopwatch]::StartNew()
    $tcp = New-Object System.Net.Sockets.TcpClient
    try {
        $async = $tcp.BeginConnect($IpAddress, 443, $null, $null)
        if (-not $async.AsyncWaitHandle.WaitOne($Timeout, $false)) {
            $sw.Stop()
            return [pscustomobject]@{ Ip = $IpAddress; Ok = $false; Ms = $Timeout; Error = 'TCP 连接超时' }
        }
        $tcp.EndConnect($async)

        $ssl = New-Object System.Net.Security.SslStream($tcp.GetStream(), $false)
        $ssl.ReadTimeout = $Timeout
        $ssl.WriteTimeout = $Timeout
        $ssl.AuthenticateAsClient('api.steampowered.com', $null, [Security.Authentication.SslProtocols]::Tls12, $false)

        $request = "GET /ISteamDirectory/GetCMListForConnect/v1/?cellid=0&qoslevel=3 HTTP/1.1`r`n" +
                   "Host: api.steampowered.com`r`n" +
                   "User-Agent: SteamLoginBooster/$script:Version`r`n" +
                   "Accept: application/json`r`n" +
                   "Connection: close`r`n`r`n"
        $bytes = [Text.Encoding]::ASCII.GetBytes($request)
        $ssl.Write($bytes, 0, $bytes.Length)
        $ssl.Flush()

        $reader = New-Object IO.StreamReader($ssl, [Text.Encoding]::UTF8)
        $response = $reader.ReadToEnd()
        $sw.Stop()

        $ok = ($response -match '^HTTP/1\.[01] 200') -and ($response -match 'serverlist')
        $err = ''
        if (-not $ok) { $err = '返回内容不是有效的 CM 列表' }
        return [pscustomobject]@{ Ip = $IpAddress; Ok = $ok; Ms = [int]$sw.ElapsedMilliseconds; Error = $err }
    } catch {
        $sw.Stop()
        return [pscustomobject]@{ Ip = $IpAddress; Ok = $false; Ms = [int]$sw.ElapsedMilliseconds; Error = $_.Exception.Message }
    } finally {
        $tcp.Close()
    }
}

function Get-StartupStats {
    param([string]$SteamRoot)

    $result = [pscustomobject]@{ Exists = $false; Values = @(); Median = 0; Max = 0; Slow = 0 }
    $log = Join-Path $SteamRoot 'logs\console_log.txt'
    if (-not (Test-Path -LiteralPath $log)) { return $result }

    $values = New-Object System.Collections.Generic.List[double]
    try {
        Select-String -LiteralPath $log -Pattern 'System startup time: ([\d\.]+) seconds' | ForEach-Object {
            $values.Add([double]$_.Matches[0].Groups[1].Value)
        }
    } catch { }

    if ($values.Count -eq 0) { return $result }

    $last = @($values | Select-Object -Last 12)
    $sorted = @($last | Sort-Object)
    $median = 0
    $middle = [int]($sorted.Count / 2)
    if ($sorted.Count % 2 -eq 1) {
        $median = $sorted[$middle]
    } else {
        $median = ($sorted[$middle - 1] + $sorted[$middle]) / 2
    }

    return [pscustomobject]@{
        Exists = $true
        Values = $last
        Median = [math]::Round($median, 2)
        Max    = [math]::Round((($last | Measure-Object -Maximum).Maximum), 2)
        Slow   = @($last | Where-Object { $_ -ge 30 }).Count
    }
}

function Get-CmStats {
    param([string]$SteamRoot)

    $result = [pscustomobject]@{ Total = 0; Failed = 0; FailAvg = 0; Max = 0; Events = @() }
    $log = Join-Path $SteamRoot 'logs\connection_log.txt'
    if (-not (Test-Path -LiteralPath $log)) { return $result }

    $lines = Get-Content -LiteralPath $log
    $events = New-Object System.Collections.Generic.List[object]

    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match '^\[(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2})\] CCMInterface::YieldingConnect') {
            $startText = $Matches[1]
            for ($j = $i + 1; $j -lt [Math]::Min($i + 8, $lines.Count); $j++) {
                if ($lines[$j] -match '^\[(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2})\] GetCMListForConnect -- (.*)$') {
                    $endText = $Matches[1]
                    $message = $Matches[2]
                    $seconds = 0
                    try {
                        $seconds = [int](([datetime]::ParseExact($endText, 'yyyy-MM-dd HH:mm:ss', $null)) - ([datetime]::ParseExact($startText, 'yyyy-MM-dd HH:mm:ss', $null))).TotalSeconds
                    } catch { }
                    $eventTime = $null
                    try { $eventTime = [datetime]::ParseExact($startText, 'yyyy-MM-dd HH:mm:ss', $null) } catch { }
                    $events.Add([pscustomobject]@{ Time = $startText; When = $eventTime; Seconds = $seconds; Failed = ($message -match 'failed') })
                    break
                }
            }
        }
    }

    if ($events.Count -eq 0) { return $result }

    $cutoff = (Get-Date).AddDays(-30)
    $recent = @($events | Where-Object { $_.When -and $_.When -ge $cutoff })
    if ($recent.Count -eq 0) { $recent = @($events) }

    $failed = @($recent | Where-Object { $_.Failed })
    $failAvg = 0
    if ($failed.Count -gt 0) {
        $failAvg = [math]::Round((($failed | Measure-Object -Property Seconds -Average).Average), 1)
    }

    return [pscustomobject]@{
        Total   = $recent.Count
        Failed  = $failed.Count
        FailAvg = $failAvg
        Max     = (($recent | Measure-Object -Property Seconds -Maximum).Maximum)
        Events  = @($recent | Select-Object -Last 20)
    }
}

function Get-CmConnectionStats {
    param([string]$SteamRoot)

    $result = [pscustomobject]@{ UdpChosen = 0; WsChosen = 0; UdpTimeouts = 0; WsTimeouts = 0 }
    $log = Join-Path $SteamRoot 'logs\connection_log.txt'
    if (-not (Test-Path -LiteralPath $log)) { return $result }

    $cutoff = (Get-Date).AddDays(-30).ToString('yyyy-MM-dd')
    $stream = $null
    $reader = $null
    try {
        # Steam 运行时日志处于打开状态，需要 ReadWrite 共享才能读取
        $stream = [IO.File]::Open($log, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
        $reader = New-Object IO.StreamReader($stream)
        while ($null -ne ($line = $reader.ReadLine())) {
            if ($line.Length -lt 12 -or $line[0] -ne '[') { continue }
            if ($line.Substring(1, 10) -lt $cutoff) { continue }
            if ($line -match 'we rolled \d+ - using UDP as default') { $result.UdpChosen++ }
            elseif ($line -match 'we rolled \d+ - using WebSockets as default') { $result.WsChosen++ }
            elseif ($line -match "ConnectionDisconnected\('I/O Operation Failed'\).*UDP\)") { $result.UdpTimeouts++ }
            elseif ($line -match "ConnectionDisconnected\('I/O Operation Failed'\).*WebSocket\)") { $result.WsTimeouts++ }
        }
    } catch {
    } finally {
        if ($reader) { $reader.Close() }
        if ($stream) { $stream.Close() }
    }
    return $result
}

function Get-SteamLaunchTargets {
    param([string]$SteamRoot)

    $exe = [IO.Path]::GetFullPath((Join-Path $SteamRoot 'steam.exe'))
    $targets = New-Object System.Collections.Generic.List[object]

    # 桌面可能很大（甚至重定向到 D:\Desktop），只扫描顶层；开始菜单/固定到任务栏的快捷方式最多向下 3 层
    $scanList = @(
        @{ Path = [Environment]::GetFolderPath('DesktopDirectory'); Depth = 0 },
        @{ Path = [Environment]::GetFolderPath('CommonDesktopDirectory'); Depth = 0 },
        @{ Path = [Environment]::GetFolderPath('StartMenu'); Depth = 3 },
        @{ Path = [Environment]::GetFolderPath('CommonStartMenu'); Depth = 3 },
        @{ Path = (Join-Path $env:APPDATA 'Microsoft\Internet Explorer\Quick Launch'); Depth = 3 },
        @{ Path = (Join-Path $env:APPDATA 'Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar'); Depth = 1 }
    )

    $seenDirs = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::OrdinalIgnoreCase)
    $seenLinks = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::OrdinalIgnoreCase)
    $shell = New-Object -ComObject WScript.Shell

    foreach ($item in $scanList) {
        $dir = $item.Path
        if (-not $dir -or -not (Test-Path -LiteralPath $dir)) { continue }
        if (-not $seenDirs.Add($dir)) { continue }
        if ($item.Depth -gt 0) {
            $files = @(Get-ChildItem -LiteralPath $dir -Recurse -Depth $item.Depth -Filter '*.lnk' -File -ErrorAction SilentlyContinue)
        } else {
            $files = @(Get-ChildItem -LiteralPath $dir -Filter '*.lnk' -File -ErrorAction SilentlyContinue)
        }
        foreach ($file in $files) {
            if (-not $seenLinks.Add($file.FullName)) { continue }
            try {
                $lnk = $shell.CreateShortcut($file.FullName)
                if (-not $lnk.TargetPath) { continue }
                if ([IO.Path]::GetFullPath($lnk.TargetPath) -ine $exe) { continue }
                $targets.Add([pscustomobject]@{
                    Kind      = 'Shortcut'
                    Target    = $file.FullName
                    Display   = $file.FullName
                    Arguments = [string]$lnk.Arguments
                    RunName   = ''
                    Command   = ''
                    Raw       = ''
                })
            } catch { }
        }
    }

    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    $steamRun = $null
    try { $steamRun = (Get-ItemProperty -Path $runKey -Name 'Steam' -ErrorAction Stop).Steam } catch { }
    if ($steamRun) {
        $raw = [string]$steamRun
        $cmd = ''
        $argText = ''
        if ($raw -match '^\s*"([^"]+)"\s*(.*)$') {
            $cmd = $Matches[1]
            $argText = $Matches[2].Trim()
        } elseif ($raw -match '^\s*(\S+)\s*(.*)$') {
            $cmd = $Matches[1]
            $argText = $Matches[2].Trim()
        }
        $sameExe = $false
        try { $sameExe = ($cmd -and ([IO.Path]::GetFullPath($cmd) -ieq $exe)) } catch { }
        if ($sameExe) {
            $targets.Add([pscustomobject]@{
                Kind      = 'Run'
                Target    = $runKey + '\Steam'
                Display   = '开机启动项 HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Steam'
                Arguments = $argText
                RunName   = 'Steam'
                Command   = $cmd
                Raw       = $raw
            })
        }
    }

    return $targets.ToArray()
}

function Test-WebSocketArgument {
    param([string]$Arguments)
    return ([string]$Arguments -match '(?i)(^|\s)-(websocket|tcp)(\s|$)')
}

function Add-WebSocketArgument {
    param([string]$Arguments)
    $text = [string]$Arguments
    if ($text -match '(?i)(^|\s)-websocket(\s|$)') { return $text }
    $trimmed = $text.Trim()
    if ($trimmed.Length -gt 0) { return ($trimmed + ' -websocket') }
    return '-websocket'
}

function Remove-WebSocketArgument {
    param([string]$Arguments)
    $new = [regex]::Replace([string]$Arguments, '(?i)(?:^|\s)-websocket(?=\s|$)', ' ')
    return ([regex]::Replace($new, '\s{2,}', ' ').Trim())
}

function Update-WebSocketLaunchConfig {
    param([string]$SteamRoot)

    $targets = @(Get-SteamLaunchTargets -SteamRoot $SteamRoot)
    $result = [pscustomobject]@{
        Files   = $targets.Count
        Patched = @()
        Already = @()
        Failed  = @()
    }
    if ($targets.Count -eq 0) { return $result }

    $dataDir = Join-Path $env:LOCALAPPDATA 'SteamLoginBooster'
    $snapshotPath = Join-Path $dataDir 'shortcuts-snapshot.json'
    $backupDir = Join-Path $dataDir 'shortcut-backups'

    $snapshot = $null
    if (Test-Path -LiteralPath $snapshotPath) {
        try { $snapshot = Get-Content -Raw -Encoding UTF8 -LiteralPath $snapshotPath | ConvertFrom-Json } catch { $snapshot = $null }
    }
    if (-not $snapshot) {
        $snapshot = [pscustomobject]@{ Created = (Get-Date).ToString('s'); SteamRoot = $SteamRoot; Shortcuts = @(); Run = $null }
    }

    $snapShortcuts = New-Object System.Collections.Generic.List[object]
    foreach ($s in @($snapshot.Shortcuts)) {
        if ($s -and $s.Path) {
            $snapShortcuts.Add([pscustomobject]@{ Path = [string]$s.Path; Arguments = [string]$s.Arguments })
        }
    }

    $patched = New-Object System.Collections.Generic.List[string]
    $already = New-Object System.Collections.Generic.List[string]
    $failed = New-Object System.Collections.Generic.List[string]
    $shell = New-Object -ComObject WScript.Shell

    foreach ($t in $targets) {
        if (Test-WebSocketArgument -Arguments $t.Arguments) {
            $already.Add($t.Display)
            continue
        }
        $newArgs = Add-WebSocketArgument -Arguments $t.Arguments
        try {
            if ($t.Kind -eq 'Shortcut') {
                if (-not ($snapShortcuts | Where-Object { $_.Path -ieq $t.Target })) {
                    $snapShortcuts.Add([pscustomobject]@{ Path = $t.Target; Arguments = $t.Arguments })
                }
                $lnk = $shell.CreateShortcut($t.Target)
                $lnk.Arguments = $newArgs
                $lnk.Save()
            } else {
                if (-not $snapshot.Run) {
                    $snapshot.Run = [pscustomobject]@{ Name = $t.RunName; Raw = $t.Raw }
                }
                $newRaw = '"' + $t.Command + '"'
                if ($newArgs) { $newRaw += ' ' + $newArgs }
                Set-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name $t.RunName -Value $newRaw
            }
            $patched.Add($t.Display)
        } catch {
            $failed.Add($t.Display + ' (' + $_.Exception.Message + ')')
        }
    }

    if ($patched.Count -gt 0) {
        New-Item -ItemType Directory -Path $dataDir -Force | Out-Null
        New-Item -ItemType Directory -Path $backupDir -Force | Out-Null
        if (Test-Path -LiteralPath $snapshotPath) {
            $backupPath = Join-Path $backupDir ('shortcuts-{0}.json' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
            Copy-Item -LiteralPath $snapshotPath -Destination $backupPath -Force
        }
        $snapshot.Shortcuts = $snapShortcuts.ToArray()
        [IO.File]::WriteAllText($snapshotPath, ($snapshot | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding($false)))
    }

    $result.Patched = $patched.ToArray()
    $result.Already = $already.ToArray()
    $result.Failed = $failed.ToArray()
    return $result
}

function Restore-WebSocketLaunchConfig {
    param([string]$SteamRoot)

    $summary = [pscustomobject]@{ Restored = @(); Failed = @() }
    $targets = @(Get-SteamLaunchTargets -SteamRoot $SteamRoot)
    if ($targets.Count -eq 0) { return $summary }

    $dataDir = Join-Path $env:LOCALAPPDATA 'SteamLoginBooster'
    $snapshotPath = Join-Path $dataDir 'shortcuts-snapshot.json'
    $snapshot = $null
    if (Test-Path -LiteralPath $snapshotPath) {
        try { $snapshot = Get-Content -Raw -Encoding UTF8 -LiteralPath $snapshotPath | ConvertFrom-Json } catch { $snapshot = $null }
    }

    $restored = New-Object System.Collections.Generic.List[string]
    $failed = New-Object System.Collections.Generic.List[string]
    $done = New-Object System.Collections.Generic.List[string]
    $shell = New-Object -ComObject WScript.Shell
    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

    if ($snapshot) {
        foreach ($s in @($snapshot.Shortcuts)) {
            if (-not $s -or -not $s.Path) { continue }
            $t = $targets | Where-Object { $_.Kind -eq 'Shortcut' -and $_.Target -ieq ([string]$s.Path) } | Select-Object -First 1
            if (-not $t) { continue }
            try {
                $lnk = $shell.CreateShortcut($t.Target)
                $lnk.Arguments = [string]$s.Arguments
                $lnk.Save()
                $restored.Add($t.Display)
                $done.Add($t.Display)
            } catch {
                $failed.Add($t.Display + ' (' + $_.Exception.Message + ')')
                $done.Add($t.Display)
            }
        }
        if ($snapshot.Run -and $snapshot.Run.Raw) {
            $runTarget = $targets | Where-Object { $_.Kind -eq 'Run' } | Select-Object -First 1
            if ($runTarget) {
                try {
                    Set-ItemProperty -Path $runKey -Name ([string]$snapshot.Run.Name) -Value ([string]$snapshot.Run.Raw)
                    $restored.Add($runTarget.Display)
                    $done.Add($runTarget.Display)
                } catch {
                    $failed.Add($runTarget.Display + ' (' + $_.Exception.Message + ')')
                    $done.Add($runTarget.Display)
                }
            }
        }
    }

    # 没有快照或快照未覆盖时，兜底直接移除 -websocket
    foreach ($t in $targets) {
        if ($done -contains $t.Display) { continue }
        if ([string]$t.Arguments -notmatch '(?i)(^|\s)-websocket(\s|$)') { continue }
        $newArgs = Remove-WebSocketArgument -Arguments $t.Arguments
        try {
            if ($t.Kind -eq 'Shortcut') {
                $lnk = $shell.CreateShortcut($t.Target)
                $lnk.Arguments = $newArgs
                $lnk.Save()
            } else {
                $newRaw = '"' + $t.Command + '"'
                if ($newArgs) { $newRaw += ' ' + $newArgs }
                Set-ItemProperty -Path $runKey -Name $t.RunName -Value $newRaw
            }
            $restored.Add($t.Display)
            $done.Add($t.Display)
        } catch {
            $failed.Add($t.Display + ' (' + $_.Exception.Message + ')')
        }
    }

    if ($restored.Count -gt 0 -and $failed.Count -eq 0 -and (Test-Path -LiteralPath $snapshotPath)) {
        Remove-Item -LiteralPath $snapshotPath -Force -ErrorAction SilentlyContinue
    }

    $summary.Restored = $restored.ToArray()
    $summary.Failed = $failed.ToArray()
    return $summary
}

function Write-LaunchPatchSummary {
    param([object]$Info)

    if (-not $Info) { return }
    foreach ($x in @($Info.Patched)) {
        if ($x) { Write-Log ('已为 Steam 快捷方式/启动项追加 -websocket: ' + $x) 'OK' }
    }
    foreach ($x in @($Info.Already)) {
        if ($x) { Write-Log ('已包含 -websocket: ' + $x) }
    }
    foreach ($x in @($Info.Failed)) {
        if ($x) { Write-Log ('未能修改（可能需要管理员权限）: ' + $x) 'WARN' }
    }
    if ($null -ne $Info.Files -and [int]$Info.Files -eq 0) {
        Write-Log '未找到 Steam 快捷方式或开机启动项；请手动用 -websocket 参数启动 Steam。' 'WARN'
    }
}

function Show-WebSocketDryRun {
    param([string]$SteamRoot)

    if ($NoWebSocket) { return }
    Write-Log 'Dry-run：将给以下 Steam 快捷方式/启动项追加 -websocket（若尚未包含）：' 'STEP'
    $targets = @(Get-SteamLaunchTargets -SteamRoot $SteamRoot)
    if ($targets.Count -eq 0) {
        Write-Host '  (未找到 Steam 快捷方式或开机启动项)'
        return
    }
    foreach ($t in $targets) {
        if (Test-WebSocketArgument -Arguments $t.Arguments) {
            Write-Host ('  [已包含] ' + $t.Display + ' ' + $t.Arguments)
        } else {
            Write-Host ('  [将修改] ' + $t.Display + ' : ' + (Add-WebSocketArgument -Arguments $t.Arguments))
        }
    }
}

function Show-Diagnosis {
    param(
        [string]$SteamRoot,
        [string]$HostsFile = $script:SystemHosts
    )

    Write-Log "Steam 路径: $SteamRoot" 'STEP'

    $startup = Get-StartupStats -SteamRoot $SteamRoot
    if ($startup.Exists) {
        $formatted = @($startup.Values | ForEach-Object { '{0:0.00}' -f $_ })
        Write-Log ('最近启动耗时(秒): ' + ($formatted -join ', '))
        Write-Log ('中位数: {0}s | 最大: {1}s | >=30s 次数: {2}' -f $startup.Median, $startup.Max, $startup.Slow)
    } else {
        Write-Log '未找到 console_log.txt 中的启动耗时记录。' 'WARN'
    }

    $cm = Get-CmStats -SteamRoot $SteamRoot
    if ($cm.Total -gt 0) {
        Write-Log ('最近 30 天 CM 列表请求: {0} 次，失败 {1} 次，失败平均 {2}s，最长 {3}s' -f $cm.Total, $cm.Failed, $cm.FailAvg, $cm.Max)
        foreach ($e in $cm.Events) {
            $state = 'OK'
            if ($e.Failed) { $state = 'FAIL' }
            Write-Log ('  {0}  {1,4}s  {2}' -f $e.Time, $e.Seconds, $state)
        }
    }

    $conn = Get-CmConnectionStats -SteamRoot $SteamRoot
    if (($conn.UdpChosen + $conn.WsChosen + $conn.UdpTimeouts + $conn.WsTimeouts) -gt 0) {
        Write-Log ('最近 30 天 CM 连接: 选中 UDP {0} 次（30 秒超时 {1} 次），选中 WebSocket {2} 次（超时 {3} 次）' -f $conn.UdpChosen, $conn.UdpTimeouts, $conn.WsChosen, $conn.WsTimeouts)
    }

    $launch = @(Get-SteamLaunchTargets -SteamRoot $SteamRoot)
    if ($launch.Count -gt 0) {
        $ready = @($launch | Where-Object { Test-WebSocketArgument -Arguments $_.Arguments }).Count
        if ($ready -ge $launch.Count) {
            Write-Log ('Steam 快捷方式/启动项: {0}/{1} 已包含 -websocket。' -f $ready, $launch.Count) 'OK'
        } else {
            Write-Log ('Steam 快捷方式/启动项: {0}/{1} 已包含 -websocket；未包含的入口在 UDP 不通时会多等 30~60 秒，重新运行本脚本可补齐。' -f $ready, $launch.Count) 'WARN'
        }
    } else {
        Write-Log '未找到 Steam 快捷方式或开机启动项。' 'WARN'
    }

    $hostsIps = @()
    if (Test-Path -LiteralPath $HostsFile) { $hostsIps = @(Get-ExistingHostsIps -Path $HostsFile) }
    if ($hostsIps.Count -eq 0) {
        Write-Log 'hosts: 未配置 SteamLoginBooster 区块。' 'WARN'
    } elseif ($hostsIps -contains '127.0.0.1') {
        Write-Log 'hosts: 应急快速失败模式 (127.0.0.1)。'
    } else {
        Write-Log ('hosts: 固定 IP 模式 (' + ($hostsIps -join ', ') + ')')
    }

    $configPath = Join-Path $SteamRoot 'config\config.vdf'
    if (Test-Path -LiteralPath $configPath) {
        try {
            $configText = [IO.File]::ReadAllText($configPath)
            $chooserMatch = [regex]::Match($configText, '"AlwaysShowUserChooser"\s+"(-?\d+)"')
            if ($chooserMatch.Success) {
                $chooserValue = $chooserMatch.Groups[1].Value
                if ($chooserValue -eq '0') {
                    Write-Log 'Steam 账号选择器: 已关闭 (AlwaysShowUserChooser=0)，将自动使用缓存凭据登录。' 'OK'
                } else {
                    Write-Log ('Steam 账号选择器: AlwaysShowUserChooser={0}；多账号时每次启动会停在“谁要玩游戏？”等待手动点账号，等待时间会计入启动耗时。关闭方法见 README。' -f $chooserValue) 'WARN'
                }
            }
        } catch { }
    }
}

function Confirm-Action {
    param([string]$Message)
    if ($Force) { return }
    if (-not [Environment]::UserInteractive) { return }
    $answer = Read-Host "$Message [y/N]"
    if ($answer -notmatch '^(y|yes)$') {
        throw '用户取消操作。'
    }
}

function Ensure-Admin {
    param([string]$SelectionPath)

    if (Test-IsAdmin) { return $false }

    # 指定了非系统 hosts 路径时（测试/便携场景），不强制提权
    if ($HostsPath) {
        try {
            $customFull = [IO.Path]::GetFullPath($HostsPath)
            $systemFull = [IO.Path]::GetFullPath($script:SystemHosts)
            if ($customFull -ne $systemFull) { return $false }
        } catch { }
    }

    if ($Elevated) {
        throw '提权后仍不是管理员，已中止。请右键 PowerShell 选择“以管理员身份运行”。'
    }
    if ($NoElevate) {
        throw '需要管理员权限才能修改 hosts。请以管理员身份运行，或去掉 -NoElevate 让脚本自动请求 UAC。'
    }

    Write-Log '修改 hosts 需要管理员权限，正在请求 UAC 提权...' 'STEP'

    $argList = New-Object System.Collections.Generic.List[string]
    $argList.Add('-NoProfile')
    $argList.Add('-ExecutionPolicy')
    $argList.Add('Bypass')
    $argList.Add('-File')
    $argList.Add('"' + $PSCommandPath + '"')
    $argList.Add('-Elevated')
    $argList.Add('-Force')
    if ($Restore) { $argList.Add('-Restore') }
    if ($FastFail) { $argList.Add('-FastFail') }
    if ($NoWebSocket) { $argList.Add('-NoWebSocket') }
    if ($SelectionPath) { $argList.Add('-SelectionFile'); $argList.Add('"' + $SelectionPath + '"') }
    if ($Top -ne 3) { $argList.Add('-Top'); $argList.Add([string]$Top) }
    if ($TimeoutMs -ne 4000) { $argList.Add('-TimeoutMs'); $argList.Add([string]$TimeoutMs) }
    if ($Ip) { $argList.Add('-Ip'); $argList.Add('"' + $Ip + '"') }
    if ($SteamPath) { $argList.Add('-SteamPath'); $argList.Add('"' + $SteamPath + '"') }
    if ($HostsPath) { $argList.Add('-HostsPath'); $argList.Add('"' + $HostsPath + '"') }
    if ($DryRun) { $argList.Add('-DryRun') }

    try {
        $p = Start-Process -FilePath 'powershell.exe' -Verb RunAs -ArgumentList $argList -Wait -PassThru
    } catch {
        throw "提权失败或被取消: $($_.Exception.Message)"
    }
    if ($p.ExitCode -ne 0) {
        throw "提权进程执行失败，退出码 $($p.ExitCode)。"
    }
    return $true
}

function Backup-Hosts {
    param([string]$Path)

    $backupDir = Join-Path (Get-DataDir) 'backups'
    New-Item -ItemType Directory -Path $backupDir -Force | Out-Null
    $dest = Join-Path $backupDir ('hosts-{0}.bak' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
    Copy-Item -LiteralPath $Path -Destination $dest -Force
    Write-Log "已备份 hosts: $dest"
    return $dest
}

function Write-HostsText {
    param(
        [string]$Path,
        [string]$Text
    )

    # 保留原文件的 BOM 形式，避免无意义地改变 hosts 编码
    $bytes = [IO.File]::ReadAllBytes($Path)
    $encoding = New-Object System.Text.UTF8Encoding($false)
    if ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF) {
        $encoding = New-Object System.Text.UTF8Encoding($true)
    } elseif ($bytes.Length -ge 2 -and $bytes[0] -eq 0xFF -and $bytes[1] -eq 0xFE) {
        $encoding = [Text.Encoding]::Unicode
    } elseif ($bytes.Length -ge 2 -and $bytes[0] -eq 0xFE -and $bytes[1] -eq 0xFF) {
        $encoding = [Text.Encoding]::BigEndianUnicode
    }

    [IO.File]::WriteAllText($Path, $Text, $encoding)
}

function Set-HostsBlock {
    param(
        [string]$Path,
        [string[]]$Ips
    )

    $raw = [IO.File]::ReadAllText($Path)
    $pattern = '(?ms)^[ \t]*# >>> SteamLoginBooster BEGIN[^\r\n]*\r?\n.*?^[ \t]*# <<< SteamLoginBooster END[ \t]*\r?\n?'
    $clean = [regex]::Replace($raw, $pattern, '')

    if ($clean.Length -gt 0 -and -not $clean.EndsWith("`r`n")) {
        $clean += "`r`n"
    }

    $sb = New-Object System.Text.StringBuilder
    [void]$sb.Append($clean)
    [void]$sb.AppendLine($script:MarkerBegin)
    foreach ($ip in $Ips) {
        [void]$sb.AppendLine("$ip api.steampowered.com")
    }
    [void]$sb.AppendLine($script:MarkerEnd)

    Write-HostsText -Path $Path -Text $sb.ToString()
}

function Remove-HostsBlock {
    param([string]$Path)

    $raw = [IO.File]::ReadAllText($Path)
    $pattern = '(?ms)^[ \t]*# >>> SteamLoginBooster BEGIN[^\r\n]*\r?\n.*?^[ \t]*# <<< SteamLoginBooster END[ \t]*\r?\n?'
    $clean = [regex]::Replace($raw, $pattern, '')
    Write-HostsText -Path $Path -Text $clean
}

function Clear-DnsCache {
    try {
        & ipconfig /flushdns | Out-Null
        Write-Log '已刷新 DNS 缓存。'
    } catch {
        Write-Log "刷新 DNS 失败: $($_.Exception.Message)" 'WARN'
    }
}

function Get-ExistingHostsIps {
    param([string]$Path)

    $result = @()
    if (-not (Test-Path -LiteralPath $Path)) { return $result }

    $raw = [IO.File]::ReadAllText($Path)
    $match = [regex]::Match($raw, '(?ms)^[ \t]*# >>> SteamLoginBooster BEGIN[^\r\n]*\r?\n(.*?)^[ \t]*# <<< SteamLoginBooster END')
    if (-not $match.Success) { return $result }

    foreach ($line in ($match.Groups[1].Value -split "\r?\n")) {
        if ($line -match '^\s*(\d{1,3}(\.\d{1,3}){3})\s+api\.steampowered\.com') {
            $result += $Matches[1]
        }
    }
    return $result
}

function Apply-HostsWithVerification {
    param(
        [string]$Path,
        [string[]]$Ips,
        [int]$Timeout = 4000
    )

    $backup = Backup-Hosts -Path $Path
    Set-HostsBlock -Path $Path -Ips $Ips
    Clear-DnsCache
    Start-Sleep -Milliseconds 300

    $verified = New-Object System.Collections.Generic.List[string]
    foreach ($ip in $Ips) {
        $check = Test-ApiIp -IpAddress $ip -Timeout ([Math]::Max($Timeout, 3000))
        if ($check.Ok) {
            $verified.Add($ip)
            Write-Log ('  写入后验证 {0}: OK ({1} ms)' -f $ip, $check.Ms) 'OK'
        } else {
            Write-Log ('  写入后验证 {0}: 失败 ({1})' -f $ip, $check.Error) 'WARN'
        }
    }

    if ($verified.Count -eq 0) {
        Copy-Item -LiteralPath $backup -Destination $Path -Force
        Clear-DnsCache
        Write-Log '所有已写入 IP 在验证时均失败，已回滚到修改前的 hosts。当前网络可能整体阻断，建议改用 Start-Steam-WithProxy.ps1（需本地 HTTP 代理）。' 'ERROR'
        return [pscustomobject]@{ Ok = $false; Ips = @(); Backup = $backup }
    }

    if ($verified.Count -lt $Ips.Count) {
        Set-HostsBlock -Path $Path -Ips @($verified)
        Clear-DnsCache
        Write-Log ('部分 IP 写入后失效，已保留: ' + ($verified -join ', ')) 'WARN'
    }

    return [pscustomobject]@{ Ok = $true; Ips = @($verified); Backup = $backup }
}

function Apply-FastFailHosts {
    param([string]$Path)

    $backup = Backup-Hosts -Path $Path
    Set-HostsBlock -Path $Path -Ips @('127.0.0.1')
    Clear-DnsCache
    Start-Sleep -Milliseconds 300

    $resolved = @()
    try {
        $resolved = @(Resolve-DnsName -Name 'api.steampowered.com' -Type A -ErrorAction Stop |
            Where-Object { $_.IPAddress } | ForEach-Object { $_.IPAddress })
    } catch { }

    if ($resolved -contains '127.0.0.1') {
        Write-Log '已启用应急快速失败: api.steampowered.com -> 127.0.0.1' 'WARN'
        return [pscustomobject]@{ Ok = $true; Ips = @('127.0.0.1'); Backup = $backup }
    }

    Copy-Item -LiteralPath $backup -Destination $Path -Force
    Clear-DnsCache
    Write-Log '快速失败规则未生效，已回滚到修改前的 hosts。' 'ERROR'
    return [pscustomobject]@{ Ok = $false; Ips = @(); Backup = $backup }
}

function Restart-SteamAndMeasure {
    param([string]$SteamRoot)

    $exe = Join-Path $SteamRoot 'steam.exe'
    $console = Join-Path $SteamRoot 'logs\console_log.txt'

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

    $before = 0
    if (Test-Path -LiteralPath $console) {
        $before = (Get-Content -LiteralPath $console).Count
    }

    $steamArgs = @()
    if (-not $NoWebSocket) { $steamArgs += '-websocket' }

    if ($steamArgs.Count -gt 0) {
        Write-Log ('正在启动 Steam（参数: ' + ($steamArgs -join ' ') + '）...') 'STEP'
        Start-Process -FilePath $exe -ArgumentList $steamArgs
    } else {
        Write-Log '正在启动 Steam...' 'STEP'
        Start-Process -FilePath $exe
    }

    $deadline = (Get-Date).AddSeconds(240)
    $found = $null
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 1000
        if (-not (Test-Path -LiteralPath $console)) { continue }
        $lines = Get-Content -LiteralPath $console
        if ($lines.Count -gt $before) {
            $newLines = $lines[$before..($lines.Count - 1)]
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
        Write-Log '未在 240 秒内检测到启动完成（可能需要手动登录）。登录后可用 -Diagnose 查看记录。' 'WARN'
    }
}

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

Initialize-Log
Write-Log "SteamLoginBooster v$script:Version" 'STEP'

if ($Diagnose) {
    $steamRoot = Find-SteamPath -Override $SteamPath
    if (-not $steamRoot) {
        Write-Log '未找到 Steam 安装目录，请用 -SteamPath 指定。' 'ERROR'
        exit 2
    }
    $diagHosts = $script:SystemHosts
    if ($HostsPath) { $diagHosts = $HostsPath }
    Show-Diagnosis -SteamRoot $steamRoot -HostsFile $diagHosts
    exit 0
}

if ($Restore) {
    $targetHosts = $script:SystemHosts
    if ($HostsPath) { $targetHosts = $HostsPath }

    if ($DryRun) {
        Write-Log "将移除 hosts 中的 SteamLoginBooster 区块: $targetHosts"
        Write-Log '将还原 Steam 快捷方式/开机启动项中的 -websocket 参数（如有）。'
        exit 0
    }

    $restoreSteamRoot = Find-SteamPath -Override $SteamPath

    # 先还原当前用户可写的快捷方式/启动项；需要管理员权限的项会在提权子进程中再次尝试
    if ($restoreSteamRoot) {
        $launchRestore = Restore-WebSocketLaunchConfig -SteamRoot $restoreSteamRoot
        foreach ($x in @($launchRestore.Restored)) { if ($x) { Write-Log ('已还原启动参数: ' + $x) 'OK' } }
        foreach ($x in @($launchRestore.Failed)) { if ($x) { Write-Log ('暂未还原（需要管理员权限）: ' + $x) 'WARN' } }
    }

    $elevated = Ensure-Admin
    if ($elevated) {
        # 已由提权子进程完成还原（hosts + 需要管理员权限的快捷方式/启动项）
        exit 0
    }

    if (-not (Test-Path -LiteralPath $targetHosts)) {
        Write-Log "hosts 文件不存在: $targetHosts" 'ERROR'
        exit 2
    }

    Backup-Hosts -Path $targetHosts | Out-Null
    Remove-HostsBlock -Path $targetHosts
    Clear-DnsCache
    if ($restoreSteamRoot) {
        $launchRestore = Restore-WebSocketLaunchConfig -SteamRoot $restoreSteamRoot
        foreach ($x in @($launchRestore.Restored)) { if ($x) { Write-Log ('已还原启动参数: ' + $x) 'OK' } }
        foreach ($x in @($launchRestore.Failed)) { if ($x) { Write-Log ('还原失败: ' + $x) 'WARN' } }
    }
    Write-Log '已移除 hosts 中的固定解析并还原 Steam 启动参数，重启 Steam 后生效。' 'OK'
    exit 0
}

$steamRoot = Find-SteamPath -Override $SteamPath
if (-not $steamRoot) {
    Write-Log '未找到 Steam 安装目录。请确认已安装 Steam，或用 -SteamPath 指定。' 'ERROR'
    exit 2
}
Write-Log "Steam 路径: $steamRoot"

$targetHosts = $script:SystemHosts
if ($HostsPath) { $targetHosts = $HostsPath }
if (-not (Test-Path -LiteralPath $targetHosts)) {
    Write-Log "hosts 文件不存在: $targetHosts" 'ERROR'
    exit 2
}

# 提权子进程模式：只按父进程选好的 IP 写 hosts，不重复测速，也不启动 Steam
if ($SelectionFile) {
    if (-not (Test-IsAdmin)) {
        Write-Log '内部参数 -SelectionFile 需要管理员权限。' 'ERROR'
        exit 2
    }
    if (-not (Test-Path -LiteralPath $SelectionFile)) {
        Write-Log "选择文件不存在: $SelectionFile" 'ERROR'
        exit 2
    }
    $selection = Get-Content -Raw -Encoding UTF8 -LiteralPath $SelectionFile | ConvertFrom-Json
    $selectedIps = @($selection.Ips)
    if ($selectedIps.Count -eq 0) {
        Write-Log '选择文件中没有可用 IP。' 'ERROR'
        exit 2
    }
    if ($FastFail) {
        $applied = Apply-FastFailHosts -Path $targetHosts
    } else {
        $applied = Apply-HostsWithVerification -Path $targetHosts -Ips $selectedIps -Timeout $TimeoutMs
    }

    $launchInfo = $null
    if ($applied.Ok -and -not $NoWebSocket) {
        $launchInfo = Update-WebSocketLaunchConfig -SteamRoot $steamRoot
    }
    $wsObj = $null
    if ($launchInfo) {
        $wsObj = @{
            Files   = $launchInfo.Files
            Patched = @($launchInfo.Patched)
            Already = @($launchInfo.Already)
            Failed  = @($launchInfo.Failed)
        }
    }

    $resultPath = Join-Path (Get-DataDir) 'apply-result.json'
    $resultObj = @{ Ok = $applied.Ok; Ips = @($applied.Ips); Backup = $applied.Backup; WebSocket = $wsObj } | ConvertTo-Json -Depth 5
    [IO.File]::WriteAllText($resultPath, $resultObj, (New-Object System.Text.UTF8Encoding($false)))

    if ($applied.Ok) {
        Write-Log 'hosts 已更新并通过验证（提权子进程）。' 'OK'
    }
    exit 0
}

# 无代理应急模式：让 CM 列表请求立即失败，Steam 使用缓存列表登录
if ($FastFail) {
    Write-Log '应急模式：将 api.steampowered.com 指向 127.0.0.1，让 CM 列表请求立即失败。' 'WARN'
    Write-Log '注意：依赖该域名的商店/好友/库存等功能可能受影响；有代理时请优先用 Start-Steam-WithProxy.ps1。' 'WARN'

    if ($DryRun) {
        Write-Log 'Dry-run：不会修改 hosts。将写入：'
        Write-Host ''
        Write-Host $script:MarkerBegin
        Write-Host '127.0.0.1 api.steampowered.com'
        Write-Host $script:MarkerEnd
        Show-WebSocketDryRun -SteamRoot $steamRoot
        exit 0
    }

    if ($NoWebSocket) {
        Confirm-Action '即将把 hosts 改为应急快速失败模式（会先备份）。继续？'
    } else {
        Confirm-Action '即将把 hosts 改为应急快速失败模式，并给 Steam 快捷方式/开机启动项追加 -websocket（均会先备份）。继续？'
    }

    $selectionDir = Get-DataDir
    $selectionPath = Join-Path $selectionDir 'selection.json'
    $selectionJson = @{ Ips = @('127.0.0.1'); Created = (Get-Date).ToString('s') } | ConvertTo-Json
    [IO.File]::WriteAllText($selectionPath, $selectionJson, (New-Object System.Text.UTF8Encoding($false)))

    $elevated = Ensure-Admin -SelectionPath $selectionPath
    $backupPath = $null
    $applyOk = $false

    if ($elevated) {
        $resultPath = Join-Path (Get-DataDir) 'apply-result.json'
        if (Test-Path -LiteralPath $resultPath) {
            $applyResult = Get-Content -Raw -Encoding UTF8 -LiteralPath $resultPath | ConvertFrom-Json
            $applyOk = [bool]$applyResult.Ok
            $backupPath = $applyResult.Backup
            Write-LaunchPatchSummary -Info $applyResult.WebSocket
        } else {
            Write-Log '提权进程未返回结果文件。' 'ERROR'
        }
    } else {
        $applied = Apply-FastFailHosts -Path $targetHosts
        $applyOk = $applied.Ok
        $backupPath = $applied.Backup
        if ($applyOk -and -not $NoWebSocket) {
            Write-LaunchPatchSummary -Info (Update-WebSocketLaunchConfig -SteamRoot $steamRoot)
        }
    }

    if (-not $applyOk) {
        Write-Log '应急快速失败模式写入失败，已回滚。' 'ERROR'
        exit 4
    }

    if ($RestartSteam) {
        if (Test-IsAdmin) {
            Write-Log '当前以管理员身份运行。为避免 Steam 继承管理员权限，已跳过自动重启，请手动重启 Steam。' 'WARN'
        } else {
            Restart-SteamAndMeasure -SteamRoot $steamRoot
        }
    } elseif ($NoWebSocket) {
        Write-Log '配置已生效。请手动重启 Steam；登录时会跳过约 80 秒的 CM 列表等待。' 'OK'
    } else {
        Write-Log '配置已生效。请通过桌面/开始菜单快捷方式重启 Steam；已强制 WebSocket，避免 UDP 30 秒超时。' 'OK'
    }

    if ($backupPath) { Write-Log "hosts 备份: $backupPath" }
    exit 0
}

Write-Log '正在获取 api.steampowered.com 的候选 IP...' 'STEP'
$candidates = Get-ApiCandidates -Extra $Ip
if ($candidates.Count -eq 0) {
    Write-Log '无法获取任何候选 IP。请检查网络，或用 -Ip 手动指定。' 'ERROR'
    exit 3
}
Write-Log ('候选 IP: ' + ($candidates -join ', '))

Write-Log '正在测试候选 IP（TLS + 实际 CM 列表接口）...' 'STEP'
$results = New-Object System.Collections.Generic.List[object]
foreach ($candidate in $candidates) {
    Write-Log "  测试 $candidate ..."
    $results.Add((Test-ApiIp -IpAddress $candidate -Timeout $TimeoutMs))
}

foreach ($r in ($results | Sort-Object @{ Expression = 'Ok'; Descending = $true }, @{ Expression = 'Ms'; Descending = $false })) {
    $state = $r.Error
    if ($r.Ok) { $state = 'OK' }
    Write-Log ('  {0,-16} {1,6} ms  {2}' -f $r.Ip, $r.Ms, $state)
}

$pass1 = @($results | Where-Object { $_.Ok } | Sort-Object -Property Ms)
if ($pass1.Count -eq 0) {
    Write-Log '所有候选 IP 均不可用。当前网络可能对 Steam API 做了整体阻断，hosts 方案无法解决。请改用 Start-Steam-WithProxy.ps1（需本地 HTTP 代理），或用 -Ip 指定一个已知可用 IP。' 'ERROR'
    exit 3
}

$existingIps = @(Get-ExistingHostsIps -Path $targetHosts)
if ($existingIps.Count -gt 0) {
    Write-Log ('当前 hosts 已有: ' + ($existingIps -join ', '))
}

$probeCount = [Math]::Max($Top * 3, 6)
$pool = New-Object System.Collections.Generic.List[object]
foreach ($r in ($pass1 | Select-Object -First $probeCount)) { $pool.Add($r) }
foreach ($r in $pass1) {
    if ($existingIps -contains $r.Ip -and -not ($pool | Where-Object { $_.Ip -eq $r.Ip })) {
        $pool.Add($r)
    }
}

Write-Log '正在对通过初测的 IP 做稳定性复测...' 'STEP'
$stable = New-Object System.Collections.Generic.List[object]
foreach ($r in $pool) {
    $again = Test-ApiIp -IpAddress $r.Ip -Timeout $TimeoutMs
    if ($again.Ok) {
        $stable.Add([pscustomobject]@{
            Ip    = $r.Ip
            Ms    = [int](($r.Ms + $again.Ms) / 2)
            MaxMs = [Math]::Max($r.Ms, $again.Ms)
        })
        Write-Log ('  {0,-16} 复测 OK（{1} ms）' -f $r.Ip, $again.Ms) 'OK'
    } else {
        Write-Log ('  {0,-16} 复测失败/不稳定，丢弃' -f $r.Ip) 'WARN'
    }
}

if ($stable.Count -eq 0) {
    Write-Log '候选 IP 复测均不稳定，本次不修改 hosts。请稍后重试，或运行 Start-Steam-WithProxy.ps1 通过本地代理启动。' 'ERROR'
    exit 3
}

# 优先保留当前 hosts 中仍然稳定的 IP，避免频繁更换带来额外风险
$stableExisting = @($stable | Where-Object { $existingIps -contains $_.Ip } | Sort-Object -Property Ms)
$stableOthers = @($stable | Where-Object { $existingIps -notcontains $_.Ip } | Sort-Object -Property Ms)
$ordered = @($stableExisting) + @($stableOthers)
$selected = @($ordered | Select-Object -First $Top)
$selectedIps = @($selected | ForEach-Object { $_.Ip })
Write-Log ('选用: ' + ($selectedIps -join ', ')) 'OK'

if ($DryRun) {
    Write-Log 'Dry-run：不会修改 hosts。将写入以下内容：'
    Write-Host ''
    Write-Host $script:MarkerBegin
    foreach ($item in $selectedIps) {
        Write-Host "$item api.steampowered.com"
    }
    Write-Host $script:MarkerEnd
    Show-WebSocketDryRun -SteamRoot $steamRoot
    exit 0
}

if ($NoWebSocket) {
    Confirm-Action "即将修改 hosts（会先备份）。继续？"
} else {
    Confirm-Action "即将修改 hosts，并给 Steam 快捷方式/开机启动项追加 -websocket（均会先备份）。继续？"
}

$selectionDir = Get-DataDir
$selectionPath = Join-Path $selectionDir 'selection.json'
$selectionJson = @{ Ips = $selectedIps; Created = (Get-Date).ToString('s') } | ConvertTo-Json
[IO.File]::WriteAllText($selectionPath, $selectionJson, (New-Object System.Text.UTF8Encoding($false)))

$elevated = Ensure-Admin -SelectionPath $selectionPath
$backupPath = $null
$applyOk = $false

if ($elevated) {
    $resultPath = Join-Path (Get-DataDir) 'apply-result.json'
    if (Test-Path -LiteralPath $resultPath) {
        $applyResult = Get-Content -Raw -Encoding UTF8 -LiteralPath $resultPath | ConvertFrom-Json
        $applyOk = [bool]$applyResult.Ok
        $selectedIps = @($applyResult.Ips)
        $backupPath = $applyResult.Backup
        Write-LaunchPatchSummary -Info $applyResult.WebSocket
    } else {
        Write-Log '提权进程未返回结果文件。' 'ERROR'
    }
} else {
    $applied = Apply-HostsWithVerification -Path $targetHosts -Ips $selectedIps -Timeout $TimeoutMs
    $applyOk = $applied.Ok
    $selectedIps = @($applied.Ips)
    $backupPath = $applied.Backup
    if ($applyOk -and -not $NoWebSocket) {
        Write-LaunchPatchSummary -Info (Update-WebSocketLaunchConfig -SteamRoot $steamRoot)
    }
}

if (-not $applyOk -or $selectedIps.Count -eq 0) {
    Write-Log '写入 hosts 后验证失败，已回滚，本次修改未生效。' 'ERROR'
    exit 4
}

Start-Sleep -Milliseconds 300
$resolvedIps = @()
try {
    $resolvedIps = @(Resolve-DnsName -Name 'api.steampowered.com' -Type A -ErrorAction Stop |
        Where-Object { $_.IPAddress } | ForEach-Object { $_.IPAddress })
} catch { }
Write-Log ('当前解析: ' + ($resolvedIps -join ', '))

$verify = Test-ApiIp -IpAddress $selectedIps[0] -Timeout ([Math]::Max($TimeoutMs, 3000))
if ($verify.Ok) {
    Write-Log ('验证通过: {0} 返回 200，用时 {1} ms。' -f $verify.Ip, $verify.Ms) 'OK'
} else {
    Write-Log ('最终复查失败: {0}。配置已写入；若下次启动仍慢，请重新运行。' -f $verify.Error) 'WARN'
}

if ($RestartSteam) {
    if (Test-IsAdmin) {
        Write-Log '当前以管理员身份运行。为避免 Steam 继承管理员权限，已跳过自动重启，请手动重启 Steam。' 'WARN'
    } else {
        Restart-SteamAndMeasure -SteamRoot $steamRoot
    }
} elseif ($NoWebSocket) {
    Write-Log '配置已生效。重启 Steam 后，下一次登录会直接使用固定 IP。' 'OK'
} else {
    Write-Log '配置已生效。通过桌面/开始菜单快捷方式（已带 -websocket）重启 Steam，会跳过 UDP 30 秒超时并直接使用 WebSocket 登录。' 'OK'
}

if ($backupPath) {
    Write-Log "hosts 备份: $backupPath"
} else {
    Write-Log ('hosts 备份目录: ' + (Join-Path (Get-DataDir) 'backups'))
}
exit 0
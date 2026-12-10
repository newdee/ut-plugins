# For the demo: a pretend Nacos 3.x on http://127.0.0.1:PORT, to this machine only. It answers
# the requests the plugin reads with, from the files beside this script, read again each time,
# so an edit shows at the plugin's next read:
#   GET /nacos/v3/admin/ns/service/list    services.json (as it is)
#   GET /nacos/v3/admin/cs/config/list     the configs of configs.json (no contents)
#   GET /nacos/v3/admin/cs/config          one config with its content
#   GET /nacos/v3/admin/cs/history/list    a config's changes, newest first
#   GET /nacos/v3/admin/cs/history         one change, with the content it holds
# in the shapes Nacos 3.1.1 answers. Anything else gets 404. Runs for -Seconds (default 3600).
#
#   pwsh discovery/demo/nacos.ps1 [-Port 8848] [-Seconds 3600]
param([int]$Port = 8848, [int]$Seconds = 3600)
$ErrorActionPreference = 'Stop'
$servicesFile = Join-Path $PSScriptRoot 'services.json'
$configsFile = Join-Path $PSScriptRoot 'configs.json'

function ConvertFrom-Query([string]$query) {
    $values = @{}
    foreach ($pair in ($query.TrimStart('?') -split '&')) {
        if (-not $pair) { continue }
        $name, $value = $pair -split '=', 2
        $values[[uri]::UnescapeDataString($name)] = [uri]::UnescapeDataString(($value ?? '').Replace('+', ' '))
    }
    $values
}

function Get-Md5([string]$text) {
    $bytes = [Security.Cryptography.MD5]::HashData([Text.Encoding]::UTF8.GetBytes($text))
    -join ($bytes | ForEach-Object { $_.ToString('x2') })
}

function ConvertTo-Answer($data) {
    $json = @{ code = 0; message = 'success'; data = $data } | ConvertTo-Json -Depth 8 -Compress
    # The comma keeps the bytes one array (else PowerShell gives them one by one).
    ,[Text.Encoding]::UTF8.GetBytes($json)
}

function Get-Page($items) {
    $items = @($items)
    @{ totalCount = $items.Count; pageNumber = 1; pagesAvailable = 1; pageItems = $items }
}

# Status and body for one request line's path and query.
function Get-Reply([string]$path, [hashtable]$query) {
    if ($path -eq '/nacos/v3/admin/ns/service/list') {
        return '200 OK', [IO.File]::ReadAllBytes($servicesFile)
    }
    if ($path -notlike '/nacos/v3/admin/cs/*') {
        return $null
    }
    $kept = Get-Content -LiteralPath $configsFile -Raw | ConvertFrom-Json -AsHashtable
    $config = $kept.configs | Where-Object { $_.dataId -eq $query.dataId -and $_.groupName -eq $query.groupName } | Select-Object -First 1
    $changes = if ($query.dataId) { @($kept.history[$query.dataId] ?? @()) } else { @() }
    switch ($path) {
        '/nacos/v3/admin/cs/config/list' {
            $listed = foreach ($one in $kept.configs) {
                @{ id = '1'; namespaceId = $query.namespaceId; groupName = $one.groupName; dataId = $one.dataId
                   md5 = Get-Md5 $one.content; type = $one.type; appName = $one.appName; createTime = 0; modifyTime = 0 }
            }
            return '200 OK', (ConvertTo-Answer (Get-Page $listed))
        }
        '/nacos/v3/admin/cs/config' {
            if (-not $config) {
                $body = '{"code":20004,"message":"resource not found","data":"Config not exist, please publish Config first."}'
                return '404 Not Found', [Text.Encoding]::UTF8.GetBytes($body)
            }
            $full = @{ dataId = $config.dataId; groupName = $config.groupName; content = $config.content
                       md5 = Get-Md5 $config.content; type = $config.type; appName = $config.appName
                       createUser = $config.createUser; desc = $config.desc; modifyTime = $config.modifyTime }
            return '200 OK', (ConvertTo-Answer $full)
        }
        '/nacos/v3/admin/cs/history/list' {
            $listed = foreach ($change in $changes) {
                @{ id = $change.id; dataId = $query.dataId; groupName = $query.groupName; srcIp = $change.srcIp
                   srcUser = $change.srcUser; opType = $change.opType.PadRight(10); modifyTime = $change.modifyTime }
            }
            return '200 OK', (ConvertTo-Answer (Get-Page $listed))
        }
        '/nacos/v3/admin/cs/history' {
            $change = $changes | Where-Object { $_.id -eq $query.nid } | Select-Object -First 1
            if (-not $change) { return $null }
            $entry = @{ id = $change.id; dataId = $query.dataId; groupName = $query.groupName
                        opType = $change.opType; content = $change.content }
            return '200 OK', (ConvertTo-Answer $entry)
        }
    }
    $null
}

$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $Port)
$listener.Start()
Write-Host "A pretend Nacos at http://127.0.0.1:$Port (Ctrl-C ends)"
$until = [DateTime]::UtcNow.AddSeconds($Seconds)
$pending = $listener.AcceptTcpClientAsync()
try {
    while ([DateTime]::UtcNow -lt $until) {
        if (-not $pending.Wait(200)) { continue }
        $client = $pending.Result
        $pending = $listener.AcceptTcpClientAsync()
        try {
            $stream = $client.GetStream()
            $stream.ReadTimeout = 2000
            $reader = [IO.StreamReader]::new($stream, [Text.Encoding]::ASCII, $false, 1024, $true)
            $first = $reader.ReadLine()
            while ($reader.ReadLine()) { }
            $reply = $null
            if ($first -match '^GET (/[^?\s]*)(\?\S*)? HTTP/') {
                $reply = Get-Reply $Matches[1] (ConvertFrom-Query $Matches[2])
            }
            if ($reply) {
                $status, $body = $reply
            } else {
                $status = '404 Not Found'
                $body = [Text.Encoding]::ASCII.GetBytes('{"code":404,"message":"not found","data":null}')
            }
            $head = "HTTP/1.1 $status`r`nContent-Type: application/json`r`nContent-Length: $($body.Length)`r`nConnection: close`r`n`r`n"
            $bytes = [Text.Encoding]::ASCII.GetBytes($head)
            $stream.Write($bytes, 0, $bytes.Length)
            $stream.Write($body, 0, $body.Length)
            Write-Host "$($first -replace '\?.*$', '') -> $status"
        } catch {
            Write-Host "a request failed: $($_.Exception.Message)"
        } finally {
            $client.Close()
        }
    }
} finally {
    $listener.Stop()
}

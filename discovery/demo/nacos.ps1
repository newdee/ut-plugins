# For the demo: a pretend Nacos 3.x on http://127.0.0.1:PORT, to this machine only. It answers
# the one request the plugin reads services with (GET /nacos/v3/admin/ns/service/list, any
# query) with services.json beside this script, read again each time, so an edit shows at the
# plugin's next read. Anything else gets 404. Runs for -Seconds (default 3600), then ends.
#
#   pwsh discovery/demo/nacos.ps1 [-Port 8848] [-Seconds 3600]
param([int]$Port = 8848, [int]$Seconds = 3600)
$ErrorActionPreference = 'Stop'
$file = Join-Path $PSScriptRoot 'services.json'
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
            if ($first -match '^GET /nacos/v3/admin/ns/service/list(\?\S*)? HTTP/') {
                $status = '200 OK'
                $body = [IO.File]::ReadAllBytes($file)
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

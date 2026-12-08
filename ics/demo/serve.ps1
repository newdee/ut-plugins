# For the demo: serves the .ics files of this folder at http://127.0.0.1:PORT/NAME.ics, to this
# machine only. Each file is read again on every request, so a change shows at the next read.
# Runs for -Seconds (default 3600), then ends.
#
#   pwsh ics/demo/serve.ps1 [-Port 8765] [-Seconds 3600]
param([int]$Port = 8765, [int]$Seconds = 3600)
$ErrorActionPreference = 'Stop'
$folder = $PSScriptRoot
$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $Port)
$listener.Start()
Write-Host "Serving $folder at http://127.0.0.1:$Port/ (Ctrl-C ends)"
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
            $name = if ($first -match '^GET /([A-Za-z0-9_-]+\.ics)(\?\S*)? HTTP/') { $Matches[1] }
            $file = if ($name) { Join-Path $folder $name }
            if ($file -and (Test-Path -LiteralPath $file -PathType Leaf)) {
                $body = [IO.File]::ReadAllBytes($file)
                $head = "HTTP/1.1 200 OK`r`nContent-Type: text/calendar; charset=utf-8`r`nContent-Length: $($body.Length)`r`nConnection: close`r`n`r`n"
            } else {
                $body = [Text.Encoding]::ASCII.GetBytes("not found`n")
                $head = "HTTP/1.1 404 Not Found`r`nContent-Type: text/plain`r`nContent-Length: $($body.Length)`r`nConnection: close`r`n`r`n"
            }
            $bytes = [Text.Encoding]::ASCII.GetBytes($head)
            $stream.Write($bytes, 0, $bytes.Length)
            $stream.Write($body, 0, $body.Length)
            Write-Host "$($first -replace ' HTTP/.*$', '') -> $(if ($name -and $file -and (Test-Path -LiteralPath $file)) { 200 } else { 404 })"
        } catch {
            Write-Host "a request failed: $($_.Exception.Message)"
        } finally {
            $client.Close()
        }
    }
} finally {
    $listener.Stop()
}

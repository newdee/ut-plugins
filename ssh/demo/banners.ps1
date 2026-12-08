# For the demo: answers on 127.0.0.1 ports 2201, 2202 and 2203 with an SSH server's first line,
# so the made-up hosts there show as reachable. It logs no one in: each connection gets the line
# and is closed. Runs for -Seconds (default 600), then ends.
#
#   pwsh ssh/demo/banners.ps1 [-Seconds 600]
param([int]$Seconds = 600)
$ErrorActionPreference = 'Stop'
$banners = @{2201 = 'SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13.5'; 2202 = 'SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13.5'
    2203 = 'SSH-2.0-OpenSSH_9.9'}
$listeners = foreach ($port in $banners.Keys) {
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $port)
    $listener.Start()
    [pscustomobject]@{Port = $port; Listener = $listener; Pending = $listener.AcceptTcpClientAsync()}
}
$until = [DateTime]::UtcNow.AddSeconds($Seconds)
try {
    while ([DateTime]::UtcNow -lt $until) {
        foreach ($one in $listeners) {
            if (-not $one.Pending.IsCompleted) { continue }
            $client = $one.Pending.Result
            $bytes = [Text.Encoding]::ASCII.GetBytes($banners[$one.Port] + "`r`n")
            try { $client.GetStream().Write($bytes, 0, $bytes.Length) } catch {} finally { $client.Close() }
            $one.Pending = $one.Listener.AcceptTcpClientAsync()
        }
        Start-Sleep -Milliseconds 50
    }
} finally {
    foreach ($one in $listeners) { $one.Listener.Stop() }
}

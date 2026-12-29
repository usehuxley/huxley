# Reads a Windows DHCP server's active leases and reservations and prints
# them as network discovery results (ADR-158): { version, hosts, notes }.
# Read-only. Huxley parses the output as untrusted input and matches the
# hosts to devices and assets (`core.discovery.ingest`, source `dhcp`).
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$p = @{}
if ($env:HUXLEY_PARAMETERS -and (Test-Path -LiteralPath $env:HUXLEY_PARAMETERS)) {
    $p = Get-Content -Raw -LiteralPath $env:HUXLEY_PARAMETERS | ConvertFrom-Json -AsHashtable
}
$scopes = @($p['scopes'] | Where-Object { $_ })
$includeV6 = if ($null -eq $p['include_v6']) { $true } else { [bool]$p['include_v6'] }
$maxHosts = if ($p['max_hosts']) { [int]$p['max_hosts'] } else { 4096 }
$maxHosts = [Math]::Min([Math]::Max($maxHosts, 1), 4096)

Import-Module DhcpServer

$hosts = [System.Collections.Generic.List[object]]::new()
$notes = [System.Collections.Generic.List[string]]::new()
$truncated = $false

# "00-15-5D-01-02-03" (an Ethernet client ID) as "00:15:5d:01:02:03";
# anything else (a longer client ID) as nothing.
function ConvertTo-Mac([string]$id) {
    $hex = ($id -replace '[^0-9A-Fa-f]', '').ToLowerInvariant()
    if ($hex.Length -ne 12) { return $null }
    return ($hex -split '(..)' -ne '') -join ':'
}

# The MAC inside a DUID-LLT (type 1) or DUID-LL (type 3) for Ethernet
# (hardware type 1); other DUIDs carry none.
function ConvertFrom-Duid([string]$duid) {
    $hex = ($duid -replace '[^0-9A-Fa-f]', '').ToLowerInvariant()
    if ($hex.Length -eq 28 -and $hex.StartsWith('00010001')) { return ConvertTo-Mac $hex.Substring(16) }
    if ($hex.Length -eq 20 -and $hex.StartsWith('00030001')) { return ConvertTo-Mac $hex.Substring(8) }
    return $null
}

# A host name fit for the results: no control characters, at most 255.
function Get-CleanName([string]$name) {
    if (-not $name) { return $null }
    $clean = ($name -replace '[\p{C}]', '').Trim().TrimEnd('.')
    if (-not $clean) { return $null }
    if ($clean.Length -gt 255) { $clean = $clean.Substring(0, 255) }
    return $clean
}

function Add-Lease([string]$ip, [string]$mac, [string]$name) {
    if ($script:hosts.Count -ge $script:maxHosts) {
        $script:truncated = $true
        return
    }
    $h = [ordered]@{ ip = $ip; macs = @() }
    if ($mac) { $h.macs = @([ordered]@{ mac = $mac; via = 'dhcp' }) }
    $clean = Get-CleanName $name
    if ($clean) { $h.hostname = $clean }
    $script:hosts.Add($h)
}

# Leases a device holds now: active ones and reservations in use.
$inUse = @('Active', 'ActiveReservation')

$v4 = if ($scopes.Count) { $scopes } else { @(Get-DhcpServerv4Scope | ForEach-Object { $_.ScopeId.ToString() }) }
foreach ($scope in $v4) {
    try {
        foreach ($lease in @(Get-DhcpServerv4Lease -ScopeId $scope)) {
            if ($inUse -notcontains [string]$lease.AddressState) { continue }
            Add-Lease $lease.IPAddress.ToString() (ConvertTo-Mac ([string]$lease.ClientId)) ([string]$lease.HostName)
        }
    } catch {
        $notes.Add("IPv4 scope ${scope}: $($_.Exception.Message)")
    }
}

if ($includeV6) {
    try {
        foreach ($scope in @(Get-DhcpServerv6Scope)) {
            $prefix = $scope.Prefix.ToString()
            try {
                foreach ($lease in @(Get-DhcpServerv6Lease -Prefix $prefix)) {
                    if ($inUse -notcontains [string]$lease.AddressState) { continue }
                    Add-Lease $lease.IPAddress.ToString() (ConvertFrom-Duid ([string]$lease.ClientDuid)) ([string]$lease.HostName)
                }
            } catch {
                $notes.Add("IPv6 prefix ${prefix}: $($_.Exception.Message)")
            }
        }
    } catch {
        $notes.Add("IPv6: $($_.Exception.Message)")
    }
}

if ($truncated) { $notes.Add("Stopped after $maxHosts leases; the rest were left out.") }
# Notes are capped at 64 of at most 512 characters each.
$capped = @($notes | Select-Object -First 64 | ForEach-Object {
    $n = $_ -replace '[\p{C}]', ' '
    if ($n.Length -gt 500) { $n.Substring(0, 500) } else { $n }
})

$results = [ordered]@{ version = 1; hosts = $hosts.ToArray(); notes = $capped }
[Console]::Out.Write((ConvertTo-Json -InputObject $results -Depth 6 -Compress))

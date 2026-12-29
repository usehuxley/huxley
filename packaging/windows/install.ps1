# Installs the Huxley agent as five Windows services (design §6.10.4.2).
# Run as Administrator. The signed MSI does the same; this script is for
# testing and for deployment tools that prefer a script.
#
#   .\install.ps1 -Binary .\huxley-agent.exe -Config .\huxley-agent.toml
#
# For a relay, -RelayPort 8445 (the port in [relay] listen) also lets that
# port in through Windows Firewall, for the relay service only (sc-252).
#
# For network discovery (ADR-158), -DiscoveryAllow '192.168.10.0/24,10.20.0.0/16'
# (and optionally -DiscoveryExclude) names the networks Huxley may ask this
# device to scan, in discovery.toml beside the config.
#
# - HuxleyAgentCore runs as LocalSystem with no network: a Windows Firewall
#   rule blocks every connection from its service SID.
# - HuxleyAgentNet runs as its own virtual account (NT SERVICE\HuxleyAgentNet)
#   and is the only part on the network. The core's named pipe admits only
#   SYSTEM and that account.
# - HuxleyAgentExec runs as LocalSystem with the network, holding no keys:
#   it runs the scripts the core has verified, taken from the core's exec
#   pipe, which admits only SYSTEM (never the network process).
# - HuxleyAgentRelay runs as its own virtual account (NT SERVICE\HuxleyAgentRelay)
#   and forwards other agents' connections when the config has [relay]. It
#   talks only to the network process's relay pipe, never to the core.
# - HuxleyAgentScan runs as its own virtual account (NT SERVICE\HuxleyAgentScan)
#   and scans the networks the config's [discovery] allows, when Huxley asks.
#   It reaches only the core's scan pipe and the network process's results
#   pipe. Its firewall rule lets mDNS answers in (UDP 5353, local subnet);
#   SSDP and NetBIOS answers come back through the stateful firewall.

param(
    [Parameter(Mandatory)] [string] $Binary,
    [Parameter(Mandatory)] [string] $Config,
    [ValidateRange(1, 65535)] [int] $RelayPort = 0,
    [string] $DiscoveryAllow = '',
    [string] $DiscoveryExclude = ''
)
$ErrorActionPreference = 'Stop'

$programFiles = Join-Path $env:ProgramFiles 'Huxley Agent'
$data = Join-Path $env:ProgramData 'Huxley\Agent'
$exe = Join-Path $programFiles 'huxley-agent.exe'

New-Item -ItemType Directory -Force -Path $programFiles, $data | Out-Null
Copy-Item -Force $Binary $exe
Copy-Item -Force $Config (Join-Path $data 'huxley-agent.toml')

# Only SYSTEM and Administrators can change the program or read the state;
# the config stays readable by local admins so they can audit it.
icacls $programFiles /inheritance:r /grant:r 'SYSTEM:(OI)(CI)F' 'Administrators:(OI)(CI)F' 'Users:(OI)(CI)RX' | Out-Null
icacls $data /inheritance:r /grant:r 'SYSTEM:(OI)(CI)F' 'Administrators:(OI)(CI)F' | Out-Null

foreach ($name in 'HuxleyAgentScan', 'HuxleyAgentRelay', 'HuxleyAgentExec', 'HuxleyAgentNet', 'HuxleyAgentCore') {
    if (Get-Service $name -ErrorAction SilentlyContinue) {
        Stop-Service $name -Force -ErrorAction SilentlyContinue
        sc.exe delete $name | Out-Null
    }
}

sc.exe create HuxleyAgentCore binPath= "`"$exe`" core --service" obj= LocalSystem start= auto DisplayName= "Huxley agent (core)" | Out-Null
sc.exe sidtype HuxleyAgentCore unrestricted | Out-Null
sc.exe description HuxleyAgentCore "Holds the Huxley agent's keys and checks everything it is sent. No network access." | Out-Null

sc.exe create HuxleyAgentNet binPath= "`"$exe`" net --service" obj= "NT SERVICE\HuxleyAgentNet" start= auto depend= HuxleyAgentCore DisplayName= "Huxley agent (network)" | Out-Null
sc.exe sidtype HuxleyAgentNet unrestricted | Out-Null
sc.exe description HuxleyAgentNet "Connects the Huxley agent to its gateway. Holds no keys." | Out-Null

sc.exe create HuxleyAgentExec binPath= "`"$exe`" exec --service" obj= LocalSystem start= auto depend= HuxleyAgentCore DisplayName= "Huxley agent (exec)" | Out-Null
sc.exe sidtype HuxleyAgentExec unrestricted | Out-Null
sc.exe description HuxleyAgentExec "Runs the scripts the Huxley agent's core has verified. Holds no keys." | Out-Null

sc.exe create HuxleyAgentRelay binPath= "`"$exe`" relay --service" obj= "NT SERVICE\HuxleyAgentRelay" start= auto depend= HuxleyAgentNet DisplayName= "Huxley agent (relay)" | Out-Null
sc.exe sidtype HuxleyAgentRelay unrestricted | Out-Null
sc.exe description HuxleyAgentRelay "Forwards other Huxley agents' connections to the gateway when this device is a relay. Holds no keys and can't reach the core." | Out-Null

sc.exe create HuxleyAgentScan binPath= "`"$exe`" scan --service" obj= "NT SERVICE\HuxleyAgentScan" start= auto depend= HuxleyAgentCore DisplayName= "Huxley agent (scan)" | Out-Null
sc.exe sidtype HuxleyAgentScan unrestricted | Out-Null
sc.exe description HuxleyAgentScan "Scans the networks the Huxley agent's local config allows, when Huxley asks. Holds no keys and reads no config." | Out-Null

if ($DiscoveryAllow) {
    & $exe setup --config (Join-Path $data 'huxley-agent.toml') "--discovery-allow=$DiscoveryAllow" "--discovery-exclude=$DiscoveryExclude"
    if ($LASTEXITCODE -ne 0) { throw 'huxley-agent setup refused -DiscoveryAllow' }
}

# The core has no network: block its service SID in both directions.
Get-NetFirewallRule -Group 'Huxley agent' -ErrorAction SilentlyContinue | Remove-NetFirewallRule
foreach ($direction in 'Outbound', 'Inbound') {
    New-NetFirewallRule -DisplayName "Huxley agent core: no network ($direction)" -Group 'Huxley agent' `
        -Direction $direction -Action Block -Service HuxleyAgentCore -Profile Any | Out-Null
}
# mDNS answers for the scan service (ADR-158), from the local subnet only.
New-NetFirewallRule -DisplayName 'Huxley agent scan: mDNS (in)' -Group 'Huxley agent' `
    -Direction Inbound -Action Allow -Protocol UDP -LocalPort 5353 -RemoteAddress LocalSubnet `
    -Service HuxleyAgentScan -Profile Any | Out-Null
# A relay's listen port, for the relay service's SID only.
if ($RelayPort) {
    New-NetFirewallRule -DisplayName 'Huxley agent relay (in)' -Group 'Huxley agent' `
        -Direction Inbound -Action Allow -Protocol TCP -LocalPort $RelayPort `
        -Service HuxleyAgentRelay -Profile Any | Out-Null
}

Start-Service HuxleyAgentCore
Start-Service HuxleyAgentNet
Start-Service HuxleyAgentExec
Start-Service HuxleyAgentRelay
Start-Service HuxleyAgentScan
& $exe status --config (Join-Path $data 'huxley-agent.toml')

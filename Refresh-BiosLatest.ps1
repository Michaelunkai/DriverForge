# Refresh-BiosLatest.ps1
# Refreshes the recorded-latest BIOS record (F:\backup\driverforge\bios\latest-bios.json)
# by trying a live check against Gigabyte's site. Run by the DriverForge
# monitor every 6 hours, or by hand.
#
# What it does:
# - Tries the live routes (aorus support page, gigabyte support page) and
#   logs every attempt with its result, both to the console and to
#   F:\backup\driverforge\bios\refresh.log.
# - If a route works and the page's latest MATCHES the record: the record
#   is confirmed fresh - last_refresh_attempt / last_refresh_result /
#   online_latest_seen are updated and checked_date is set to today (the
#   online confirmation is as good as a fresh check).
# - If a route works and the page shows a NEWER version: logs LOUDLY that a
#   new BIOS version exists, sets online_latest_seen to it, and leaves
#   latest_version UNCHANGED. The new file has not been downloaded or
#   verified yet; Update-BIOS.ps1 will refuse to use it until it is (see
#   README-BIOS.md). Nothing is flashed, downloaded, or changed by this.
# - If ALL routes fail: logs LOUDLY that the live check failed, updates
#   last_refresh_attempt / last_refresh_result only, and leaves everything
#   else untouched. The record is NOT refreshed, so Update-BIOS.ps1 will
#   refuse to proceed once the record is older than its freshness limit -
#   stale data is never silently served.
# - It NEVER changes latest_version, latest_checksum, filename, file_size,
#   file_sha256, or source_file. Only a human updates those, after
#   downloading and verifying a new BIOS file (see README-BIOS.md).
#
# As of 2026-12-07 NO live route works from this PC (support pages return
# HTTP 403 on both domains for every client tried; the Wayback snapshot of
# the support page is 8 months stale; the download host is reachable but
# the BIOS zip path for this board is unknown). A failed refresh is
# therefore EXPECTED here - it is logged loudly, not hidden.
#
# Exit codes: 0 = the refresh ran and the record was updated (even if all
# routes failed - the failure is in the log); 1 = the record file is
# missing/unreadable, or the record could not be written back.
#
# NOTE: all output is plain ASCII on purpose. The PC console mangles
# non-ASCII characters (mojibake), so no dashes, quotes or symbols
# outside ASCII appear anywhere below.

param(
    [string]$RecordFile = 'F:\backup\driverforge\bios\latest-bios.json',
    [string]$RefreshLog = 'F:\backup\driverforge\bios\refresh.log'
)

$ErrorActionPreference = 'Continue'
$SupportPageDefault = 'https://www.aorus.com/motherboards/X870E-AORUS-PRO-rev-11/support/driver'
$SupportPageAltDefault = 'https://www.gigabyte.com/Motherboard/X870E-AORUS-PRO-rev-11/support'

function Write-RefreshLog { param([string]$Text)
    $line = (Get-Date -Format 'yyyy-MM-dd HH:mm:ss') + ' ' + $Text
    try {
        $dir = Split-Path $RefreshLog -Parent
        if ($dir) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        $line | Out-File -FilePath $RefreshLog -Append -Encoding ascii
    } catch { }
    Write-Host $line
}

function Get-BiosVersionParts {
    # Mirrored from Update-BIOS.ps1 - keep the two in sync.
    param([string]$Version)
    $m = [regex]::Match($Version, '^F([A-Z]*)(\d*)([a-z]?)$')
    if (-not $m.Success) { return $null }
    $num = 0
    if ($m.Groups[2].Value -ne '') { $num = [int]$m.Groups[2].Value }
    return @{ Prefix = $m.Groups[1].Value; Number = $num; Suffix = $m.Groups[3].Value }
}

function Compare-BiosVersion {
    # Mirrored from Update-BIOS.ps1 - keep the two in sync.
    # $A/$a are the same variable in PowerShell: the parts need their own names.
    param([string]$A, [string]$B)
    $pa = Get-BiosVersionParts $A
    $pb = Get-BiosVersionParts $B
    if (-not $pa -or -not $pb) { return $null }
    if ($pa.Prefix -gt $pb.Prefix) { return 1 }
    if ($pa.Prefix -lt $pb.Prefix) { return -1 }
    if ($pa.Number -gt $pb.Number) { return 1 }
    if ($pa.Number -lt $pb.Number) { return -1 }
    # No suffix = final release, newer than every lettered beta (FB2a..FB2e, then FB2).
    $sa = if ($pa.Suffix) { [int][char]$pa.Suffix } else { 999 }
    $sb = if ($pb.Suffix) { [int][char]$pb.Suffix } else { 999 }
    if ($sa -gt $sb) { return 1 }
    if ($sa -lt $sb) { return -1 }
    return 0
}

function Test-NewerVersion {
    # Mirrored from Update-BIOS.ps1 - keep the two in sync.
    param([string]$Candidate, [string]$Current)
    $cmp = Compare-BiosVersion -A $Candidate -B $Current
    if ($null -eq $cmp) { return $false }
    return ($cmp -gt 0)
}

function Invoke-BiosLiveCheck {
    # Mirrored from Update-BIOS.ps1 - keep the two in sync. Returns:
    #   @{ Status='ok'|'failed'; PageLatest='<version>'; VersionsSeen=@();
    #      NewerThanRecord='<version>'; RouteLog=@() }
    param([string]$RecordLatest, [string]$Page1, [string]$Page2)
    $result = @{ Status = 'failed'; PageLatest = ''; VersionsSeen = @(); NewerThanRecord = ''; RouteLog = @() }
    $ua = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36'
    $routes = @(
        @{ Name = 'aorus support page'; Url = $Page1 },
        @{ Name = 'gigabyte support page'; Url = $Page2 }
    )
    foreach ($route in $routes) {
        try {
            $resp = Invoke-WebRequest -Uri $route.Url -UseBasicParsing -TimeoutSec 15 -Headers @{ 'User-Agent' = $ua }
            $found = [regex]::Matches($resp.Content, 'FB\d+[a-z]?') | ForEach-Object { $_.Value } | Select-Object -Unique
            if ($found.Count -gt 0) {
                $result.Status = 'ok'
                $result.PageLatest = $found[0]
                $result.VersionsSeen = @($found)
                $result.RouteLog += ($route.Name + ': HTTP 200, BIOS versions seen (newest first): ' + ($found -join ', '))
                foreach ($v in $found) {
                    if (Test-NewerVersion -Candidate $v -Current $RecordLatest) { $result.NewerThanRecord = $v; break }
                }
                break
            }
            $result.RouteLog += ($route.Name + ': HTTP 200 but no FB BIOS version found in the page - ignoring this route.')
        } catch {
            $msg = $_.Exception.Message
            if ($_.Exception.Response) { try { $msg = 'HTTP ' + [int]$_.Exception.Response.StatusCode + ' ' + $_.Exception.Response.StatusDescription } catch {} }
            $result.RouteLog += ($route.Name + ': FAILED (' + $msg + ')')
        }
    }
    return $result
}

Write-RefreshLog '=== BIOS-REFRESH started ==='

if (-not (Test-Path $RecordFile)) {
    Write-RefreshLog ('BIOS-REFRESH FAILED: recorded-latest file not found: ' + $RecordFile)
    Write-RefreshLog 'BIOS-REFRESH: nothing was updated. The record must exist before a refresh can run.'
    exit 1
}
try {
    $record = (Get-Content $RecordFile -Raw) | ConvertFrom-Json
} catch {
    Write-RefreshLog ('BIOS-REFRESH FAILED: recorded-latest file is unreadable: ' + $_.Exception.Message)
    exit 1
}
$required = @('board', 'board_revision', 'bios_family', 'filename_prefix', 'latest_version', 'latest_checksum', 'filename', 'file_size', 'file_sha256', 'source_file', 'checked_date')
foreach ($field in $required) {
    if (-not $record.$field) {
        Write-RefreshLog ('BIOS-REFRESH FAILED: recorded-latest file is missing field "' + $field + '". Nothing was updated.')
        exit 1
    }
}
$page1 = $SupportPageDefault
if ($record.support_page) { $page1 = $record.support_page }
$page2 = $SupportPageAltDefault
if ($record.support_page_alt) { $page2 = $record.support_page_alt }

Write-RefreshLog ('BIOS-REFRESH: recorded latest is ' + $record.latest_version + ' (checked ' + $record.checked_date + ', board ' + $record.board + ' rev ' + $record.board_revision + '). Trying the live check...')
$live = Invoke-BiosLiveCheck -RecordLatest $record.latest_version -Page1 $page1 -Page2 $page2
foreach ($line in $live.RouteLog) { Write-RefreshLog ('BIOS-REFRESH route: ' + $line) }

$today = (Get-Date -Format 'yyyy-MM-dd')
$record.last_refresh_attempt = (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')
if ($live.Status -eq 'ok') {
    if ($live.NewerThanRecord -ne '') {
        $record.last_refresh_result = 'ok-newer-seen'
        $record.online_latest_seen = $live.NewerThanRecord
        Write-RefreshLog ('BIOS-REFRESH: *** NEW BIOS VERSION SEEN ONLINE: ' + $live.NewerThanRecord + ' (newer than recorded ' + $record.latest_version + '). ***')
        Write-RefreshLog 'BIOS-REFRESH: the new version is NOT verified yet - no file has been downloaded and the record''s latest_version is UNCHANGED.'
        Write-RefreshLog 'BIOS-REFRESH: download and verify the new file first (see README-BIOS.md), then update the record. Update-BIOS.ps1 will refuse to use the new version until then.'
    } elseif ($live.PageLatest -eq $record.latest_version) {
        $record.last_refresh_result = 'ok-confirmed'
        $record.online_latest_seen = $null
        $record.checked_date = $today
        $record.check_method = 'live check (support page confirmed ' + $record.latest_version + ' still latest)'
        Write-RefreshLog ('BIOS-REFRESH: confirmed live - ' + $record.latest_version + ' is still the latest on Gigabyte''s site. Record refreshed (checked_date now ' + $today + ').')
    } else {
        $record.last_refresh_result = 'ok-page-differs'
        $record.online_latest_seen = $live.PageLatest
        Write-RefreshLog ('BIOS-REFRESH: WARNING - the page''s latest (' + $live.PageLatest + ') does not match the recorded latest (' + $record.latest_version + ').')
        Write-RefreshLog 'BIOS-REFRESH: the record was NOT changed. Check the support page yourself before trusting either value.'
    }
} else {
    $record.last_refresh_result = 'failed-all-routes'
    Write-RefreshLog 'BIOS-REFRESH: *** LIVE CHECK FAILED - all routes failed (Gigabyte blocks requests from this PC). ***'
    Write-RefreshLog ('BIOS-REFRESH: the recorded latest (' + $record.latest_version + ', checked ' + $record.checked_date + ') is UNCHANGED and will go stale.')
    Write-RefreshLog 'BIOS-REFRESH: Update-BIOS.ps1 will refuse to proceed once the record is older than its freshness limit. Check the support page yourself and update the record if a new BIOS exists.'
}

try {
    ($record | ConvertTo-Json -Depth 3) | Out-File -FilePath $RecordFile -Encoding ascii
    Write-RefreshLog ('BIOS-REFRESH: record written back to ' + $RecordFile + ' (result: ' + $record.last_refresh_result + ').')
} catch {
    Write-RefreshLog ('BIOS-REFRESH FAILED: could not write the record back: ' + $_.Exception.Message)
    exit 1
}
Write-RefreshLog '=== BIOS-REFRESH finished ==='
exit 0

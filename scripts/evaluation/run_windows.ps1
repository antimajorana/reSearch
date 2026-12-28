[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Binary,
    [Parameter(Mandatory = $true)][string]$Agy,
    [Parameter(Mandatory = $true)][string]$Output,
    [string]$AgyVersion = '1.6.4',
    [string]$Model = 'gemini-4-neon-medium',
    [string]$Reviewer = 'gemini-4-carbon-medium',
    [ValidateRange(1, 900)][int]$TimeoutSeconds = 180,
    [string[]]$Case
)

$ErrorActionPreference = 'Stop'
$HarnessArgs = @(
    '-3.12', '-B', (Join-Path $PSScriptRoot 'live_windows.py'),
    '--binary', $Binary, '--agy', $Agy, '--output', $Output,
    '--agy-version', $AgyVersion, '--model', $Model, '--reviewer', $Reviewer,
    '--timeout', $TimeoutSeconds
)
foreach ($CaseName in $Case) {
    $HarnessArgs += @('--case', $CaseName)
}
& py @HarnessArgs
exit $LASTEXITCODE

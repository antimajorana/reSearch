# Upgrade and installed-browser checks for a clean, GitHub-hosted release runner.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Installer,
    [Parameter(Mandatory)][string] $Version
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
    $env:RUNNER_OS -cne 'Windows' -or $env:GITHUB_REF -cnotlike 'refs/heads/release/windows-*') {
    throw 'Candidate validation requires a GitHub-hosted Windows release-branch runner.'
}

$installDir = Join-Path $env:LOCALAPPDATA 'Programs\reSearch'
$cli = Join-Path $installDir 're-search.exe'
$uninstall = Join-Path $installDir 'uninstall.exe'
$registryKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\reSearch'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'reSearch.lnk'
function Test-Installation {
    (Test-Path -LiteralPath $installDir) -or (Test-Path -LiteralPath $registryKey) -or
        (Test-Path -LiteralPath $shortcut)
}
if (Test-Installation) { throw 'The preceding clean-install check did not leave a clean runner.' }

$baselineVersion = '0.5.1'
$baselineHash = '90a0765721e69791d80d1c2ad5e45b8b9a3e53f8410a7215d9f6a4693cc03210'
$baselineUrl = 'https://github.com/antimajorana/reSearch/releases/download/v0.5.1/reSearch-Setup-Windows-x64.exe'
$installerPath = (Resolve-Path -LiteralPath $Installer).Path
$manifest = (Get-Content -LiteralPath (Join-Path (Split-Path -Parent $installerPath) 'SHA256SUMS.txt') -Raw).Trim()
$candidateHash = (Get-FileHash -LiteralPath $installerPath -Algorithm SHA256).Hash.ToLowerInvariant()
if ($manifest -cne "$candidateHash  $(Split-Path -Leaf $installerPath)") {
    throw 'Candidate installer hash does not match the clean-install checksum manifest.'
}

function Install-Version([string] $Setup, [string] $ExpectedVersion) {
    $result = Start-Process -FilePath $Setup -ArgumentList '/S', '/ACCEPT_PYTHON_LICENSE' -Wait -PassThru
    if ($result.ExitCode -ne 0) { throw "Silent install of $ExpectedVersion exited with code $($result.ExitCode)." }
    if ((Get-ItemProperty -LiteralPath $registryKey).DisplayVersion -cne $ExpectedVersion -or
        -not (Test-Path -LiteralPath $cli -PathType Leaf)) {
        throw "The installed executable or registration does not match $ExpectedVersion."
    }
}

$root = (New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP "research-candidate-$([guid]::NewGuid().ToString('N'))")).FullName
$baseline = Join-Path $root 'baseline.exe'
$upgradeRoot = Join-Path $root 'upgrade'
$candidateRoot = Join-Path $root 'candidate'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$fixture = Join-Path $PSScriptRoot 'candidate-upgrade.py'
$python = (Get-Command python -CommandType Application | Select-Object -First 1).Source

# All test processes inherit disposable defaults. Actual fixtures also pass their own data paths.
$env:RE_SEARCH_DATA = Join-Path $root 'default-data'
$env:RE_SEARCH_AGY = Join-Path $root 'disabled-antigravity.exe'
$env:RE_SEARCH_CLAUDE = Join-Path $root 'disabled-claude.exe'
$env:PLAYWRIGHT_BROWSERS_PATH = Join-Path $root 'chromium'
$env:PYTHONDONTWRITEBYTECODE = '1'
foreach ($name in 'RE_SEARCH_PYTHON', 'RESEARCH_CORE_PYTHON', 'RE_SEARCH_WORKER_SCRIPT', 'RESEARCH_CORE_WORKER_SCRIPT',
    'RE_SEARCH_CORE_EXE', 'OPENAI_API_KEY', 'ANTHROPIC_API_KEY', 'GEMINI_API_KEY', 'GOOGLE_API_KEY', 'CLAUDE_CODE_OAUTH_TOKEN') {
    Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
}

try {
    Invoke-WebRequest -Uri $baselineUrl -OutFile $baseline -TimeoutSec 120
    if ((Get-FileHash -LiteralPath $baseline -Algorithm SHA256).Hash.ToLowerInvariant() -cne $baselineHash) {
        throw 'Downloaded v0.5.1 installer did not match its pinned SHA-256.'
    }
    Write-Host "Verified baseline installer SHA-256 $baselineHash."
    Install-Version $baseline $baselineVersion
    & $python $fixture seed --binary $cli --root $upgradeRoot --version $baselineVersion

    # Leave the baseline installation and its data in place for the candidate installer.
    Install-Version $installerPath $Version
    & $python $fixture recover --binary $cli --root $upgradeRoot --version $Version
    & $python $fixture seed --binary $cli --root $candidateRoot --version $Version

    $venv = Join-Path $root 'venv'
    & $python -m venv $venv
    $browserPython = Join-Path $venv 'Scripts\python.exe'
    & $browserPython -m pip install --disable-pip-version-check 'playwright==1.65.3'
    & $browserPython -m playwright install chromium --only-shell
    & $browserPython (Join-Path $repo 'crates\desktop-server\tests\workbench_browser.py') --binary $cli
    & $browserPython -B (Join-Path $repo 'scripts\evaluation\scripted_windows.py') $cli

    $sessionId = (Get-Content -LiteralPath (Join-Path $upgradeRoot 'expected.json') -Raw | ConvertFrom-Json).session
    if ($sessionId -cnotmatch '^[a-z0-9_-]+(?:\.[a-z0-9_-]+)*$') { throw 'Unexpected fixture session identifier.' }
    $preserved = @('data\ledger.db', 'data\projects.json', "data\sessions\$sessionId\manuscript-drafts.json",
        'workspace\manuscript.tex', 'baseline.research-backup.zip')
    $hashes = @{}
    foreach ($path in $preserved) {
        $hashes[$path] = (Get-FileHash -LiteralPath (Join-Path $upgradeRoot $path) -Algorithm SHA256).Hash
    }
    $removed = Start-Process -FilePath $uninstall -ArgumentList '/S' -Wait -PassThru
    if ($removed.ExitCode -ne 0 -or (Test-Installation)) {
        throw "Candidate silent uninstall failed or left application registrations (exit $($removed.ExitCode))."
    }
    foreach ($path in $preserved) {
        if ((Get-FileHash -LiteralPath (Join-Path $upgradeRoot $path) -Algorithm SHA256).Hash -cne $hashes[$path]) {
            throw "Candidate uninstall changed the isolated research artifact $path."
        }
    }
    if ((Get-FileHash -LiteralPath $installerPath -Algorithm SHA256).Hash.ToLowerInvariant() -cne $candidateHash) {
        throw 'Installer bytes changed during upgrade validation.'
    }
    Write-Host 'Candidate uninstall preserved the isolated research data byte-for-byte.'
} finally {
    try {
        if (Test-Path -LiteralPath $uninstall -PathType Leaf) {
            $cleanup = Start-Process -FilePath $uninstall -ArgumentList '/S' -Wait -PassThru
            if ($cleanup.ExitCode -ne 0) { throw "Installer cleanup returned $($cleanup.ExitCode)." }
        }
    } finally {
        Remove-Item -LiteralPath $root -Recurse -Force
    }
}

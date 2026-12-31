# Copyright 2026 VKrishna04
# SPDX-License-Identifier: Apache-2.0

# Try dev-prune without installing it. Dry run only: nothing is deleted.
#
#   iwr -useb https://devprune.vkrishna04.me/try.ps1 | iex
#
# Downloads the latest release into a temporary folder, checks its SHA-256, lists what a
# prune would reclaim, and removes the folder again. The registry goes into that folder
# too, and setup is switched off: no PATH change, scheduled task or Git hook.
# To scan one folder instead of guessing: $env:DEV_PRUNE_TRY_PATH = 'D:\Code'

# One script block, so a truncated download is a parse error and not half a script.
& {
    $ErrorActionPreference = 'Stop'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repo = 'Life-Experimentalist/dev-prune'
    $resp = Invoke-WebRequest -Uri "https://github.com/$repo/releases/latest" -Method Head -UseBasicParsing
    $url = if ($resp.BaseResponse.ResponseUri) { $resp.BaseResponse.ResponseUri.AbsoluteUri } else { $resp.BaseResponse.RequestMessage.RequestUri.AbsoluteUri }
    if ($url -notmatch '/tag/v([^/]+)$') { throw 'Could not find the latest release.' }
    $version = $Matches[1]

    $native = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    $arch = switch ($native) {
        'AMD64' { 'x64' }
        'ARM64' { 'arm64' }
        'x86'   { 'x86' }
        default { throw "No release for $native. Build from source: cargo install dev-prune" }
    }

    $dir = Join-Path ([IO.Path]::GetTempPath()) ('dev-prune-try-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $dir | Out-Null
    $saved = @{}
    $vars = @{ DEV_PRUNE_CONFIG_DIR = (Join-Path $dir 'config'); DEV_PRUNE_NO_AUTO_SETUP = '1'; DEV_PRUNE_OFFLINE = '1'; DEV_PRUNE_NO_TUI = '1' }
    try {
        $asset = "dev-prune-v$version-windows-$arch.zip"
        $base = "https://github.com/$repo/releases/download/v$version"
        $zip = Join-Path $dir $asset
        Write-Host "-> Downloading $asset to a temporary folder" -ForegroundColor Cyan
        Invoke-WebRequest -Uri "$base/$asset" -OutFile $zip -UseBasicParsing
        Invoke-WebRequest -Uri "$base/$asset.sha256" -OutFile "$zip.sha256" -UseBasicParsing
        $expected = ((Get-Content -Path "$zip.sha256" -Raw).Trim() -split '\s+')[0]
        if ((Get-FileHash -Path $zip -Algorithm SHA256).Hash -ne $expected) { throw 'Checksum mismatch. Nothing was run.' }
        Expand-Archive -Path $zip -DestinationPath $dir -Force
        $exe = Join-Path $dir 'dev-prune.exe'

        foreach ($name in $vars.Keys) {
            $saved[$name] = [Environment]::GetEnvironmentVariable($name)
            [Environment]::SetEnvironmentVariable($name, $vars[$name])
        }
        # dev-prune writes progress to stderr, which 'Stop' would treat as a failure.
        $ErrorActionPreference = 'Continue'
        if ($env:DEV_PRUNE_TRY_PATH) { & $exe init $env:DEV_PRUNE_TRY_PATH } else { & $exe init --auto }
        & $exe status
        # In the temporary config only: list recent repositories too, so the trial has something to show.
        foreach ($key in 'idle_days', 'build_idle_days') { & $exe config set $key 0 | Out-Null }
        Write-Host 'The list below includes repositories you used recently. A real run waits until they are idle.'
        & $exe run --dry-run

        Write-Host ''
        Write-Host 'That was a dry run. Nothing was deleted and nothing was installed.' -ForegroundColor Green
        Write-Host 'Keep it:  iwr -useb https://devprune.vkrishna04.me/install.ps1 | iex'
    } finally {
        foreach ($name in $saved.Keys) { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
        Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

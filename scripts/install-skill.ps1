# Copyright 2026 VKrishna04
# SPDX-License-Identifier: Apache-2.0

# Global AI Skill Installer for dev-prune (PowerShell)
# Usage: powershell -ExecutionPolicy Bypass -File scripts/install-skill.ps1
#
# The skill is SKILL.md plus a references\ folder beside it, so both are copied from
# whichever source is used.

$ErrorActionPreference = 'Stop'

$SkillDir = Join-Path $HOME '.agents\skills\dev-prune'
if (-not (Test-Path $SkillDir)) {
    New-Item -ItemType Directory -Force -Path $SkillDir | Out-Null
}

$AppSrc = Join-Path $env:APPDATA 'dev-prune'
$RepoSrc = Join-Path $PSScriptRoot '..\.agents\skills\dev-prune'

$Src = $null
if (Test-Path (Join-Path $AppSrc 'SKILL.md')) {
    $Src = $AppSrc
} elseif (Test-Path (Join-Path $RepoSrc 'SKILL.md')) {
    $Src = $RepoSrc
}

if ($Src) {
    Copy-Item -Path (Join-Path $Src 'SKILL.md') -Destination (Join-Path $SkillDir 'SKILL.md') -Force
    $Refs = Join-Path $Src 'references'
    if (Test-Path $Refs) {
        $RefsDest = Join-Path $SkillDir 'references'
        New-Item -ItemType Directory -Force -Path $RefsDest | Out-Null
        Copy-Item -Path (Join-Path $Refs '*.md') -Destination $RefsDest -Force
    }
}

# Copy to Antigravity config directory if present
$GeminiDir = Join-Path $HOME '.gemini\config\skills\dev-prune'
if (Test-Path (Join-Path $HOME '.gemini\config')) {
    New-Item -ItemType Directory -Force -Path $GeminiDir | Out-Null
    Copy-Item -Path (Join-Path $SkillDir 'SKILL.md') -Destination (Join-Path $GeminiDir 'SKILL.md') -Force
    $SkillRefs = Join-Path $SkillDir 'references'
    if (Test-Path $SkillRefs) {
        $GeminiRefs = Join-Path $GeminiDir 'references'
        New-Item -ItemType Directory -Force -Path $GeminiRefs | Out-Null
        Copy-Item -Path (Join-Path $SkillRefs '*.md') -Destination $GeminiRefs -Force
    }
}

Write-Host ('[OK] dev-prune AI Skill installed to ' + $SkillDir + '\SKILL.md') -ForegroundColor Green
Write-Host ''
Write-Host 'Run `devp skill` in terminal to display AI onboarding prompts anytime.' -ForegroundColor Cyan

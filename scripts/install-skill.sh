#!/usr/bin/env sh
# Copyright 2026 VKrishna04
# SPDX-License-Identifier: Apache-2.0

# Global AI Skill Installer for dev-prune (Bash / Zsh)
#
# The skill is SKILL.md plus a references/ folder beside it, so both are copied from
# whichever source is used.
set -e

SKILL_DIR="$HOME/.agents/skills/dev-prune"
mkdir -p "$SKILL_DIR"

APP_SRC="$HOME/.config/dev-prune"
REPO_SRC="$(dirname "$0")/../.agents/skills/dev-prune"

if [ -f "$APP_SRC/SKILL.md" ]; then
    SRC="$APP_SRC"
elif [ -f "$REPO_SRC/SKILL.md" ]; then
    SRC="$REPO_SRC"
else
    SRC=""
fi

if [ -n "$SRC" ]; then
    cp "$SRC/SKILL.md" "$SKILL_DIR/SKILL.md"
    if [ -d "$SRC/references" ]; then
        mkdir -p "$SKILL_DIR/references"
        cp "$SRC/references/"*.md "$SKILL_DIR/references/"
    fi
fi

# Copy to Antigravity config directory if present
GEMINI_DIR="$HOME/.gemini/config/skills/dev-prune"
if [ -d "$HOME/.gemini/config" ]; then
    mkdir -p "$GEMINI_DIR"
    cp "$SKILL_DIR/SKILL.md" "$GEMINI_DIR/SKILL.md"
    if [ -d "$SKILL_DIR/references" ]; then
        mkdir -p "$GEMINI_DIR/references"
        cp "$SKILL_DIR/references/"*.md "$GEMINI_DIR/references/"
    fi
fi

echo "✓ dev-prune AI Skill installed to $SKILL_DIR/SKILL.md"
echo ""
echo "Run 'devp skill' in terminal to display AI onboarding prompts anytime."

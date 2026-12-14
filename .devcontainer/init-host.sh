#!/usr/bin/env bash
# Runs on the Mac (initializeCommand). $1 = project folder name.
set -euo pipefail

# Per-project network, so different projects' containers can't reach each other
docker network create "devnet-$1" >/dev/null 2>&1 || true

# Bind mounts fail if the source doesn't exist, so create empty placeholders if needed
mkdir -p "$HOME/.claude/commands" "$HOME/.claude/agents" "$HOME/.claude/skills" \
         "$HOME/.claude/plugins" "$HOME/.claude/skills-inbox"
[ -f "$HOME/.claude/CLAUDE.md" ] || touch "$HOME/.claude/CLAUDE.md"
[ -f "$HOME/.claude/settings.json" ] || echo '{}' > "$HOME/.claude/settings.json"
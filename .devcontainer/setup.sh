#!/usr/bin/env bash
# Runs inside the container once after creation (postCreateCommand).
# Only per-container steps - anything that can be installed once belongs in the Dockerfile.
# Shared by all projects - project-specific installs go in the Dockerfile, per-container steps in project-setup.sh.
set -euo pipefail
export PATH="$HOME/.local/bin:$PATH"
HERE="$(cd "$(dirname "$0")" && pwd)"

# FIRST, before anything that can fail: fix ownership of root-owned mount points
bash "$HERE/fix-perms.sh"

# jq, Claude Code, uv and trafilatura are installed in the image (see Dockerfile)

# Skip the onboarding wizard, since auth comes from CLAUDE_CODE_OAUTH_TOKEN
if [ ! -f ~/.claude.json ]; then
  echo '{"hasCompletedOnboarding": true}' > ~/.claude.json
fi

# Link the Mac's config read-only: edits on the Mac show up here immediately
HOST=/mnt/host-claude
for item in commands agents skills; do
  if [ -e "$HOST/$item" ]; then
    ln -sfn "$HOST/$item" ~/.claude/"$item"
  fi
done

# CLAUDE.md: a container-only file that imports the Mac's global CLAUDE.md
# plus this project's container-context.md (rules for working inside the container)
rm -f ~/.claude/CLAUDE.md
cat > ~/.claude/CLAUDE.md << EOF
@$HOST/CLAUDE.md
@$HERE/container-context.md
EOF

# settings.json is copied instead, so Claude can save container-local changes
# (e.g. "always allow" permissions) without touching the Mac's file
if [ -f "$HOST/settings.json" ] && [ ! -f ~/.claude/settings.json ]; then
  cp "$HOST/settings.json" ~/.claude/settings.json
  # Hooks may call tools by their macOS Homebrew path (e.g. rtk) - use the container's PATH instead
  sed -i -E 's#(/opt/homebrew|/usr/local)/bin/(rtk)\b#\2#g' ~/.claude/settings.json
fi

# Plugins: re-create the Mac's marketplaces and enabled plugins inside the container.
# (The Mac's installed copies can't be reused - they reference macOS paths.)
MARKETS="$HOST/plugins/known_marketplaces.json"
if [ -f "$MARKETS" ]; then
  jq -r 'to_entries[] | .value.source
         | if .source == "github" then .repo
           elif .source == "git" or .source == "url" then .url
           else empty end' "$MARKETS" |
  while read -r src; do
    claude plugin marketplace add "$src" || echo "WARN: could not add marketplace $src"
  done
fi

if [ -f ~/.claude/settings.json ]; then
  jq -r '.enabledPlugins // {} | to_entries[] | select(.value == true) | .key' ~/.claude/settings.json |
  while read -r plugin; do
    claude plugin install "$plugin" || echo "WARN: could not install plugin $plugin"
  done
fi

# Project-specific extras, if this project has any
if [ -f "$HERE/project-setup.sh" ]; then
  bash "$HERE/project-setup.sh"
fi
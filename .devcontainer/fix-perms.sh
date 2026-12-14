#!/usr/bin/env bash
# Runs at container creation (from setup.sh) and at every start (postStartCommand).
# Docker creates mount points and named volumes inside the home folder as root
# (~/.claude, ~/.claude/projects, ~/.gradle, ...). Give them all to our user.
# Two levels deep covers every mount point; contents of the Mac's bind mounts aren't touched.
sudo find "$HOME" -maxdepth 2 -user root -exec chown "$(id -u):$(id -g)" {} + 2>/dev/null || true
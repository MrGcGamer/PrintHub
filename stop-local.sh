#!/usr/bin/env bash
# Stops what start-local.sh started, keeping data/local. Usage: stop-local.sh
set -u

cd "$(dirname "$0")" || exit 1
D=data/local

for name in serve printer; do
  pid_file=$D/$name.pid
  [ -f "$pid_file" ] || continue
  pid=$(cat "$pid_file")
  # SIGTERM lets serve shut down gracefully; wait for it rather than racing the next start.
  if kill -TERM "$pid" 2>/dev/null; then
    for _ in {1..50}; do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
  fi
  rm -f "$pid_file"
done
echo "printhub stopped; data kept in $D"

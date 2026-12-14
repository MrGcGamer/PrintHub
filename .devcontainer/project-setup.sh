#!/usr/bin/env bash
# Rust extras - called at the end of setup.sh.
set -euo pipefail

# Docker creates the cargo-registry volume's mount point as root. The ownership is
# stored in the volume, so doing this once per container is enough.
sudo chown "$(id -u):rustlang" /usr/local/cargo/registry

# sqlx-cli applies migrations and writes .sqlx/ (see CLAUDE.md). Installed here rather than
# in the Dockerfile because cargo comes from the rust feature, which is added after the
# Dockerfile is built. Keep the version equal to the sqlx crate in Cargo.lock.
if ! command -v sqlx >/dev/null; then
  cargo install sqlx-cli --version 0.9.0 --no-default-features --features sqlite,rustls --locked
fi

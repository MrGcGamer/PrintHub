FROM mcr.microsoft.com/devcontainers/base:trixie

# ---- Shared layers: keep these identical in every project ----
# Docker caches each step. Identical steps are also reused ACROSS projects,
# so a new project only builds the part below that differs.

# System packages (jq is used by setup.sh to read the Mac's plugin list)
RUN apt-get update \
    && apt-get install -y --no-install-recommends jq \
    && rm -rf /var/lib/apt/lists/*

# User-level tools, installed as vscode into ~/.local (baked into the image)
USER vscode
ENV PATH="/home/vscode/.local/bin:${PATH}"
RUN curl -fsSL https://claude.ai/install.sh | bash
RUN curl -LsSf https://astral.sh/uv/install.sh | sh \
    && uv tool install trafilatura
# rtk: compresses command output before Claude reads it (https://github.com/rtk-ai/rtk).
# The Claude Code hook comes from the Mac's settings.json; this provides the binary.
RUN curl -fsSL https://raw.githubusercontent.com/rtk-ai/rtk/refs/heads/master/install.sh | sh \
    && rtk --version
USER root

# ---- Project-specific layers: add them below ----
# Headless Chromium for the layout tests (crates/printhub/tests/ui/layout.py). The version must
# match the script's Playwright pin. The system libraries need root; the browser goes in
# ~/.cache/ms-playwright, where `uv run` of the script looks for it.
RUN uvx --from playwright==1.66.0 playwright install-deps chromium-headless-shell \
    && rm -rf /var/lib/apt/lists/*
USER vscode
RUN uvx --from playwright==1.66.0 playwright install --only-shell chromium
USER root

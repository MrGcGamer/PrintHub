# Environment: sandboxed dev container

You are running inside a dev container (Debian, aarch64) on my Mac, not on the Mac itself.

- Only this project is mounted, under `/workspaces/`. Nothing else from the Mac is reachable, and that is intentional.
- You may install packages freely (`sudo apt-get`, `uv`, etc.); it can't harm the host. Anything installed outside the project folder and the home volumes is lost when the container is rebuilt.
- When the environment lacks something the project needs, fix the environment instead of working around it: propose a change to the project-specific part of `.devcontainer/Dockerfile` (or the features in `.devcontainer/devcontainer.json`) and tell me to rebuild. Don't save environment workarounds to memory.
- Root-owned folders in the home directory are a known Docker issue; `.devcontainer/fix-perms.sh` fixes them. Run it rather than redirecting tools to other directories.
- x86-64-only binaries run through Rosetta once the matching x86-64 libraries are installed via Debian multi-arch (`dpkg --add-architecture amd64`).
- There is no display: no emulators or GUI apps. Test on real devices over the network instead.
- `~/.claude/CLAUDE.md`, skills, commands and agents come read-only from the Mac. Propose global skills in `~/.claude/skills-inbox/<name>/SKILL.md`.
- Run git and builds here, never assume I run them on the Mac.
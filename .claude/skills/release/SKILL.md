---
name: release
description: Make and check the installable packages
---

1. Run the build skill, then boot-test with a new instance.
2. Set the version in `Cargo.toml`. Run `scripts/package.sh`; results are in `.local/dist` with `SHA256SUMS`.
3. Check: unpack the tar and run `./install.sh` with a test `HOME`; `rpm -qpl`; `halcyon.exe check` in Wine.
4. Update `docs/PROGRESS.md` and commit. Never push or publish; the owner does that.

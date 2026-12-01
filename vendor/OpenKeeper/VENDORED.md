# Vendored OpenKeeper reference

This directory is a source snapshot of the Java original that the Rust port is
verified against:

- repository: <https://github.com/tonihele/OpenKeeper>
- commit: `59356d5e84e70f66af8669be54531a5e1f878f60`
  (2026-11-28, "Let a worker count as full short of the gold it can carry, as DK II does (#1419)")
- contents: everything except `.git`, `build`, `.gradle`, `out`, `.idea`
- license: GNU GPL-3.0 (see `LICENSE`), © Toni Helenius and contributors

The Rust workspace is GPL-3.0-or-later as well, so keeping the reference here
does not change the license of either side.

CI builds its `java-reference` parity job from this snapshot, so the reference
is pinned by the repository itself and does not depend on a network checkout.

## Updating the snapshot

```powershell
# in a clone of tonihele/OpenKeeper at the wanted commit, without submodules
robocopy <openkeeper-clone> vendor\OpenKeeper /E /XD .git build .gradle out .idea
```

Then update the commit above and re-run the parity workflow.

## What is not here

Dungeon Keeper 2 game data (`Data/*.kwd`, WAD archives, sounds, movies) is
© Electronic Arts and is **not** distributed with this repository. It is read
from a local DK2 installation as described in the top-level `README.md`.
The Java project's own `assets/` (shaders, UI textures, project models) are part
of the GPL original and are included in this snapshot.

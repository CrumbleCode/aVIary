# aVIary

A friendly mod manager for Windows: browse mods, install them with one click, switch them on and off, update and remove them cleanly. No folders, no READMEs, no DLLs to understand.

aVIary reads a curated, signed list of mods ([aVIary-registry](https://github.com/crumblecode/aVIary-registry)). Mods stay hosted by their own authors on GitHub; every download is pinned by SHA-256. aVIary never contains or downloads game files, builds or runners, and never runs the scripts that come with a mod. A mod's own program (such as a co-op launcher) starts only when you press its button, and a mod's own installer only when you install or remove that mod; both only if they are still the exact file that was checked.

## Stack

- [Tauri 2](https://tauri.app) desktop shell (Rust backend, WebView2)
- React + TypeScript + Vite frontend
- Rust workspace: `crates/core` (engine), `crates/cli` (`aviary-cli`), `registry-tools`

## Layout

```
crates/core/      engine: registry, detection, download, verification, deploy, state
crates/cli/       aviary-cli: every core function on the command line
app/              Tauri 2 app (src-tauri = thin layer over core, src = React UI)
registry-tools/   validator, index builder, signer (used by the registry CI)
fixtures/         fake build folders and test mod zips (no real game files)
```

## Mod lists and sources

- **Mod lists**: save which mods are on as a named list (a co-op set, a god-mode playthrough) and switch your whole set in one click. Share a list as one line of text (`AVIARY-LIST:…`); importing it installs the mods that are missing, and the mods to skip can be unticked. **From another install** brings the active list of another build you have set up straight into this one.
- **Versions**: pick an older release of a mod on its page; the newest is the default.
- **Favorites**: the star of a mod keeps it under Favorites. Its number is the stars on GitHub plus the favorites in aVIary. No account needed.
- **Mods that are not in the list**: My mods → Add a mod takes a GitHub link (aVIary follows its releases) or a file from your PC, also by dropping it on the page. aVIary works out where the files go and which helper they need. These mods show as not checked by aVIary.
- **Other mod lists**: someone else's list, signed or not, is added under Settings → Mod lists.

## Integrations

- **Americas Launcher**: when it is installed, aVIary can read its settings (game folder, runner folders, language) and offer to use them, so you do not have to pick folders again. aVIary only reads them and never changes Americas Launcher's files.
- **AmericasM**: Servers lists the public servers of [AmericasM](https://americasm.tech), a multiplayer that is a program of its own. aVIary asks for the list when you open that page or press Refresh, never at start. Join opens the server in the AmericasM on your PC; aVIary does not download it.

## Disclaimer

Not affiliated with Rockstar Games or Take-Two Interactive. Contains no game files. Use only your own legally obtained copy.

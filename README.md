![oxsweep](assets/banner.svg)

[![Rust 2024](https://img.shields.io/badge/Rust-2024-F74C00?style=flat)](https://doc.rust-lang.org/edition-guide/rust-2024/)
[![License: MIT](https://img.shields.io/badge/License-MIT-D97706?style=flat)](LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/oxcorp-id/oxsweep/ci.yml?branch=main&style=flat&label=CI)](https://github.com/oxcorp-id/oxsweep/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/oxsweep?style=flat)](https://crates.io/crates/oxsweep)
[![Platform: Linux | macOS | Windows](https://img.shields.io/badge/Platform-Linux%20%7C%20macOS%20%7C%20Windows-1A202C?style=flat)](#installation)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/oxsweep/)

oxsweep scans a directory once, in parallel, and gives you three views of the result: stale build artifacts, global developer and AI caches, and an `ncdu`-style explorer of everything else.
Projects you touched in the last 24 hours are locked, and deletions go to the OS Trash unless you ask otherwise.

```text
oxsweep  /home/me/code
files 412,551   disk 87.2 GiB   stale >30d 14.3 GiB   selected 3 / 11.8 GiB   scan 1.9s   errors 0
[1: Build Artifacts 42] [2: Global Caches 9] [3: Disk Explorer 18]
┌ Build artifacts   filter All   sort Size ↓ ───────────────────────────────────────────────┐
│        Ecosystem        Size                    Age  Status         Path                 │
│▌[x]    Rust          8.4 GiB  ████████████  112d ago  [STALE >30d]   old-engine/target    │
│ [LOCK] Node          2.1 GiB  ███░░░░░░░░░    2h ago  [ACTIVE]       web/node_modules     │
│ [x]    Python        1.9 GiB  ███░░░░░░░░░   47d ago  [STALE >30d]   ml-lab/.venv         │
│ [x]    Rust          1.5 GiB  ██░░░░░░░░░░   63d ago  [STALE >30d]   cli-proto/target     │
│ [ ]    JVM         612.0 MiB  █░░░░░░░░░░░    9d ago                 android/build        │
└──────────────────────────────────────────────────────────────────────────────────────────┘
tab view  ↑↓ move  space select  a stale  f filter  s sort  / search  d trash  D delete  q quit
```

## How it compares

|                                      | `du -sh` | `ncdu`   | `kondo`        | `oxsweep`               |
| ------------------------------------ | -------- | -------- | -------------- | ----------------------- |
| Parallel streaming scan              | no       | opt-in   | no             | yes (`jwalk` + `rayon`) |
| Interactive drill-down explorer      | no       | yes      | no             | yes                     |
| Age-aware `[ACTIVE]` project lock    | no       | no       | age filter only | yes                    |
| Global dev and AI caches view        | no       | no       | no             | yes                     |
| Deletes to OS Trash by default       | n/a      | no       | no             | yes                     |
| Headless JSON for scripts and cron   | no       | export   | no             | yes                     |

## Installation

Linux and macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/oxcorp-id/oxsweep/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/oxcorp-id/oxsweep/main/install.ps1 | iex
```

Prebuilt binary through cargo-binstall:

```sh
cargo binstall oxsweep
```

From source:

```sh
cargo install oxsweep
```

The shell installer puts `oxsweep` in `/usr/local/bin` when writable, otherwise `~/.local/bin`. The PowerShell installer uses `%USERPROFILE%\.local\bin` and adds it to your user `PATH`. Both verify the SHA-256 checksum before installing. Set `OXSWEEP_VERSION=v0.1.0` to pin a release.

### Manual download

Each [release](https://github.com/oxcorp-id/oxsweep/releases) ships an archive and a `.sha256` file per target:

| Target                        | Archive                                     |
| ----------------------------- | ------------------------------------------- |
| Linux x86_64                  | `oxsweep-x86_64-unknown-linux-gnu.tar.gz`   |
| Linux ARM64                   | `oxsweep-aarch64-unknown-linux-gnu.tar.gz`  |
| macOS Intel                   | `oxsweep-x86_64-apple-darwin.tar.gz`        |
| macOS Apple silicon           | `oxsweep-aarch64-apple-darwin.tar.gz`       |
| Windows x86_64                | `oxsweep-x86_64-pc-windows-msvc.zip`        |

```sh
target=x86_64-unknown-linux-gnu
curl -fsSLO https://github.com/oxcorp-id/oxsweep/releases/latest/download/oxsweep-$target.tar.gz
curl -fsSLO https://github.com/oxcorp-id/oxsweep/releases/latest/download/oxsweep-$target.tar.gz.sha256
sha256sum -c oxsweep-$target.tar.gz.sha256   # macOS: shasum -a 256 -c
tar -xzf oxsweep-$target.tar.gz && install -m 755 oxsweep ~/.local/bin/
```

On Windows, compare `(Get-FileHash oxsweep-x86_64-pc-windows-msvc.zip).Hash` with the `.sha256` file.

## Usage

```sh
oxsweep                # scan the current directory in the TUI
oxsweep ~/code         # scan a specific directory
oxsweep -x /           # whole disk, without crossing into other filesystems
```

The interface opens immediately and fills in as the scan streams. All three tabs read from the same in-memory tree, so switching tabs never rescans.

### Keybindings

| Key                      | Action                                                              |
| ------------------------ | ------------------------------------------------------------------- |
| `Tab`, `1` `2` `3`       | Switch between Build Artifacts, Global Caches and Disk Explorer     |
| `↑` `↓`, `j` `k`         | Move between rows (`PgUp` `PgDn` `g` `G` jump)                      |
| `Enter`, `→`, `l`        | Open the highlighted directory (Disk Explorer)                      |
| `Backspace`, `←`, `h`    | Go up to the parent directory (Disk Explorer)                       |
| `Space`                  | Toggle selection; `[LOCK]` rows cannot be selected                  |
| `a`                      | Select every stale artifact, skipping active projects               |
| `s`                      | Cycle sort: `Size ↓`, `Age ↓`, `Name ↑`                             |
| `f`                      | Cycle ecosystem filter: All, Rust, Node, Python, Other              |
| `/`                      | Live search in the current view (`Enter` keeps it, `Esc` clears)    |
| `d`                      | Move the selection, or the highlighted row, to the OS Trash         |
| `Shift+D`                | Delete permanently, after a warning                                 |
| `o`                      | Open another folder: type a path, or browse with the arrow keys     |
| `r`                      | Rescan                                                              |
| `q`, `Esc`               | Quit                                                                |

Every deletion asks for confirmation with the item count and total size. Sizes in all views update as soon as a deletion finishes.

### CLI flags and automation

| Flag                   | Meaning                                                                      |
| ---------------------- | ---------------------------------------------------------------------------- |
| `--dry-run`            | List what would be removed, delete nothing                                   |
| `--json`               | Print a JSON report (implies headless; deletes nothing without `--clean`)    |
| `--clean`              | Remove stale artifacts without the TUI, moving them to the Trash             |
| `--permanent`          | With `--clean`, delete permanently instead                                   |
| `--older-than <AGE>`   | Stale threshold, e.g. `30d`, `12h`, `2w` (default `30d`)                     |
| `--include-active`     | Allow artifacts of projects modified in the last 24 hours                    |
| `-x`, `--one-file-system` | Do not cross into other mounted filesystems                               |
| `--caches`             | Headless: include global caches in the report and in `--clean`               |

```sh
# What would a 30-day sweep free?
oxsweep --dry-run --older-than 30d ~/code

# Machine-readable report including caches
oxsweep --dry-run --json --caches ~ > oxsweep-report.json

# Weekly cron: trash artifacts untouched for 60 days
0 9 * * 1  oxsweep --clean --older-than 60d ~/code
```

Exit status is `0` on success and `2` if any deletion failed.

### Safety

- A project's age comes from its sources and manifests (`Cargo.toml`, `package.json`, `pyproject.toml`, `src/`, and so on), not from the build folder, so a recent `cargo build` does not make an abandoned project look fresh.
- Projects modified in the last 24 hours show `[ACTIVE]` and cannot be selected unless you pass `--include-active`.
- A folder only counts as an artifact when the ecosystem's marker file is next to it. A `target/` without `Cargo.toml` or `pom.xml` is left alone.
- `/proc`, `/sys`, `/dev` and `/run` are never walked. Symlinks are not followed and hard links are counted once.
- The filesystem root, your home directory and any folder that contains it are refused as deletion targets.
- Items in the Trash still use disk space until you empty it.

## Supported artifacts and caches

| Ecosystem | Directory                                                           | Requires next to it                     |
| --------- | ------------------------------------------------------------------- | --------------------------------------- |
| Rust      | `target/`                                                           | `Cargo.toml`                            |
| Node      | `node_modules/`, `.next/`, `.nuxt/`, `.svelte-kit/`, `.turbo/`, `.parcel-cache/`, `.angular/` | `package.json` |
| Python    | `.venv/`, `venv/`                                                   | `pyvenv.cfg` inside                     |
| Python    | `__pycache__/`, `.pytest_cache/`, `.mypy_cache/`, `.ruff_cache/`    | nothing                                 |
| Python    | `.tox/`                                                             | `tox.ini`, `pyproject.toml` or `setup.cfg` |
| JVM       | `target/`                                                           | `pom.xml`                               |
| JVM       | `build/`, `.gradle/`                                                | `build.gradle(.kts)` or `settings.gradle(.kts)` |
| Flutter   | `build/`, `.dart_tool/`                                             | `pubspec.yaml`                          |
| .NET      | `bin/`, `obj/`                                                      | `*.csproj`, `*.fsproj` or `*.vbproj`    |

Global caches, shown when present:

| Cache                    | Location                                                           |
| ------------------------ | ------------------------------------------------------------------ |
| Cargo                    | `~/.cargo/registry/cache`, `~/.cargo/registry/src`, `~/.cargo/git/checkouts` (`$CARGO_HOME`) |
| npm                      | `~/.npm/_cacache`, `%LOCALAPPDATA%\npm-cache`                       |
| pnpm                     | `~/.pnpm-store`, `~/.local/share/pnpm/store`, `~/Library/pnpm/store` |
| Yarn                     | `<cache>/yarn`                                                     |
| pip                      | `~/.cache/pip`, `<cache>/pip`                                      |
| uv                       | `~/.cache/uv`, `<cache>/uv`                                        |
| Gradle                   | `~/.gradle/caches`                                                 |
| Maven                    | `~/.m2/repository`                                                 |
| Go                       | `~/go/pkg/mod/cache` (`$GOPATH`), `<cache>/go-build`               |
| Hugging Face             | `~/.cache/huggingface/hub` (`$HF_HOME`)                            |
| PyTorch                  | `~/.cache/torch`                                                   |
| Playwright               | `~/.cache/ms-playwright`, `<cache>/ms-playwright`                  |

`<cache>` is `~/.cache` on Linux, `~/Library/Caches` on macOS and `%LOCALAPPDATA%` on Windows.

## Building

```sh
cargo build --release
cargo test
```

`src/core` has no terminal dependencies; `src/tui` is the ratatui front end.

## License

MIT © 2026 ncholis

## Community

[Contribute](CONTRIBUTING.md) · [Code of conduct](CODE_OF_CONDUCT.md) · [Security](SECURITY.md) · [Changes](CHANGELOG.md)

[Support](SUPPORT.md) · [Ko-fi](https://ko-fi.com/ncholis) · [Saweria](https://saweria.co/ncholis)

## Trademarks and forks

[Branding and independent builds](TRADEMARK.md)

# locate

Fast file search TUI for Windows, inspired by [Everything](https://www.voidtools.com/).

![Rust](https://img.shields.io/badge/rust-stable-orange)
![Platform](https://img.shields.io/badge/platform-windows-blue)
[![Build](https://github.com/maarccorresa/locate/actions/workflows/build.yml/badge.svg)](https://github.com/maarccorresa/locate/actions/workflows/build.yml)

## Features

- Fuzzy search across all drives in real time
- Parallel indexing + parallel search (rayon)
- `Ctrl+C` — copy file path to clipboard
- `Enter` — open file with default app
- `Esc` — quit

## Usage

```
launch.bat
```

Or directly:

```
target\x86_64-pc-windows-gnu\release\locate.exe
```

## Keybindings

| Key | Action |
|-----|--------|
| Type | Search |
| `↑` / `↓` | Navigate |
| `PgUp` / `PgDn` | Scroll fast |
| `Enter` | Open file |
| `Ctrl+C` | Copy path |
| `Esc` | Quit |

## Build

```bash
cargo build --release
```

Requires Rust with `x86_64-pc-windows-gnu` target.

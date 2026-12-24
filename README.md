# xray — a local X-Ray for Docker images and binaries

[![license: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![rust: 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![ratatui: 0.30](https://img.shields.io/badge/ratatui-0.30-cyan.svg)](https://ratatui.rs)

A Rust TUI (`ratatui` + Docker API via `bollard`) that shows **what exactly** eats space inside a
Docker image or a compiled binary, and uses static analysis to suggest which layers, files and
sections you can cut without breaking the build.

![xray demo: summary → layers → files → hints](docs/screenshots/demo.gif)

<sub><code>xray demo</code>: flipping through summary / layers / files / hints and scrolling.</sub>

![xray: summary for redis:7-alpine](docs/screenshots/summary.png)

| hints | layers |
|---|---|
| ![xray: hints](docs/screenshots/hints.png) | ![xray: layers](docs/screenshots/layers.png) |

<sub>summary and layers — a real <code>redis:7-alpine</code> image pulled from Docker Hub; hints — <code>xray demo</code>.</sub>

![xray: binary analysis of its own release build](docs/screenshots/binary.png)

<sub><code>xray binary ./target/release/xray</code> — ELF sections by category, runtime detection and the Rust size hint; works the same for PE and Mach-O.</sub>

## Features

- **Docker images** — browse local images, analyze with a single Enter. Export goes through the
  Docker API (`GET /images/{name}/get`), the archive is streamed into a temp file and parsed
  without loading it into RAM.
- **Offline** — `xray image ./image.tar` understands `docker save` archives (classic format) and
  OCI layouts (the new containerd image store), including gzip layers.
- **Binaries** — `xray binary ./app` (ELF, PE, Mach-O): sections grouped by category, dependencies,
  runtime detection (Rust / Go / native), honest savings estimates.
- **Layers** — size, archive weight, history command, file count, top directories.
- **Files** — top 150 files by size, tagged with the layer they live in.
- **Hints** — static analysis: `apt` lists, pip/npm/cargo caches, `node_modules`, `target/`,
  docs and locales, `-dev` packages, compilers; for binaries — DWARF, symbols, unwind tables,
  release profile. Every finding comes with potential savings, an explanation and a concrete fix.
- **Hidden waste** — whiteouts (`.wh.*`) and overwritten files: how many bytes sit dead in older
  layers.
- **Demo mode** — `xray demo`: built-in data, no Docker required (handy for screenshots and gifs).

## Install

Prebuilt binaries for Linux (x86_64, aarch64, x86_64-musl), macOS (Intel, Apple Silicon) and
Windows are attached to every [release](https://github.com/uduyrj/xray/releases) — grab the
archive for your platform, unpack, put `xray` in `$PATH`.

Or build from source:

```bash
cargo install --git https://github.com/uduyrj/xray
```

Requires Rust 1.88+ (ratatui 0.30, bollard 0.22).

## Usage

```bash
xray demo                       # demo without Docker
xray images                     # list local images
xray image nginx:latest         # analyze an image via the Docker API
xray image image.tar            # analyze a saved archive (docker save / OCI layout)
xray binary ./xray              # analyze a compiled binary
```

From a checkout the same works via `cargo run --release -- <args>`, and `cargo test` runs the
unit tests for parsers and heuristics.

Docker is only needed for online mode; Docker Desktop and `DOCKER_HOST` are supported.

## Controls

| Keys | Action |
|---|---|
| `↑`/`k`, `↓`/`j` | move through a list / scroll by a line |
| `PgUp`/`PgDn`, `Ctrl+U`/`Ctrl+D` | page up / down |
| `Home`/`End`, `g`/`G` | jump to top / bottom |
| `Tab`, `←`/`→`, `Shift+Tab` | switch tabs |
| `1`–`4` | jump straight to a tab (summary / layers / files / hints) |
| `Enter` | analyze the selected image |
| `Esc` | back to the list (quits from the list) |
| `r` | reload the image list |
| `?` | help |
| `q`, `Ctrl+C` | quit |

## How it works

```
CLI (clap) ──► App::new(mode) ──► worker::spawn(Job) ──► worker thread
                    ▲                                        │
                    │ mpsc::channel<Msg>                     ├─ docker.rs: bollard, export → tmp tar
                    │                                        ├─ image_analyzer.rs: tar → layers → findings
                    ▼                                        └─ binary_analyzer.rs: goblin → sections → findings
UI thread: poll() → terminal.draw(ui::render(&App)) → crossterm event::poll(80ms) → on_key → Action
```

- **The UI thread never blocks**: Docker, tar and file reads run on separate threads, results
  arrive over `mpsc`, and the worker spins its own tokio `current_thread` runtime.
- **Stateless rendering**: `ui::render` is a pure function of `&App`; detail screens are
  pre-built, pre-wrapped `Line<'static>` lists (scrolling doesn't depend on `Paragraph` wrapping).
- **Image**: two passes over the outer tar. The first indexes the archive and buffers small
  metadata (`manifest.json`, `index.json`, config, OCI blobs); the second parses the needed
  layers through `GzDecoder`. Regular files, whiteouts `.wh.<name>`, `.wh..wh..opq` and path
  overwrites are tracked; `history` is matched to layers by `empty_layer`.
- **Binary**: `goblin::Object::parse` → ELF/PE/Mach-O. For ELF, `SHT_NOBITS` (`.bss`) is virtual
  bytes and doesn't count toward file size. Categories: code, rodata, data, unwind, linkage,
  symbols, debug, resources, notes, other; the remainder is headers/padding/overlays.
- **Honest estimates**: sizes of removable sections are exact; "what LTO/`--gc-sections`/UPX
  might save" is marked `≈` and computed as a fraction of the file.

## What it looks for in images

| Rule | Where | Fix |
|---|---|---|
| APT lists / `.deb` cache | `var/lib/apt/lists`, `var/cache/apt` | `rm -rf /var/lib/apt/lists/*` and `apt-get clean` in the same `RUN` |
| apk / dnf / yum cache | `var/cache/apk`, `var/cache/dnf`, `var/cache/yum` | `apk add --no-cache`, `dnf clean all` |
| pip / npm / yarn / cargo / go / gradle / maven caches | `~/.cache/pip`, `~/.npm/_cacache`, `~/.cargo/registry`, … | `--no-cache-dir`, `npm cache clean --force`, multi-stage + cache mounts |
| `node_modules`, `target/` | any `/node_modules/`, `target/{debug,release}` | multi-stage, `npm ci --omit=dev`, copy only the build artifact |
| docs / man / info / locales | `usr/share/{doc,man,info,locale,i18n}` | `path-exclude` in dpkg, `localepurge`, slim base image |
| headers / `*.a` / `*.la` / `*.pc` / compilers | `usr/include`, `usr/lib/**`, `usr/bin/{gcc,make,cmake,…}` | keep `*-dev` packages and compilers in the builder stage only |
| hidden waste | overwrites and whiteouts in older layers | create and delete in the same `RUN`, reorder `COPY`/`RUN` |

Reporting threshold: ≥ 512 KB; severity — High (≥ 5% or ≥ 50 MB), Medium (≥ 1% or ≥ 5 MB), Low/Info.

## What it looks for in binaries

| Finding | Savings | Fix |
|---|---|---|
| DWARF debug sections | exact (sum of `.debug_*`) | `strip --strip-debug`, `debug = false` |
| static symbol table | exact (`.symtab` + `.strtab`) | `strip --strip-all`, `strip = true`, Go `-ldflags="-s -w"` |
| big unwind tables | ≈ 45% of `.eh_frame`/`.pdata` | `panic = "abort"`, `-fno-asynchronous-unwind-tables` |
| Rust binary | ≈ 20% of the file | `opt-level="z"`, `lto`, `codegen-units=1`, `panic="abort"` |
| bytes outside sections | 0 (info) | check for overlays; UPX — with caveats |

## Project layout

```
xray/
├─ Cargo.toml            # release profile tuned for size: opt-level="z", lto, strip, panic=abort
├─ docs/screenshots/     # README PNGs, captured from the real TUI output
├─ src/
│  ├─ main.rs            # CLI, ratatui init/restore, event loop
│  ├─ app.rs             # state, decode_key → Action → apply, worker polling
│  ├─ ui.rs              # rendering: image list, detail, help, bars, span-based progress bars
│  ├─ detail.rs          # tab builders (summary/layers/files/hints), line wrapping, palette
│  ├─ model.rs           # Finding, LayerInfo, ImageReport, BinaryReport, …
│  ├─ docker.rs          # bollard: list_images, export_image → temp tar
│  ├─ worker.rs          # Job / Msg, threads
│  ├─ image_analyzer.rs  # docker-save + OCI, layers, whiteouts, waste rules
│  ├─ binary_analyzer.rs # goblin: ELF/PE/Mach-O, section categories, heuristics
│  ├─ demo.rs            # synthetic data for `xray demo`
│  └─ fmt.rs             # human(bytes), bar(), truncate(), short_id()
```

## Limitations and roadmap

- zstd/bzip2 layers are detected and skipped with a note for now (support is the next step).
- Mach-O sections aren't parsed yet: format, architecture, entry point and libraries only.
- No "ELF binary → libraries in the image rootfs" resolution yet (the next logical step for an X-Ray).
- Planned: `--json` for CI (size gate), image diff, interactive directory tree.

## License

MIT

# xray — локальный «рентген» для Docker-образов и бинарников

[![license: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![rust: 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![ratatui: 0.30](https://img.shields.io/badge/ratatui-0.30-cyan.svg)](https://ratatui.rs)

TUI-утилита на Rust (`ratatui` + Docker API через `bollard`), которая показывает, **что именно**
съедает место в Docker-образе или скомпилированном бинарнике, и с помощью статического анализа
подсказывает, какие слои, файлы и секции можно вырезать без поломки сборки.

![xray: summary для redis:7-alpine](docs/screenshots/summary.png)

| hints | layers |
|---|---|
| ![xray: hints](docs/screenshots/hints.png) | ![xray: layers](docs/screenshots/layers.png) |

<sub>summary и layers — настоящий образ <code>redis:7-alpine</code>, вытащенный из Docker Hub; hints — <code>xray demo</code>.</sub>

## Что умеет

- **Образы Docker** — список локальных образов, анализ в один Enter. Экспорт идёт через Docker API
  (`GET /images/{name}/get`), архив стримится во временный файл и разбирается без загрузки в RAM.
- **Оффлайн** — `xray image ./image.tar` разбирает архив `docker save` (классический формат) и
  OCI-layout (новый containerd image store), включая gzip-слои.
- **Бинарники** — `xray binary ./app` (ELF, PE, Mach-O): секции по категориям, зависимости,
  определение рантайма (Rust / Go / native), честная оценка экономии.
- **Слои** — размер, вес в архиве, команда из истории, число файлов, топ-каталоги.
- **Файлы** — топ-150 файлов по размеру с указанием слоя, в котором они лежат.
- **Подсказки** — статический анализ: `apt`-листы, кэши pip/npm/cargo, `node_modules`, `target/`,
  доки и локали, `-dev`-пакеты, компиляторы; для бинарников — DWARF, символы, unwind-таблицы,
  профиль release. У каждой находки: потенциальная экономия, объяснение и конкретный фикс.
- **Скрытые потери** — белые ауты (`.wh.*`) и перезаписанные файлы: сколько байт лежит в старых
  слоях мёртвым грузом.
- **Демо-режим** — `xray demo`: встроенные данные, Docker не нужен (удобно для скриншотов и гифок).

## Сборка и запуск

```bash
cd xray
cargo run --release -- demo                 # демо без Docker
cargo run --release -- images               # список локальных образов
cargo run --release -- image nginx:latest   # анализ образа через Docker API
cargo run --release -- image image.tar      # анализ сохранённого архива (docker save)
cargo run --release -- binary target/release/xray   # анализ бинарника
cargo test                                  # юнит-тесты парсеров и эвристик
```

Требуется Rust 1.88+ (ratatui 0.30, bollard 0.22). Docker нужен только для онлайн-режима;
Docker Desktop и `DOCKER_HOST` поддерживаются.

## Управление

| Клавиши | Действие |
|---|---|
| `↑`/`k`, `↓`/`j` | движение по списку / скролл на строку |
| `PgUp`/`PgDn`, `Ctrl+U`/`Ctrl+D` | страница вверх / вниз |
| `Home`/`End`, `g`/`G` | в начало / в конец |
| `Tab`, `←`/`→`, `Shift+Tab` | переключение вкладок |
| `1`–`4` | переход сразу на вкладку (summary / layers / files / hints) |
| `Enter` | проанализировать выбранный образ |
| `Esc` | назад к списку (в списке — выход) |
| `r` | обновить список образов |
| `?` | справка |
| `q`, `Ctrl+C` | выход |

## Как это работает

```
CLI (clap) ──► App::new(mode) ──► worker::spawn(Job) ──► поток-воркер
                    ▲                                        │
                    │ mpsc::channel<Msg>                     ├─ docker.rs: bollard, export → tmp tar
                    │                                        ├─ image_analyzer.rs: tar → слои → findings
                    ▼                                        └─ binary_analyzer.rs: goblin → секции → findings
UI-поток: poll() → terminal.draw(ui::render(&App)) → crossterm event::poll(80ms) → on_key → Action
```

- **UI-поток ничего не блокирует**: Docker, tar и чтение файлов — в отдельных потоках, результаты
  приходят через `mpsc`, воркер крутит свой tokio `current_thread` рантайм.
- **Рендер без состояния**: `ui::render` — чистая функция от `&App`, экраны деталей — заранее
  собранные и обёрнутые `Line<'static>` (скролл не зависит от переносов `Paragraph`).
- **Образ**: два прохода по внешнему tar. Первый — индексация и мелкие метаданные
  (`manifest.json`, `index.json`, config, OCI-блобы), второй — разбор нужных слоёв через
  `GzDecoder`. Учитываются обычные файлы, белые ауты `.wh.<name>`, `.wh..wh..opq`,
  перезаписи путей; `history` сопоставляется слоям по `empty_layer`.
- **Бинарник**: `goblin::Object::parse` → ELF/PE/Mach-O. Для ELF `SHT_NOBITS` (`.bss`) — виртуальные
  байты, в размер файла не входят. Категории: code, rodata, data, unwind, linkage, symbols, debug,
  resources, notes, other; остаток — заголовки/выравнивание/оверлеи.
- **Честность оценок**: размеры удаляемых секций — точные; «сколько даст LTO/`--gc-sections`/UPX» —
  помечено `≈` и считается как доля от файла.

## Что ищет в образах

| Правило | Где ищем | Фикс |
|---|---|---|
| APT lists / `.deb` cache | `var/lib/apt/lists`, `var/cache/apt` | `rm -rf /var/lib/apt/lists/*` и `apt-get clean` в том же `RUN` |
| apk / dnf / yum cache | `var/cache/apk`, `var/cache/dnf`, `var/cache/yum` | `apk add --no-cache`, `dnf clean all` |
| pip / npm / yarn / cargo / go / gradle / maven кэши | `~/.cache/pip`, `~/.npm/_cacache`, `~/.cargo/registry`, … | `--no-cache-dir`, `npm cache clean --force`, multi-stage + cache mounts |
| `node_modules`, `target/` | любой `/node_modules/`, `target/{debug,release}` | multi-stage, `npm ci --omit=dev`, копировать только артефакт |
| docs / man / info / locales | `usr/share/{doc,man,info,locale,i18n}` | `path-exclude` в dpkg, `localepurge`, slim-база |
| headers / `*.a` / `*.la` / `*.pc` / компиляторы | `usr/include`, `usr/lib/**`, `usr/bin/{gcc,make,cmake,…}` | `*-dev` и компиляторы — только в builder-стадии |
| скрытые потери | перезаписи и whiteout в старых слоях | создавать и удалять в одном `RUN`, менять порядок `COPY`/`RUN` |

Порог показа: ≥ 512 КБ; важность — High (≥ 5% или ≥ 50 МБ), Medium (≥ 1% или ≥ 5 МБ), Low/Info.

## Что ищет в бинарниках

| Находка | Экономия | Фикс |
|---|---|---|
| DWARF debug-секции | точная (сумма `.debug_*`) | `strip --strip-debug`, `debug = false` |
| статическая таблица символов | точная (`.symtab` + `.strtab`) | `strip --strip-all`, `strip = true`, Go `-ldflags="-s -w"` |
| большие unwind-таблицы | ≈ 45% от `.eh_frame`/`.pdata` | `panic = "abort"`, `-fno-asynchronous-unwind-tables` |
| Rust-бинарник | ≈ 20% от файла | `opt-level="z"`, `lto`, `codegen-units=1`, `panic="abort"` |
| байты вне секций | 0 (инфо) | проверить оверлеи; UPX — с оговорками |

## Структура

```
xray/
├─ Cargo.toml            # release-профиль заточен под размер: opt-level="z", lto, strip, panic=abort
├─ docs/screenshots/     # PNG для README, сняты с вывода TUI
├─ src/
│  ├─ main.rs            # CLI, ratatui init/restore, цикл событий
│  ├─ app.rs             # состояние, decode_key → Action → apply, poll воркеров
│  ├─ ui.rs              # рендер: список образов, detail, help, бары, прогресс-бары из спанов
│  ├─ detail.rs          # сборка вкладок (summary/layers/files/hints), перенос строк, палитра
│  ├─ model.rs           # Finding, LayerInfo, ImageReport, BinaryReport, …
│  ├─ docker.rs          # bollard: list_images, export_image → временный tar
│  ├─ worker.rs          # Job / Msg, потоки
│  ├─ image_analyzer.rs  # docker-save + OCI, слои, whiteouts, правила отходов
│  ├─ binary_analyzer.rs # goblin: ELF/PE/Mach-O, категории секций, эвристики
│  ├─ demo.rs            # синтетические данные для `xray demo`
│  └─ fmt.rs             # human(bytes), bar(), truncate(), short_id()
```

## Ограничения и планы

- Слои в zstd/bzip2 пока определяются и пропускаются с пометкой (поддержка — следующий шаг).
- Для Mach-O секции не разбираются: формат, архитектура, entry point и библиотеки.
- Нет резолва «ELF-бинарь → библиотеки в rootfs образа» (следующий логичный шаг для X-Ray).
- В планах: `--json` для CI (гейт по размеру), diff двух образов, интерактивное дерево каталогов.

## Лицензия

MIT

# OpenKeeper-rs

Порт на Rust [OpenKeeper](https://github.com/tonihele/OpenKeeper) — открытой
реализации **Dungeon Keeper 2** на Java (JMonkeyEngine).

Цель: воспроизвести поведение оригинального OpenKeeper «один в один», сначала
на Windows, с архитектурой, допускающей портирование на другие платформы
(платформенно-зависимый код изолирован в `ok-app`/`ok-render`).

## Сборка

```sh
cargo build --release
cargo run -p ok-app
```

Требуется установленная копия **Dungeon Keeper 2** — ассеты игры не
распространяются вместе с проектом и загружаются из вашей установки.
Путь к игре определяется так:

1. переменная окружения `DK2_PATH`;
2. стандартные пути установки (`C:\Program Files (x86)\Dungeon Keeper 2`, GOG и т.д.);
3. флаг `--dk2 <путь>`.

## CLI проверки порта

```sh
# отчёт по EngineTextures.WAD из вашей установки (по умолчанию)
cargo run -p ok-app

# список содержимого WAD
cargo run -p ok-app -- list "C:\Program Files (x86)\Dungeon Keeper 2\Data\Meshes.WAD"

# извлечь файл из WAD
cargo run -p ok-app -- extract <wad> <имя_внутри_wad> <куда>

# извлечь весь WAD в папку
cargo run -p ok-app -- extract-all <wad> <папка>
```

## Структура

| Крейт | Назначение | Оригинал (Java) |
|---|---|---|
| `ok-core` | конфигурация, пути к установке DK2 | `toniarts.openkeeper.utils` |
| `ok-assets` | парсеры форматов Bullfrog/EA (WAD, KWD, KMF, …) | `toniarts.openkeeper.tools.convert` |
| `ok-game` | игровая логика: карта, существа, ИИ, экономика | `toniarts.openkeeper.game` |
| `ok-render` | рендер мира и эффектов | `toniarts.openkeeper.view` |
| `ok-app` | платформенная точка входа (Windows-first) | `toniarts.openkeeper.Main` |

## Дорожная карта

1. **WAD-архивы** — чтение/распаковка всех ассетов ✔ (в разработке)
2. **KWD-определения** — terrain, creatures, rooms, doors, traps, spells (Data/editor/*.kwd)
3. **KLD-карты** — загрузка уровней кампании
4. **Рендер карты** — процедурная геометрия тайлов, текстуры
5. **Существа и ИИ** — задачи, поиск пути, стееринг
6. **Экономика и комнаты** — золото, помещения, ловушки, двери, заклинания
7. **GUI** — HUD, панели игрока, меню
8. **Звук и видео** — SFX, музыка, TGQ-катсцены
9. **Триггеры и кампания** — скрипты уровней, кампания, мультиплеер

## Лицензия

GPL-3.0-or-later — наследуется от OpenKeeper (© Toni Helenius и соавторы).
Ассеты Dungeon Keeper 2 © Electronic Arts — в репозиторий не входят и не
распространяются.

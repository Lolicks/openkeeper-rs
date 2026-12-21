# OpenKeeper-rs

Порт на Rust [OpenKeeper](https://github.com/tonihele/OpenKeeper) — открытой
реализации **Dungeon Keeper 2** на Java (JMonkeyEngine).

Цель: воспроизвести поведение оригинального OpenKeeper «один в один», сначала
на Windows, с архитектурой, допускающей портирование на другие платформы
(платформенно-зависимый код изолирован в `ok-app`/`ok-render`).

## Сборка и запуск на Windows

Бинарник Windows x64 собирает [GitHub Actions](https://github.com/Lolicks/openkeeper-rs/actions/workflows/build.yml).
Скачайте артефакт `openkeeper-rs-windows-x64` из нужного прогона `build`,
распакуйте его и запустите `openkeeper-rs.exe`. Локальная сборка не нужна.
Для проверки изменений без публикации релиза используйте ветку `ci/*`.

Требуется установленная копия **Dungeon Keeper 2** — ассеты игры не
распространяются вместе с проектом и загружаются из вашей установки.
На Windows запустите `openkeeper-rs.exe` без аргументов, чтобы открыть
главное меню. Программа проверяет `DK2_PATH`, сохранённый путь,
настройки Java-версии и стандартные места установки. Если подходящей
папки нет, появится системный диалог выбора папки Dungeon Keeper 2.
Явный путь `--dk2 <путь>` имеет приоритет.
Флаг `-nomovies` открывает меню сразу, без вступительных роликов.
Он не отключает катсцены кампании и просмотр роликов из меню.

## CLI проверки порта

```powershell
# отчёт по EngineTextures.WAD из вашей установки
.\openkeeper-rs.exe report

# список содержимого WAD
.\openkeeper-rs.exe list "C:\Program Files (x86)\Dungeon Keeper 2\Data\Meshes.WAD"

# извлечь файл из WAD
.\openkeeper-rs.exe extract 'Meshes.WAD' 'имя_внутри_wad' 'файл_назначения'

# извлечь весь WAD в папку
.\openkeeper-rs.exe extract-all 'Meshes.WAD' 'папка'
```

## Структура

| Крейт | Назначение | Оригинал (Java) |
|---|---|---|
| `ok-core` | конфигурация, пути к установке DK2 | `toniarts.openkeeper.utils` |
| `ok-assets` | парсеры форматов Bullfrog/EA (WAD, KWD, KMF, …) | `toniarts.openkeeper.tools.convert` |
| `ok-game` | игровая логика: карта, существа, ИИ, экономика | `toniarts.openkeeper.game` |
| `ok-render` | рендер мира и эффектов | `toniarts.openkeeper.view` |
| `ok-app` | платформенная точка входа (Windows-first) | `toniarts.openkeeper.Main` |

Исходники Java-оригинала, по которым сверяется порт, лежат в
[`vendor/OpenKeeper`](vendor/OpenKeeper) (пин `59356d5`, GPL-3.0). Это позволяет
читать эталон и собирать `java-reference` в CI без сетевого клона;
подробности — в `vendor/OpenKeeper/VENDORED.md`.

## Дорожная карта

[Критерии готовности и сверки с Java](docs/parity.md).

## Лицензия

GPL-3.0-or-later — наследуется от OpenKeeper (© Toni Helenius и соавторы).
Ассеты Dungeon Keeper 2 © Electronic Arts — в репозиторий не входят и не
распространяются.

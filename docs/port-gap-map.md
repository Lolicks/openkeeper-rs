# Карта пробелов порта (рабочая, по собственному аудиту)

Своя сверка Java-эталона (`vendor/OpenKeeper`, пин `59356d5`) с Rust-портом,
без опоры на готовые отчёты. Отсчёт областей: `docs/parity.md`.
Обновляется по мере закрытия пунктов.

## Подтверждённое в этой сессии

- [x] Сборка офлайн в MSVC-окружении и все 42 набора тестов (`cargo test`)
      зелёные на `main` @ `d4aa008`.
- [x] Порт разбирает реальные файлы установки DK2: `Level6a.kwd` (+ KLD/WAD
      каталоги), `EngineTextures`, рендер кадра `Level6a` (скриншот).
- [x] Clippy `-D warnings` чисто на Windows и Linux-таргете; lint-джоба CI
      зелёная (`main` @ `867a25c`, прогон с фильмами).
- [x] `Text.str`: Java-оригинал и порт прочитали одинаковые 3086 записей
      (собрал пробу на JDK 25 из `vendor/OpenKeeper`).
- [x] `Meshes.WAD`: Java и порт дают 2015 записей с одинаковыми именами
      (сравнение множеств имён).
- [x] `EnginePath251.KCS` из `Paths.WAD` разобран портом (60 записей).

## Закрыто в этой сессии

- [x] `TRAP_WORKER_REACH` = `(float) Math.sqrt(0.5)` как в
      `TrapAttackTarget.WORKER_REACH`.
- [x] Пленник при выходе из Тюрьмы получает `IDLE` с текущим временем игры
      (`new CreatureAi(gameTime, IDLE, ...)`), а не пустое состояние.
- [x] `AbstractRoomObjectControl.captured`: книги/спецпредметы библиотеки и
      ящики мастерской меняют владельца вместе с комнатой.
- [x] `FogOfWarRules.isVisible` без Sight of Evil внутри правила; окно
      Sight of Evil проверяется в слое контроллера, как в Java.
- [x] Библиотека: спецпредметы на общих полках считаются отдельно от книг
      (`RoomSpecialControl` против `RoomSpellBookControl`).
- [x] Поиск файла роликов без учёта регистра (`PathUtils.getRealFileName`).
- [x] Перенесены `TextParameter` (все 90) и `TextUtils.parseText`, а также
      `MapTileTextParser`/`RoomTextParser`/`CreatureTextParser` (тексты
      подсказок) в `ok-game::world::text_parser`; заменители параметров
      существ/дверей/ловушек/объектов и вывод подсказки в панель HUD —
      `ok-render::hover_tooltip`.
- [x] Имена существ (`Utils.generateCreatureName`/`generateBloodType`):
      таблицы оригинала в `ok-game::world::creatures`, имя и тип крови
      хранятся у существа (`CreatureComponent.name`/`bloodType`).
- [x] Подсказки кнопок HUD в панели `tooltip` (`simpleHintEx`/
      `onEndHover`): наведение на кнопку пишет её `menu.N`, уход очищает.
      Короткая подсказка `hint` у курсора через 200 мс и подсказка тумана
      `MapHoverHint` через 1.5 с тоже в окне.
- [x] Подсветка наведённой сущности (`setModelHighlight(COLOR_FLASH)`):
      существо и объект под курсором. Двери и ловушки не подсвечиваются
      (их модели строятся в кешированной статике).

## Открытые расхождения и пробелы

- [x] `DoorViewSystem` на своём слоте после `TrainingDummySystem`
      (`tick_door_views` в такте уровня перед `BattleSystem`).
- [x] `TurncoatSystem` отдельной системой после `SlapSystem`
      (`tick_turncoat` в такте уровня).
- [x] `OnFireSystem`/`SpecialIdleEffectSystem` на своих слотах: Idle после
      Hauling до Trap, OnFire после ShotSystem.
- [x] Режимы руки и стройки (`InteractionModes`) в `scene.rs`: клик
      строит/продаёт/ставит двери и ловушки только при валидном размещении,
      рамка красится по `getColorIndicator`, кнопка Sell включает режим,
      значок режима и цена рисуются у руки (`CursorIcon.update`).
- [x] `FetchObjectTask`/`CarryObjectToStorageTask` для книг и спецпредметов:
      рабочий несёт их в библиотеку (`HaulWork::FetchObject`). Ящики в
      мастерскую и прочие предметы — ещё нет.
- [x] Полноэкранная карта: `MapLayout`/`FullscreenMapState` в
      `ok-game::fullscreen_map`, открытие по ПКМ на миникарте, закрытие по
      M/Esc, клик по карте в `scene.rs`.
- [x] Подсказки под курсором: контрол под лучом (существо/объект/дверь/
      ловушка) и тайл карты пишут текст в панель HUD `tooltip`
      (`ok-render::hover_tooltip`, вызов в `App::hud_commands`). Полная карта
      в Java заменяет HUD, поэтому её подсказку не обновляем.
- [x] `FlashTileControl`: мигание тайлов AP с временем гаснет по таймеру
      (`World::add_flash_control`, такт распада).
- [x] Эффекты постройки/продажи комнат (`RoomActionEffects`): эффект 81 на
      `ROOM_TILE_BUILT` и цифры выручки на `ROOM_SOLD` (`ok-render::
      room_action_effects`, `EffectSystem::spawn_gold_value`).
- [x] Склепы/точная вместимость Кладбища: `RoomCorpseControl.getCoordinates`
      (матрица, без склепов, окружённые тайлы), `calculateMaxCapacity` без
      двойного вычета; вампир поднимается на склепе.
- [ ] Сеть/мультиплеер (`game/network`) не перенесены (одиночная игра).
      Не делать без отдельной команды пользователя.

## Аудиты подагентов (выводы, не отчёты)

- view/gui/setup: 33 файла view-подпакетов полностью, много частично;
  `FullscreenMap*`, `view/text/*` (подсказки в окне), `CharredOverlay`,
  `DiscoViewState`, `PossessionWalkCycle` и `WorkshopCameraCycler`
  перенесены; не перенесены большинство кастомных Nifty-контролов.
- audio/convert: `video/tgq` полностью; звук и MP2-декодеры частично
  (через symphonia); `game/network` не перенесён; конвертеры данных времени
  выполнения полностью, редакторские конвейеры конверсии — нет.
- tasks/state/logic/trigger: все 58 систем `game/logic` имеют порт;
  `TaskManager` как единый класс отсутствует (задачи встроены по доменам);
  `CreatureState` FSM не целиком: часть состояний живёт полями (мёртв,
  нокаут, плен, пытки, отдых), а не отдельным `AiState`.
- controllers: все основные контроллеры имеют порт; `GameWorldController`
  строит и продаёт по заявкам игрока (`RoomActionQueue`), `MapController`
  мигает тайлами и раскрывает/прячет их по AP, `CheatController` перенесён
  (`ok-game::cheat_console`).

## Аудит OD-1 (сводный аудит 2026-12-16): High и Medium закрыты

Все 5 High и 14 Medium сводного аудита закрыты в релизной ветке
`fix/od1-audit-divergences` (голова `2faa1fe`) семью PR (#2–#8). Итоговый
прогон `cargo test --workspace` на голове ветки зелёный — см. раздел
«Финальный прогон OD-1» в `docs/parity.md`.

- [x] **High 1** — продажа комнаты по тайлам: `sell_tile` меняет террейн
      только тайла под курсором, уцелевшие комнатные тайлы flood-fill'ом
      пересобираются в новые инстансы (`treasury.rs`, `room_build.rs`),
      вместимость возвращается; продажа последнего тайла удаляет комнату.
      PR #5 (`3e1cce7`).
- [x] **High 2** — продажа ловушек и дверей: выручка по
      `TrapSellRules.getSellValue` = `(int)(goldCost * (pct/100))`,
      порядок разрешения тайла trap → door → room. PR #5 (`3e1cce7`).
- [x] **High 3** и Medium «стены-заявки по очкам» — одна переделка: единый
      компаратор `TaskWorkerPriorityComparator.java:25-60` (ящик ловушки
      всегда раньше всего, `CLAIM_WALL` всегда позже всего не-стен, внутри
      уровня — очки, при равенстве — дата добавления). PR #4 (`59ed738`).
- [x] **High 4** — TGQ→RGBA: упаковка Java `(r<<16)|(g<<8)|b` без clamp
      с i32-каналами, бит-в-бит паритет с багом оригинала (решение
      пользователя 2026-12-16). PR #2 (`88e6779`).
- [x] **High 5** — регистронезависимые пути KWD: рекурсивный поиск
      по сегментам от `base_path` с кэшем разрешённых путей, точное
      совпадение регистра — быстрый путь. PR #2 (`88e6779`).
- [x] **Medium, экономика/триггеры** — повторный `isConstructionBlocked`
      на каждом тайле волны стройки; якорь `ROOM_TILES_LAID` = `(minX, minY)`
      всех plots закладки; float-компаратор триггеров (int расширяется
      во float, дальше 2²⁴ соседние значения равны; ветка
      `Integer.compare` даёт точный знак). PR #7 (`2faa1fe`).
- [x] **Medium, существа/ИИ** — лидерство партии: флаг `FOLLOWER`
      обязателен, обход в порядке членов партии; RNG-потоки разнесены
      по источникам Java (`Utils.getRandom`, локальный `Random` пыточной —
      отдельные сидированные `JavaRandom`); `SpawnType.DROP` на чужой
      Пыточной делает существо жертвой. PR #8 (`0ad275a`).
- [x] **Medium, парсеры** — бандлы `DEMO1..3` для уровней 32–34; TGQ
      SCCl/SEEN — хвост чанка не дочитывается, как в Java; TGQ хвост
      меньше 8 байт — `TgqError::Truncated`; KMF `geomCount == 0` —
      null-элемент списка (`None`); проверка `checkOne/checkTwo` (161/162)
      у CREATURE_SPELLS. PR #6 (`2fc1281`).
- [x] **Medium, рендер** — титры: инвариант длительности цикла 70 с;
      цвет цифр золота `0xFFD3B000`. PR #3 (`89f7ecf`).

### Осознанные отступления OD-1

- **Порядок обхода TRIGGERS.** Java итерирует `HashMap` в
  неспецифицированном порядке; порт сохраняет файловый порядок первого
  вхождения (детерминизм как осознанное улучшение). Дедупликация по id
  совпадает с Java (побеждает последняя запись). Документировано
  в `crates/ok-assets/src/kwd/triggers.rs`. PR #6.
- **KMF `geomCount == 0`.** В список заводится null-элемент (`Option::None`),
  как в Java (размер списка 1, позднее — NPE у эталона), а не пустой
  список. PR #6.
- **TGQ SCCl/SEEN.** Хвост чанка не дочитывается — поток тегов расходит
  так же, как в Java, и на файлах с паддингом число распарсенных кадров
  совпадает с эталоном. PR #6.
- **TGQ→RGBA.** «Протекание» знакового расширения между каналами
  перенесено бит-в-бит как баг Java (решение пользователя 2026-12-16). PR #2.
- **`Bf4Entry::character` остаётся `char`.** Декодер строк Java уже
  заменяет суррогатные code unit на U+FFFD; аудит смешал `Bf4Entry`
  с сырым `CharBuffer` `MbToUniFile`. Хранение u16 не требуется; потеря
  при чтении покрыта тестом
  `surrogate_code_unit_is_kept_and_replaced_lossily_in_strings`. PR #6.
- **`FetchObjectTask` priority=100 захардкожен.** `pickUpPriority` из KWD
  не разобран — значение из каталога не читается; на данных реальных
  файлов поведение совпадает с Java. Остаток аудита парсеров, не входит
  в закрытые High/Medium.

## OD-2: полировка кампании (Deliverable D)

- [x] Настройки звука в паузе уровня: страница Sound со слайдерами громкости
      и чекбоксами включённости каналов (`PauseMenuSettings.buildSound`),
      `applySound` сохраняет через `MenuSettings` в
      `~/.OpenKeeper/openkeeper.properties` и применяет громкости к микшеру
      сразу (`audio.set_volumes`); приглушение музыки дискотекой больше не
      перетирает пользовательские громкости. Страница Graphics остаётся
      нередактируемой (смена режима дисплея у Java тоже действует после
      перезапуска); выпадающий список `audioOutputMode` не переносился.
- [x] Честный прогресс загрузки: дочерний процесс пишет этапы (10/25/40/65/
      90/100) в `OPENKEEPER_PROGRESS_FILE` (второй временный файл по образцу
      `OPENKEEPER_RESULT_FILE`); меню двигает полосу по файлу и прячется,
      когда дочерний процесс сообщил о готовности (100), а не по таймеру.
- [x] Анимация электрошока пыток: перенесена в порту ранее (`creature_view`:
      `TORTURED_CHAIR_SKELETON`, детерминированный выбор скелета
      `ELECTROCUTE_SKELETONS` вместо Java-случайного, у добровольца фаза от
      входа в WORK) — находка R3 устарела; запись в `docs/parity.md` поправлена.
- [x] Укладка жертв при перестройке Пыточной: немедленная из
      `TortureChamberController.construct` (`refresh_devices` из
      `construct_single_room_furniture`) — осознанное отступление «лениво в
      такт» отменено, паритет с Java восстановлен; ленивый путь в такте
      остаётся сеткой безопасности для жертв, перенесённых в другую Пыточную.

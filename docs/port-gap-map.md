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
      подсказок) в `ok-game::world::text_parser`.

## Открытые расхождения и пробелы

- [ ] `DoorViewSystem` вызывается из `tick_doors` (внутри HealthSystem-слота),
      а не на своём слоте после `TrainingDummySystem`/`CreatureViewSystem`.
- [ ] `TurncoatSystem` вложен в `tick_slap`, а не отдельная система после
      `SlapSystem` (порядок эффектов совпадает, но слот невидим).
- [ ] `OnFireSystem`/`SpecialIdleEffectSystem` тикают внутри `KeeperAiSystem`,
      а не на своих слотах после `ShotSystem`.
- [ ] Режимы руки и стройки (`InteractionModes`) не подключены в `scene.rs`:
      игрок не может строить/продавать/ставить двери и ловушки в окне игры.
- [x] `FetchObjectTask`/`CarryObjectToStorageTask` для книг и спецпредметов:
      рабочий несёт их в библиотеку (`HaulWork::FetchObject`). Ящики в
      мастерскую и прочие предметы — ещё нет.
- [x] Полноэкранная карта: `MapLayout`/`FullscreenMapState` в
      `ok-game::fullscreen_map`, открытие по ПКМ на миникарте, закрытие по
      M/Esc, клик по карте в `scene.rs`.
- [ ] Подсказки под курсором не показаны в окне (парсеры перенесены,
      наведение/`MapHoverHint` нет).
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
  не перенесены `FullscreenMap*`, `view/text/*` (в окне), `CharredOverlay`,
  `DiscoViewState`, `PossessionWalkCycle`, `WorkshopCameraCycler`,
  большинство кастомных Nifty-контролов.
- audio/convert: `video/tgq` полностью; звук и MP2-декодеры частично
  (через symphonia); `game/network` не перенесён; конвертеры данных времени
  выполнения полностью, редакторские конвейеры конверсии — нет.
- tasks/state/logic/trigger: все 58 систем `game/logic` имеют порт;
  `TaskManager` как единый класс отсутствует (задачи встроены по доменам);
  `CreatureState` FSM перенесён не целиком (19 состояний против 31).
- controllers: все основные контроллеры имеют порт, но `GameWorldController`
  без потока стройки/продажи игроком и `RoomActionQueue`, `MapController`
  без `FlashTileControl` и reveal/conceal, `CheatController` не перенесён.

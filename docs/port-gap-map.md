# Карта пробелов порта (рабочая, по собственному аудиту)

Своя сверка Java-эталона (`vendor/OpenKeeper`, пин `59356d5`) с Rust-портом,
без опоры на готовые отчёты. Отсчёт областей: `docs/parity.md`.
Обновляется по мере закрытия пунктов.

## Подтверждённое в этой сессии

- [x] Сборка офлайн в MSVC-окружении и все 42 набора тестов (`cargo test`)
      зелёные на `main` @ `d4aa008`.
- [x] Порт разбирает реальные файлы установки DK2: `Level6a.kwd` (+ KLD/WAD
      каталоги), `EngineTextures`, рендер кадра `Level6a` (скриншот).
- [x] Clippy-ошибки `-D warnings` в CI исправлены в исходниках:
      `TRAP_WORKER_REACH` = `FRAC_1_SQRT_2` (`TrapAttackTarget.WORKER_REACH`),
      лишний `body.clone()` (`[u8]` не клонируется), `i64::from(t.wYear) * 0`.
- [ ] Остаётся: ~160 предупреждений clippy `-D warnings` (CI lint красный).

## Расхождения с оригиналом, найденные вручную

- [ ] `DoorViewSystem` вызывается из `tick_doors` (внутри HealthSystem-слота),
      а не на своём слоте после `TrainingDummySystem`/`CreatureViewSystem`.
- [ ] `TurncoatSystem` вложен в `tick_slap`, а не отдельная система после
      `SlapSystem` (порядок эффектов совпадает, но слот невидим).
- [ ] `OnFireSystem`/`SpecialIdleEffectSystem` тикают внутри `KeeperAiSystem`,
      а не на своих слотах после `ShotSystem`.
- [ ] Режимы руки и стройки (`InteractionModes`) не подключены в `scene.rs`:
      игрок не может строить/продавать/ставить двери и ловушки в окне игры.
- [ ] `CarryObjectToStorageTask` (книги/спецпредметы/ящики в комнаты) и
      `FetchObjectTask` не перенесены.
- [ ] Полноэкранная карта (`FullscreenMap*`) не перенесена.
      Текстовые парсеры (`view/text/*`) и живые подсказки карты не перенесены.
- [ ] Финальные боссовые объекты: склепы/точная вместимость Кладбища.
- [ ] Сеть/мультиплеер (`game/network`) не перенесены (одна игра без сети).

## Аудиты подагентов (полные отчёты в их результатах)

- view/gui/setup: 33 файла view-подпакетов полностью, много частично;
  не перенесены `FullscreenMap*`, `view/text/*`, `CharredOverlay`,
  `DiscoViewState`, `PossessionWalkCycle`, `WorkshopCameraCycler`,
  большинство кастомных Nifty-контролов.
- audio/convert: `video/tgq` полностью; звук и MP2-дублеры частично
  (через symphonia); `game/network` не перенесён; конвертеры данных времени
  выполнения полностью, редакторские конвейеры конверсии — нет.
- tasks/state/logic/trigger: все 58 систем `game/logic` имеют порт;
  `TaskManager` как единый класс отсутствует (задачи встроены по доменам);
  `CreatureState` FSM перенесён не целиком (19 состояний против 31).

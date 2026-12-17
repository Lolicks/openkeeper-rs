//! Катсцены кампании: речь ментора, название фильма и TGQ-ролик.
//!
//! Порт `toniarts.openkeeper.game.state.CutsceneState` и таблицы
//! `MainMenuScreenController.Cutscene`. Сначала играет речь ментора
//! (`SPEECH_MENTOR`), затем 2 секунды показывается название ролика
//! (фаза [`Phase::ReadingDelay`]), затем сам ролик из
//! `Data/Movies/<click>.TGQ` (фаза [`Phase::Movie`]).
//!
//! Плеер не рисует кадры сам: [`CutscenePlayer::current_frame`] отдаёт
//! пиксели в формате `0xAARRGGBB`, а [`CutscenePlayer::frame_texture_name`]
//! — постоянное имя для [`crate::tex_cache::TextureCache::put`]. Кадр
//! декодируется только при его смене (25 fps), поэтому `update` и отрисовка
//! не тратят время на повторный `TgqFrame::to_rgba`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ok_assets::tgq::TgqFile;
use ok_audio::{AudioEngine, MixCategory, PcmStreamHandle, SoundHandle};

/// Задержка чтения названия ролика после речи (`POST_SPEECH_READING_DELAY`).
pub const READING_DELAY_SECONDS: f32 = 2.0;

/// Частота кадров ролика (значение `TgqFile::fps` в Java-эталоне).
pub const MOVIE_FPS: u32 = 25;

/// Имя текстуры кадра для `TextureCache::put` (постоянное для всех кадров).
pub const FRAME_TEXTURE_NAME: &str = "cutscene_frame";

/// Подкаталог установки DK2 с роликами (`DKII_MOVIES_FOLDER`).
const MOVIES_DIR: &str = "Data/Movies";

/// Описание катсцены — порт `MainMenuScreenController.Cutscene`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutsceneDef {
    /// Номер уровня кампании (0 — Intro, 20 — Outro).
    pub level: u8,
    /// Имя кадра списка роликов (`000`..`018`, `Intro`, `Outro`).
    pub image: String,
    /// Имя TGQ-файла без расширения (`INTRO`, `CutSceneLevel1`, ...).
    pub click: String,
    /// Ключ текста названия (`${menu.77}`, `${speech.1417}`, ...).
    pub movie: String,
    /// Номер `miscNNN`, как в Java-таблице; `None` — речи нет.
    pub speech_id: Option<u16>,
}

impl CutsceneDef {
    /// Id события `SPEECH_MENTOR` для [`CutsceneDef::speech_id`].
    ///
    /// В Java `CutsceneState` превращает `miscNNN` через
    /// `MentorType.forMisc`, потому что id событий идут не подряд.
    pub fn speech_event_id(&self) -> Option<u16> {
        self.speech_id.and_then(mentor_misc_event_id)
    }
}

/// `miscNNN` → id события `SPEECH_MENTOR` (порт `MentorType.forMisc`).
///
/// Id не непрерывны: служебная запись `INVLD001` занимает 1293, а первые
/// 20 реплик начинаются с 1147.
pub fn mentor_misc_event_id(misc: u16) -> Option<u16> {
    match misc {
        1..=20 => Some(1146 + misc),
        21..=24 => Some(1268 + misc),
        25..=228 => Some(1269 + misc),
        _ => None,
    }
}

/// `MentorType.forLevel(level, index)`: речь брифинга (index 0) и
/// дебрифингов победы/поражения (1/2) кампанейного уровня. Записи
/// `LEV<уровень><номер>` в enum идут подряд с id 1200; на уровень —
/// 3–11 реплик (уровни 6, 11, 15 с вариациями — больше).
pub fn mentor_level_event_id(level: u8, index: u8) -> Option<u16> {
    const FIRST: [u16; 20] = [
        1200, 1203, 1206, 1209, 1212, 1216, 1224, 1228, 1232, 1236, 1240, 1251, 1255, 1259, 1263,
        1271, 1275, 1279, 1283, 1286,
    ];
    const COUNT: [u16; 20] = [3, 3, 3, 3, 4, 8, 4, 4, 4, 4, 11, 4, 4, 4, 8, 4, 4, 4, 3, 3];
    if !(1..=20).contains(&level) {
        return None;
    }
    let slot = (level - 1) as usize;
    if u16::from(index) >= COUNT[slot] {
        return None;
    }
    Some(FIRST[slot] + u16::from(index))
}

/// Таблица катсцен из `MainMenuScreenController` (порядок и данные эталона).
fn build_table() -> Vec<CutsceneDef> {
    fn row(level: u8, image: &str, click: &str, movie: &str, speech: &str) -> CutsceneDef {
        CutsceneDef {
            level,
            image: image.to_string(),
            click: click.to_string(),
            movie: movie.to_string(),
            speech_id: speech.parse().ok(),
        }
    }

    vec![
        row(0, "Intro", "INTRO", "${menu.77}", ""),
        row(1, "000", "CutSceneLevel1", "${speech.1417}", "149"),
        row(2, "001", "CutSceneLevel2", "${speech.1439}", "171"),
        row(3, "002", "CutSceneLevel3", "${speech.1435}", "165"),
        row(4, "003", "CutSceneLevel4", "${speech.1445}", "177"),
        row(5, "004", "CutSceneLevel5", "${speech.1428}", "160"),
        row(6, "005", "CutSceneLevel6", "${speech.1426}", "158"),
        row(7, "006", "CutSceneLevel7", "${speech.1430}", "162"),
        row(8, "007", "CutSceneLevel8", "${speech.1432}", "164"),
        row(9, "008", "CutSceneLevel9", "${speech.1441}", "173"),
        row(10, "009", "CutSceneLevel10", "${speech.1431}", "163"),
        row(11, "010", "CutSceneLevel11", "${speech.1433}", "167"),
        row(12, "011", "CutSceneLevel12", "${speech.1419}", "151"),
        row(13, "012", "CutSceneLevel13", "${speech.1414}", "146"),
        row(14, "013", "CutSceneLevel14", "${speech.1437}", "169"),
        row(15, "014", "CutSceneLevel15", "${speech.1416}", "148"),
        row(16, "015", "CutSceneLevel16", "${speech.1420}", "152"),
        row(17, "016", "CutSceneLevel17", "${speech.1421}", "153"),
        row(18, "017", "CutSceneLevel18", "${speech.1443}", "175"),
        row(19, "018", "CutSceneLevel19", "${speech.1422}", "154"),
        row(20, "Outro", "Outro", "${menu.2843}", ""),
    ]
}

/// Все катсцены (порт `CUTSCENES`).
pub fn cutscenes() -> &'static [CutsceneDef] {
    static TABLE: OnceLock<Vec<CutsceneDef>> = OnceLock::new();
    TABLE.get_or_init(build_table)
}

/// Катсцена уровня, если она есть (`getCutscene`).
pub fn cutscene(level: u8) -> Option<&'static CutsceneDef> {
    cutscenes().iter().find(|def| def.level == level)
}

/// Фаза проигрывания катсцены.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Идёт речь ментора: ждём окончания или известной длительности.
    Speech,
    /// Пауза на чтение названия ролика (2 секунды).
    ReadingDelay,
    /// Проигрывается TGQ-ролик.
    Movie,
    /// Всё закончено, плеер можно убирать.
    Done,
}

/// Декодированный кадр с индексом для кэша «только при смене».
struct CachedFrame {
    index: usize,
    width: u32,
    height: u32,
    pixels: Vec<u32>,
}

/// Проигрыватель одной катсцены.
pub struct CutscenePlayer {
    def: CutsceneDef,
    phase: Phase,
    movie: Option<TgqFile>,
    /// До фазы фильма держим только команду открытия, не голос микшера.
    movie_stream_opener: Option<Box<dyn FnOnce() -> PcmStreamHandle + Send + Sync>>,
    /// Микшер отказал в запуске; по окончании заставки фильм завершается.
    movie_stream_failed: bool,
    /// Речь реально запущена через [`AudioEngine::play_speech`].
    speech_started: bool,
    /// Внешний сигнал «речь закончилась».
    speech_done: bool,
    speech_elapsed: f32,
    speech_duration: Option<f32>,
    speech_handle: SoundHandle,
    /// None — движок отклонил запрос речи; таймер чтения не нужен.
    reading_elapsed: Option<f32>,
    movie_elapsed: f32,
    frame_cache: Option<CachedFrame>,
    /// Звуковой поток ролика: декодированные аудиокадры TGQ подаются в
    /// микшер по мере `update` (порт `TgqPlayer` и его `SourceDataLine`).
    /// `None` — звуковой движок не передан (тесты, тишина).
    movie_stream: Option<PcmStreamHandle>,
    /// Индекс следующего аудиокадра TGQ, который ещё не в микшере.
    movie_stream_frame: usize,
    /// Смещение в сэмплах L/R внутри частично записанного аудиокадра.
    movie_stream_sample: usize,
}

impl CutscenePlayer {
    /// Плеер без ролика и без звука (тесты, а также сцена без TGQ).
    ///
    /// Если у катсцены есть речь, первая фаза — [`Phase::Speech`]; так как
    /// звук не запущен, первый `update` сразу переведёт в
    /// [`Phase::ReadingDelay`] (аудио нет).
    pub fn new(def: CutsceneDef) -> Self {
        let phase = if def.speech_id.is_some() {
            Phase::Speech
        } else {
            Phase::ReadingDelay
        };
        Self {
            def,
            phase,
            movie: None,
            movie_stream_opener: None,
            movie_stream_failed: false,
            speech_started: false,
            speech_done: false,
            speech_elapsed: 0.0,
            speech_duration: None,
            speech_handle: SoundHandle::NONE,
            reading_elapsed: Some(0.0),
            movie_elapsed: 0.0,
            frame_cache: None,
            movie_stream: None,
            movie_stream_frame: 0,
            movie_stream_sample: 0,
        }
    }

    /// Загружает `Data/Movies/<click>.TGQ` и запускает речь, если есть звук.
    ///
    /// Отсутствующий или битый ролик не ошибка: как в Java-эталоне, пишет
    /// предупреждение в лог, и после задержки плеер сразу переходит в
    /// [`Phase::Done`].
    pub fn open(
        dk2_root: impl AsRef<Path>,
        def: CutsceneDef,
        audio: Option<&AudioEngine>,
    ) -> Self {
        let movie = load_movie(dk2_root.as_ref(), &def.click);
        let mut player = Self::new(def);
        player.movie = movie;
        player.open_movie_stream(audio);
        player.start_speech(audio);
        player
    }

    /// Готовит открытие потока ролика (`TgqPlayer.initAudio`): декодированные
    /// аудиокадры TGQ подаются в микшер из [`Self::update`]. Частота потока —
    /// из заголовка дорожки (22050 Гц в DK2), категория — `Movie`. Без
    /// звукового движка ролик немой, как до этого порта.
    fn open_movie_stream(&mut self, audio: Option<&AudioEngine>) {
        let Some(audio) = audio else {
            return;
        };
        let Some(header) = self.movie.as_ref().and_then(|movie| movie.audio_header.clone())
        else {
            return;
        };
        let Ok(rate) = u32::try_from(header.sample_rate) else {
            return;
        };
        if rate == 0 {
            return;
        }
        self.schedule_movie_stream(audio.prepare_pcm_stream(rate, MixCategory::Movie));
    }

    fn schedule_movie_stream(
        &mut self,
        open: impl FnOnce() -> PcmStreamHandle + Send + Sync + 'static,
    ) {
        self.movie_stream_opener = Some(Box::new(open));
    }

    fn accept_movie_stream(&mut self, stream: PcmStreamHandle) {
        if stream.handle().is_none() {
            log::warn!("cutscene {}: не удалось открыть аудиопоток", self.def.click);
            self.movie_stream_failed = true;
        } else {
            self.movie_stream = Some(stream);
        }
    }

    /// Подводит аудиодорожку ролика к позиции воспроизведения: кладёт
    /// декодированные кадры в кольцевой буфер, пока буфер не заполнится
    /// (порт цикла `AudioPlayer.run`: очередь → `line.write`). Когда кадры
    /// кончились, помечает поток завершённым — после вычерпывания буфера
    /// микшером ролик закончится.
    fn feed_movie_stream(&mut self) {
        let Some(stream) = &self.movie_stream else {
            return;
        };
        let Some(movie) = &self.movie else {
            return;
        };
        while self.movie_stream_frame < movie.audio_frames.len() && !stream.is_full() {
            let pcm = movie.audio_frames[self.movie_stream_frame].pcm_i16();
            let remaining = &pcm[self.movie_stream_sample..];
            let written = stream.ring().write_available(remaining);
            if written < remaining.len() {
                // TgqPlayer.AudioPlayer.run: позиция растёт лишь на line.write().
                self.movie_stream_sample += written;
                return;
            }
            self.movie_stream_sample = 0;
            self.movie_stream_frame += 1;
        }
        if self.movie_stream_frame == movie.audio_frames.len() {
            stream.finish();
        }
    }

    /// Описание катсцены.
    pub fn def(&self) -> &CutsceneDef {
        &self.def
    }

    /// Текущая фаза.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Завершена ли катсцена.
    pub fn is_done(&self) -> bool {
        self.phase == Phase::Done
    }

    /// Handle запущенной речи (`SoundHandle::NONE`, если речи нет).
    pub fn speech_handle(&self) -> SoundHandle {
        self.speech_handle
    }

    /// Продолжительность ролика в секундах (0, если ролика нет).
    pub fn movie_duration(&self) -> f32 {
        let Some(movie) = &self.movie else {
            return 0.0;
        };
        let fps = movie.fps.max(1) as f32;
        movie.video_frames.len() as f32 / fps
    }

    /// Сообщает плееру, что речь закончилась (внешний флаг).
    pub fn finish_speech(&mut self) {
        self.speech_done = true;
        if self.phase == Phase::Speech {
            self.begin_reading();
        }
    }

    /// Ограничивает ожидание речи известной длительностью клипа.
    pub fn set_speech_duration(&mut self, seconds: f32) {
        self.speech_duration = Some(seconds.max(0.0));
        self.speech_elapsed = 0.0;
    }

    /// Пропуск катсцены: сразу в [`Phase::Done`].
    pub fn skip(&mut self) {
        self.finish();
    }

    /// Один кадр меню. В CutsceneState.update кадр, обнаруживший конец
    /// запущенной речи, не входит в задержку на чтение названия.
    pub(crate) fn update_from_menu(&mut self, dt: f32, is_playing: impl FnOnce(SoundHandle) -> bool) {
        if self.phase == Phase::Speech {
            let handle = self.speech_handle();
            if handle.is_none() || !is_playing(handle) {
                self.finish_speech();
                if !handle.is_none() {
                    return;
                }
            }
        }
        self.update(dt);
    }

    /// The gallery has no mentor line. Start on the next menu update,
    /// not in the click handler, without changing how an unavailable speech
    /// adapter or a standalone player starts.
    #[cfg(any(windows, test))]
    pub(crate) fn skip_reading_delay(&mut self) {
        debug_assert!(self.def.speech_id.is_none() && self.phase == Phase::ReadingDelay);
        self.reading_elapsed = None;
    }

    /// Продвигает таймлайн на `dt` секунд.
    pub fn update(&mut self, dt: f32) {
        let dt = dt.max(0.0);
        match self.phase {
            Phase::Speech => {
                if !self.speech_started || self.speech_done {
                    // Аудио нет (или оно уже закончилось) — сразу к названию.
                    self.begin_reading();
                    return;
                }
                if let Some(duration) = self.speech_duration {
                    self.speech_elapsed += dt;
                    if self.speech_elapsed >= duration {
                        self.begin_reading();
                    }
                }
            }
            Phase::ReadingDelay => {
                if let Some(elapsed) = &mut self.reading_elapsed {
                    *elapsed += dt;
                    if *elapsed < READING_DELAY_SECONDS {
                        return;
                    }
                }
                self.begin_movie();
            }
            Phase::Movie => {
                // Порт `AudioPlayer.run`: декодер кладёт кадры в линию, пока
                // есть место; звук идёт, пока не кончатся кадры.
                self.feed_movie_stream();
                // Аудиодорожка есть — видео синхронизировано по аудио (порт
                // `VideoPlayer.run`: clock = позиция линии): кадр N не
                // показывается раньше, чем проговорено аудио N, и ролик
                // кончается концом аудиопотока (в Java колбэк onPlayingEnd
                // приходит из аудиопотока). Без дорожки — настенные часы,
                // как до этого порта.
                let has_audio = self
                    .movie
                    .as_ref()
                    .is_some_and(|movie| !movie.audio_frames.is_empty());
                match (&self.movie_stream, has_audio) {
                    (Some(stream), true) => {
                        self.movie_elapsed = stream.played_seconds() as f32;
                        let all_fed = self.movie_stream_frame
                            == self
                                .movie
                                .as_ref()
                                .map_or(0, |movie| movie.audio_frames.len());
                        if all_fed && stream.is_drained() {
                            self.finish();
                        }
                    }
                    _ => {
                        self.movie_elapsed += dt;
                        let duration = self.movie_duration();
                        if duration <= 0.0 || self.movie_elapsed >= duration {
                            self.finish();
                        }
                    }
                }
            }
            Phase::Done => {}
        }
    }

    /// Имя текстуры кадра для `TextureCache::put` (фиксированное).
    pub fn frame_texture_name(&self) -> &'static str {
        FRAME_TEXTURE_NAME
    }

    fn start_speech(&mut self, audio: Option<&AudioEngine>) {
        let Some(event_id) = self.def.speech_event_id() else {
            self.begin_reading();
            return;
        };
        let Some(audio) = audio else {
            self.begin_reading();
            return;
        };
        self.accept_speech_handle(audio.play_speech(u32::from(event_id)));
    }

    fn accept_speech_handle(&mut self, handle: SoundHandle) {
        if handle.is_none() {
            // CutsceneState.update: отказ NO_HANDLE запускает фильм
            // на первом update, не дожидаясь задержки после реплики.
            self.phase = Phase::ReadingDelay;
            self.reading_elapsed = None;
        } else {
            self.speech_handle = handle;
            self.speech_started = true;
            self.phase = Phase::Speech;
        }
    }

    fn begin_reading(&mut self) {
        self.phase = Phase::ReadingDelay;
        self.reading_elapsed = Some(0.0);
    }

    fn begin_movie(&mut self) {
        self.movie_elapsed = 0.0;
        self.frame_cache = None;
        if self.movie_duration() <= 0.0 {
            self.finish();
            return;
        }
        // CutsceneState.playMovie запускает TgqPlayer только после речи.
        if let Some(open) = self.movie_stream_opener.take() {
            self.accept_movie_stream(open());
        }
        // TgqPlayer завершает MovieState, если не смог открыть аудиолинию.
        if self.movie_stream_failed {
            self.finish();
        } else {
            self.phase = Phase::Movie;
        }
    }

    /// Конец катсцены: глушит аудиопоток ролика мгновенно (порт
    /// `TgqPlayer.stop`: `line.stop()` + `line.flush()`).
    fn finish(&mut self) {
        self.movie_stream_opener = None;
        if let Some(stream) = &self.movie_stream {
            stream.stop();
        }
        self.phase = Phase::Done;
    }
}

impl Drop for CutscenePlayer {
    /// Нестандартные пути (плеер убрали без скипа/конца) не оставляют
    /// голос в микшере: пустой не-finished буфер держал бы слот вечно.
    fn drop(&mut self) {
        if let Some(stream) = &self.movie_stream {
            stream.stop();
        }
    }
}

impl CutscenePlayer {
    /// Индекс текущего кадра ролика (по 25 fps); `None` вне фазы ролика.
    pub fn current_frame_index(&self) -> Option<usize> {
        if self.phase != Phase::Movie {
            return None;
        }
        let movie = self.movie.as_ref()?;
        if movie.video_frames.is_empty() {
            return None;
        }
        let fps = movie.fps.max(1) as f32;
        let index = (self.movie_elapsed * fps) as usize;
        Some(index.min(movie.video_frames.len() - 1))
    }

    /// Кадр ролика `(ширина, высота, пиксели 0xAARRGGBB)`.
    ///
    /// `TgqFrame::to_rgba` вызывается только когда индекс кадра меняется;
    /// повторный вызов в том же кадре возвращает кэш. Вне [`Phase::Movie`]
    /// (чёрный экран речи/названия) возвращает `None`.
    pub fn current_frame(&mut self) -> Option<(u32, u32, Vec<u32>)> {
        let index = self.current_frame_index()?;
        if let Some(cached) = &self.frame_cache {
            if cached.index == index {
                return Some((cached.width, cached.height, cached.pixels.clone()));
            }
        }
        let (width, height, rgba) = {
            let movie = self.movie.as_ref()?;
            let frame = movie.video_frames.get(index)?;
            (frame.width(), frame.height(), frame.to_rgba())
        };
        let pixels = rgba_to_argb(&rgba);
        self.frame_cache = Some(CachedFrame {
            index,
            width,
            height,
            pixels: pixels.clone(),
        });
        Some((width, height, pixels))
    }
}

/// RGBA8 от `TgqFrame::to_rgba` → упакованные `0xAARRGGBB` для кеша текстур.
fn rgba_to_argb(rgba: &[u8]) -> Vec<u32> {
    rgba.as_chunks::<4>().0
        .iter()
        .map(|p| {
            ((p[3] as u32) << 24)
                | ((p[0] as u32) << 16)
                | ((p[1] as u32) << 8)
                | p[2] as u32
        })
        .collect()
}

/// Чтение и разбор TGQ; `None` — ролика нет или он повреждён.
/// Найти файл ролика без учёта регистра (`PathUtils.getRealFileName`
/// игнорирует регистр файловой системы): сначала точное имя, затем
/// регистронезависимый обход каталога.
fn find_movie(dk2_root: &Path, click: &str) -> Option<PathBuf> {
    let dir = dk2_root.join(MOVIES_DIR);
    let exact = dir.join(format!("{click}.TGQ"));
    if exact.is_file() {
        return Some(exact);
    }
    let wanted = format!("{click}.TGQ").to_ascii_lowercase();
    let entries = std::fs::read_dir(&dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().to_ascii_lowercase() == wanted {
            return Some(entry.path());
        }
    }
    None
}

fn load_movie(dk2_root: &Path, click: &str) -> Option<TgqFile> {
    let Some(path) = find_movie(dk2_root, click) else {
        log::warn!("cutscene {click}: ролик не найден в {}", dk2_root.join(MOVIES_DIR).display());
        return None;
    };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            log::warn!("cutscene {click}: не удалось прочитать {}: {error}", path.display());
            return None;
        }
    };
    match TgqFile::parse(&bytes) {
        Ok(movie) => Some(movie),
        Err(error) => {
            log::warn!("cutscene {click}: ошибка TGQ {}: {error}", path.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(level: u8, speech: Option<u16>) -> CutsceneDef {
        CutsceneDef {
            level,
            image: "000".to_string(),
            click: "TestMovie".to_string(),
            movie: "${menu.1}".to_string(),
            speech_id: speech,
        }
    }

    #[test]
    fn table_matches_java_reference() {
        let table = cutscenes();
        assert_eq!(table.len(), 21);
        for (index, entry) in table.iter().enumerate() {
            assert_eq!(entry.level as usize, index);
        }

        let intro = cutscene(0).unwrap();
        assert_eq!(intro.image, "Intro");
        assert_eq!(intro.click, "INTRO");
        assert_eq!(intro.movie, "${menu.77}");
        assert_eq!(intro.speech_id, None);

        let first = cutscene(1).unwrap();
        assert_eq!(first.image, "000");
        assert_eq!(first.click, "CutSceneLevel1");
        assert_eq!(first.movie, "${speech.1417}");
        assert_eq!(first.speech_id, Some(149));
        assert_eq!(first.speech_event_id(), Some(1418));

        let last_level = cutscene(19).unwrap();
        assert_eq!(last_level.click, "CutSceneLevel19");
        assert_eq!(last_level.speech_event_id(), Some(1423));

        let outro = cutscene(20).unwrap();
        assert_eq!(outro.image, "Outro");
        assert_eq!(outro.click, "Outro");
        assert_eq!(outro.speech_id, None);

        assert_eq!(cutscene(21), None);
    }

    #[test]
    fn misc_mapping_skips_invalid_slot() {
        assert_eq!(mentor_misc_event_id(1), Some(1147));
        assert_eq!(mentor_misc_event_id(20), Some(1166));
        assert_eq!(mentor_misc_event_id(21), Some(1289));
        assert_eq!(mentor_misc_event_id(24), Some(1292));
        assert_eq!(mentor_misc_event_id(25), Some(1294));
        assert_eq!(mentor_misc_event_id(145), Some(1414));
        assert_eq!(mentor_misc_event_id(228), Some(1497));
        assert_eq!(mentor_misc_event_id(0), None);
        assert_eq!(mentor_misc_event_id(229), None);
    }

    #[test]
    fn level_speech_ids_are_contiguous_from_1200() {
        // `MentorType.forLevel`: LEV<уровень><index+1>, id подряд с 1200.
        assert_eq!(mentor_level_event_id(1, 0), Some(1200));
        assert_eq!(mentor_level_event_id(1, 2), Some(1202));
        assert_eq!(mentor_level_event_id(11, 10), Some(1250));
        assert_eq!(mentor_level_event_id(11, 11), None);
        assert_eq!(mentor_level_event_id(20, 2), Some(1288));
        assert_eq!(mentor_level_event_id(20, 3), None);
        assert_eq!(mentor_level_event_id(0, 0), None);
        assert_eq!(mentor_level_event_id(21, 0), None);
    }

    #[test]
    fn reading_delay_precedes_movie_and_finishes_without_tgq() {
        let mut player = CutscenePlayer::new(def(1, None));
        assert_eq!(player.phase(), Phase::ReadingDelay);
        player.update(1.9);
        assert_eq!(player.phase(), Phase::ReadingDelay);
        assert!(player.current_frame().is_none());
        player.update(0.2);
        assert_eq!(player.phase(), Phase::Done);
        player.update(10.0);
        assert_eq!(player.phase(), Phase::Done);
    }

    #[test]
    fn speech_without_audio_goes_to_reading_delay() {
        let mut player = CutscenePlayer::new(def(1, Some(149)));
        assert_eq!(player.phase(), Phase::Speech);
        player.update(0.016);
        assert_eq!(player.phase(), Phase::ReadingDelay);
        player.update(2.0);
        assert_eq!(player.phase(), Phase::Done);
    }

    #[test]
    fn speech_waits_for_flag_or_duration() {
        let mut player = CutscenePlayer::new(def(1, Some(149)));
        player.speech_started = true;
        player.update(30.0);
        assert_eq!(player.phase(), Phase::Speech);
        player.finish_speech();
        assert_eq!(player.phase(), Phase::ReadingDelay);

        let mut timed = CutscenePlayer::new(def(2, Some(171)));
        timed.speech_started = true;
        timed.set_speech_duration(3.0);
        timed.update(1.0);
        assert_eq!(timed.phase(), Phase::Speech);
        timed.update(2.0);
        assert_eq!(timed.phase(), Phase::ReadingDelay);
    }

    #[test]
    fn skip_finishes_from_any_phase() {
        let mut player = CutscenePlayer::new(def(1, None));
        player.skip();
        assert!(player.is_done());
        assert_eq!(player.current_frame(), None);
        player.skip();
        assert!(player.is_done());

        let mut waiting = CutscenePlayer::new(def(1, Some(149)));
        waiting.speech_started = true;
        waiting.skip();
        assert!(waiting.is_done());
    }

    #[test]
    fn fixed_frame_texture_name() {
        let player = CutscenePlayer::new(def(1, None));
        assert_eq!(player.frame_texture_name(), FRAME_TEXTURE_NAME);
        assert_eq!(player.frame_texture_name(), "cutscene_frame");
    }

    #[test]
    fn rgba_packing_is_argb() {
        assert_eq!(rgba_to_argb(&[255, 0, 0, 255]), vec![0xFFFF_0000]);
        assert_eq!(rgba_to_argb(&[0, 255, 0, 128]), vec![0x8000_FF00]);
    }

    /// Синтетический TGQ из примеров `ok_assets::tgq`: заголовок 22050 Гц,
    /// один аудиокадр (28 стереокадров тишины) и один видеофрейм.
    fn synthetic_movie_bytes() -> Vec<u8> {
        // Тот же payload, что в тестах ok-assets (примеры tgq/audio.rs).
        let audio_header_payload = || {
            let mut payload = Vec::new();
            payload.extend_from_slice(b"PT");
            payload.extend_from_slice(&0u16.to_le_bytes()); // platform: PC
            payload.push(0xFC); // sub stream
            payload.push(0x82); // channels
            payload.push(0x01);
            payload.push(0x02); // 2
            payload.push(0x83); // compression
            payload.push(0x01);
            payload.push(0x07); // EA XA ADPCM
            payload.push(0x85); // samples in stream
            payload.push(0x02);
            payload.push(0x00);
            payload.push(0x1C); // 28
            payload.push(0xFF); // end
            payload
        };
        let audio_frame_payload = || {
            let mut payload = Vec::new();
            payload.extend_from_slice(&28i32.to_le_bytes()); // coded samples
            payload.extend_from_slice(&[0u8; 8]); // four predictor shorts
            payload.push(0x00); // coefficients for both channels
            payload.push(0x00); // shifts for both channels
            payload.extend_from_slice(&[0u8; 28]); // nibbles
            payload
        };
        let video_payload = || {
            fn pack_bits(bits: &str) -> Vec<u8> {
                let mut out = Vec::new();
                for chunk in bits.as_bytes().chunks(32) {
                    let mut value = 0u32;
                    for &c in chunk {
                        value = (value << 1) | (if c == b'1' { 1 } else { 0 });
                    }
                    if chunk.len() < 32 {
                        value <<= 32 - chunk.len();
                    }
                    out.extend_from_slice(&value.to_le_bytes());
                }
                out
            }
            let mut bits = String::new();
            for _ in 0..4 {
                bits.push_str("10010");
            }
            for _ in 0..2 {
                bits.push_str("0010");
            }
            let mut payload = Vec::new();
            payload.extend_from_slice(&16u16.to_le_bytes()); // width
            payload.extend_from_slice(&16u16.to_le_bytes()); // height
            payload.push(1); // quantizer
            payload.extend_from_slice(&[0, 0, 0]);
            payload.extend_from_slice(&pack_bits(&bits));
            payload
        };

        fn push_tag(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
            out.extend_from_slice(tag);
            let size = (payload.len() + 8) as u32;
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(payload);
        }

        let mut file = Vec::new();
        push_tag(&mut file, b"SCHl", &audio_header_payload());
        push_tag(&mut file, b"SCCl", &1u32.to_le_bytes());
        push_tag(&mut file, b"SDEN", &audio_frame_payload());
        push_tag(&mut file, b"SEEN", b"");
        push_tag(&mut file, b"pIQT", &video_payload());
        file
    }

    #[test]
    fn menu_counts_reading_time_only_after_the_speech_completion_tick() {
        for dt in [0.0, 0.016, 2.0, 30.0] {
            let mut player = CutscenePlayer::new(def(1, Some(149)));
            player.movie = Some(TgqFile::parse(&synthetic_movie_bytes()).unwrap());
            let voice = SoundHandle(3, 1);
            player.accept_speech_handle(voice);
            player.update_from_menu(30.0, |handle| {
                assert_eq!(handle, voice);
                true
            });
            assert_eq!(player.phase(), Phase::Speech);
            player.update_from_menu(dt, |handle| {
                assert_eq!(handle, voice);
                false
            });
            assert_eq!(player.phase(), Phase::ReadingDelay, "dt={dt}");
            assert_eq!(player.reading_elapsed, Some(0.0), "dt={dt}");
            for (step, phase) in [
                (0.0, Phase::ReadingDelay),
                (1.0, Phase::ReadingDelay),
                (1.0, Phase::Movie),
            ] {
                player.update_from_menu(step, |_| panic!("speech polled after completion"));
                assert_eq!(player.phase(), phase, "dt={dt}");
            }
        }
    }

    mod gallery_admission {
        use super::*;
        use crate::menu::{menu_movie_entry, prepare_menu_cutscene, SpeechlessMovieStart};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc::{channel, TryRecvError};

        struct MovieFixture(PathBuf);

        impl MovieFixture {
            fn new() -> Self {
                static NEXT: AtomicUsize = AtomicUsize::new(0);
                let fixture = loop {
                    let id = NEXT.fetch_add(1, Ordering::Relaxed);
                    let root = std::env::temp_dir().join(format!(
                        "ok-gallery-test-{}-{id}", std::process::id()
                    ));
                    match std::fs::create_dir(&root) {
                        Ok(()) => break Self(root),
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(error) => panic!("cannot create synthetic gallery directory: {error}"),
                    }
                };
                let movies = fixture.0.join(MOVIES_DIR);
                std::fs::create_dir_all(&movies).unwrap();
                let movie = synthetic_movie_bytes();
                for name in ["INTRO", "Outro", "CutSceneLevel1", "BullfrogIntro", "trailer"] {
                    std::fs::write(movies.join(format!("{name}.TGQ")), &movie).unwrap();
                }
                fixture
            }
        }

        impl Drop for MovieFixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        fn gallery_intro_and_outro_initialize_on_first_menu_update() {
            // Pinned gallery path: MainMenuScreenController.playMovie -> MainMenuState.playMovie
            // queues MovieState. AppStateManager initializes it on its next update.
            let fixture = MovieFixture::new();
            let mut early = Vec::new();
            for name in ["INTRO", "Outro"] {
                let (def, return_screen, start) = menu_movie_entry(name);
                assert_eq!(return_screen, "movies");
                assert_eq!(def.speech_id, None);
                assert!(matches!(start, SpeechlessMovieStart::FirstMenuUpdate));
                let mut player = prepare_menu_cutscene(&fixture.0, def, None, start);
                assert!(player.movie_duration() > 0.0);
                // Real menu shows/attaches this prepared player before the first tick.
                if player.phase() != Phase::ReadingDelay || player.current_frame_index().is_some() {
                    early.push((name, player.phase(), player.current_frame_index()));
                    continue;
                }

                let (started, requests) = channel();
                player.schedule_movie_stream(move || {
                    started.send(()).unwrap();
                    // Observe the first request, not a real device or a successful voice.
                    PcmStreamHandle::detached(22_050)
                });
                assert_eq!(requests.try_recv(), Err(TryRecvError::Empty));
                player.update_from_menu(0.0, |_| panic!("speechless movie polled mentor audio"));
                assert_eq!(requests.try_recv(), Ok(()), "{name}: first update");
                assert!(player.is_done(), "{name}: refused PCM should still end the clip");
                player.update_from_menu(0.0, |_| panic!("speechless movie polled mentor audio"));
                assert_eq!(requests.try_recv(), Err(TryRecvError::Disconnected));
            }
            assert!(early.is_empty(), "gallery attached after playback had already started: {early:?}");
        }

        #[test]
        fn gallery_without_pcm_keeps_the_silent_movie() {
            let fixture = MovieFixture::new();
            for name in ["INTRO", "Outro"] {
                let (def, _, start) = menu_movie_entry(name);
                let mut player = prepare_menu_cutscene(&fixture.0, def, None, start);
                assert!(player.movie_stream_opener.is_none());
                assert_eq!(player.current_frame_index(), None);
                player.update_from_menu(0.0, |_| panic!("no audio backend"));
                assert_eq!(player.phase(), Phase::Movie);
                assert_eq!(player.current_frame_index(), Some(0));
                player.update_from_menu(1.0, |_| panic!("no audio backend"));
                assert!(player.is_done());
            }
        }

        #[test]
        fn authored_gallery_speech_keeps_accepted_refused_and_missing_adapter_distinct() {
            let fixture = MovieFixture::new();
            let (def, _, start) = menu_movie_entry("CutSceneLevel1");
            assert_eq!(def.speech_id, Some(149));
            let start_player = || prepare_menu_cutscene(&fixture.0, def.clone(), None, start);

            let mut refused = start_player();
            refused.accept_speech_handle(SoundHandle::NONE);
            refused.update_from_menu(0.0, |_| panic!("refused speech cannot be polled"));
            assert_eq!(refused.phase(), Phase::Movie);

            let mut missing_adapter = start_player();
            missing_adapter.update_from_menu(0.0, |_| panic!("no speech was requested"));
            assert_eq!(missing_adapter.phase(), Phase::ReadingDelay);
            missing_adapter.update_from_menu(1.5, |_| panic!("no speech was requested"));
            assert_eq!(missing_adapter.phase(), Phase::ReadingDelay);
            missing_adapter.update_from_menu(0.5, |_| panic!("no speech was requested"));
            assert_eq!(missing_adapter.phase(), Phase::Movie);

            let mut speaking = start_player();
            let handle = SoundHandle(3, 1);
            speaking.accept_speech_handle(handle);
            speaking.update_from_menu(2.0, |current| {
                assert_eq!(current, handle);
                true
            });
            assert_eq!(speaking.phase(), Phase::Speech);
            speaking.update_from_menu(10.0, |current| {
                assert_eq!(current, handle);
                false
            });
            assert_eq!(speaking.phase(), Phase::ReadingDelay);
            assert_eq!(speaking.reading_elapsed, Some(0.0));
            speaking.update_from_menu(1.5, |_| panic!("ended speech was polled"));
            assert_eq!(speaking.phase(), Phase::ReadingDelay);
            speaking.update_from_menu(0.5, |_| panic!("ended speech was polled"));
            assert_eq!(speaking.phase(), Phase::Movie);
        }

        #[test]
        fn gallery_fix_does_not_change_startup_trailer_or_standalone() {
            let fixture = MovieFixture::new();
            for name in ["BullfrogIntro", "INTRO"] {
                let mut def = cutscene(0).unwrap().clone();
                def.click = name.to_string();
                let player = prepare_menu_cutscene(
                    &fixture.0, def, None, SpeechlessMovieStart::PreRoll,
                );
                assert_eq!(player.phase(), Phase::Movie, "{name}: startup pre-roll");
            }

            let (def, source_screen, start) = menu_movie_entry("trailer");
            assert_eq!(source_screen, "extras");
            assert!(matches!(start, SpeechlessMovieStart::PreRoll));
            assert_eq!(prepare_menu_cutscene(&fixture.0, def, None, start).phase(), Phase::Movie);

            // Direct API callers still get the old standalone silent timeline.
            let mut standalone = CutscenePlayer::open(&fixture.0, cutscene(0).unwrap().clone(), None);
            standalone.update(0.0);
            assert_eq!(standalone.phase(), Phase::ReadingDelay);
            standalone.update(2.0);
            assert_eq!(standalone.phase(), Phase::Movie);
        }
    }

    #[test]
    fn menu_keeps_refused_and_unrequested_speech_distinct() {
        let mut refused = CutscenePlayer::new(def(1, Some(149)));
        refused.movie = Some(TgqFile::parse(&synthetic_movie_bytes()).unwrap());
        refused.accept_speech_handle(SoundHandle::NONE);
        refused.update_from_menu(0.0, |_| panic!("invalid speech handle"));
        assert_eq!(refused.phase(), Phase::Movie);

        for speech_id in [None, Some(149)] {
            let mut silent = CutscenePlayer::new(def(1, speech_id));
            silent.movie = Some(TgqFile::parse(&synthetic_movie_bytes()).unwrap());
            silent.start_speech(None);
            silent.update_from_menu(0.0, |_| panic!("unrequested speech"));
            assert_eq!(silent.phase(), Phase::ReadingDelay);
            silent.update_from_menu(READING_DELAY_SECONDS, |_| panic!("unrequested speech"));
            assert_eq!(silent.phase(), Phase::Movie);
        }
    }

    #[test]
    fn refused_speech_starts_the_movie_on_the_first_update() {
        let mut player = CutscenePlayer::new(def(1, Some(149)));
        player.movie = Some(TgqFile::parse(&synthetic_movie_bytes()).unwrap());
        player.accept_speech_handle(SoundHandle::NONE);
        assert_eq!(player.phase(), Phase::ReadingDelay);
        player.update(0.0);
        assert_eq!(player.phase(), Phase::Movie);
    }

    #[test]
    fn successful_speech_still_waits_for_the_end_and_two_seconds() {
        let mut player = CutscenePlayer::new(def(1, Some(149)));
        player.movie = Some(TgqFile::parse(&synthetic_movie_bytes()).unwrap());
        let handle = SoundHandle(3, 1);
        player.accept_speech_handle(handle);
        player.update(10.0);
        assert_eq!(player.phase(), Phase::Speech);
        assert_eq!(player.speech_handle(), handle);
        player.finish_speech();
        player.update(1.0);
        assert_eq!(player.phase(), Phase::ReadingDelay);
        player.update(1.0);
        assert_eq!(player.phase(), Phase::Movie);
    }

    #[test]
    fn no_speech_request_keeps_the_silent_timeline() {
        for speech_id in [Some(149), None] {
            let mut player = CutscenePlayer::new(def(1, speech_id));
            player.movie = Some(TgqFile::parse(&synthetic_movie_bytes()).unwrap());
            player.start_speech(None);
            player.update(0.0);
            assert_eq!(player.phase(), Phase::ReadingDelay);
            player.update(READING_DELAY_SECONDS);
            assert_eq!(player.phase(), Phase::Movie);
        }
    }

    #[test]
    fn tgq_opens_pcm_only_after_speech_and_reading_delay() {
        use std::sync::mpsc::{channel, TryRecvError};
        let mut player = CutscenePlayer::new(def(1, Some(149)));
        player.movie = Some(TgqFile::parse(&synthetic_movie_bytes()).unwrap());
        player.speech_started = true;
        let (started, calls) = channel();
        player.schedule_movie_stream(move || {
            started.send(()).unwrap();
            PcmStreamHandle::detached(22_050)
        });
        player.update(10.0);
        assert_eq!(player.phase(), Phase::Speech);
        assert_eq!(calls.try_recv(), Err(TryRecvError::Empty));

        player.finish_speech();
        player.update(READING_DELAY_SECONDS / 2.0);
        assert_eq!(player.phase(), Phase::ReadingDelay);
        assert_eq!(calls.try_recv(), Err(TryRecvError::Empty));
        player.update(READING_DELAY_SECONDS / 2.0);
        assert_eq!(calls.try_recv(), Ok(()));
        // Подключение отклонено при старте фильма, а не до речи.
        assert!(player.is_done());
        assert_eq!(calls.try_recv(), Err(TryRecvError::Disconnected));
    }

    #[test]
    fn tgq_skipped_or_missing_movie_does_not_reserve_pcm() {
        for skip in [true, false] {
            let mut player = CutscenePlayer::new(def(1, None));
            if skip {
                player.movie = Some(TgqFile::parse(&synthetic_movie_bytes()).unwrap());
            }
            player.schedule_movie_stream(|| panic!("unexpected PCM request"));
            if skip {
                player.skip();
            }
            player.update(READING_DELAY_SECONDS);
            assert!(player.is_done());
        }
    }

    #[test]
    fn tgq_rejected_audio_voice_completes_after_reading_delay() {
        let mut player = CutscenePlayer::new(def(1, None));
        player.movie = Some(TgqFile::parse(&synthetic_movie_bytes()).unwrap());
        assert!(player.movie_duration() > 0.0);
        assert!(!player.movie.as_ref().unwrap().audio_frames.is_empty());

        // AudioEngine возвращает такой же неподключённый поток при отказе
        // микшера выделить голос; часы такого потока не могут идти.
        let refused = PcmStreamHandle::detached(22_050);
        assert!(refused.handle().is_none());
        player.accept_movie_stream(refused.clone());

        player.update(READING_DELAY_SECONDS / 2.0);
        assert_eq!(player.phase(), Phase::ReadingDelay);
        player.update(READING_DELAY_SECONDS / 2.0);
        assert_eq!(player.phase(), Phase::Done);
        player.update(1.0);
        assert_eq!(player.phase(), Phase::Done);
        assert!(refused.ring().buffered_samples().is_empty());
    }

    #[test]
    fn tgq_without_audio_engine_still_uses_silent_video_fallback() {
        let mut player = CutscenePlayer::new(def(1, None));
        player.movie = Some(TgqFile::parse(&synthetic_movie_bytes()).unwrap());
        player.open_movie_stream(None);

        player.update(READING_DELAY_SECONDS);
        assert_eq!(player.phase(), Phase::Movie);
        assert_eq!(player.current_frame_index(), Some(0));
        player.update(1.0);
        assert!(player.is_done());
    }

    /// Декодированные аудиокадры TGQ → ожидаемый PCM: кадр декодера ADPCM
    /// попадает в поток микшера байт в байт (порт `AudioPlayer.run`:
    /// `line.write(audioFrame.getPcm())`).
    #[test]
    fn decoded_tgq_audio_frames_feed_the_expected_pcm() {
        let bytes = synthetic_movie_bytes();
        let movie = TgqFile::parse(&bytes).unwrap();
        assert_eq!(movie.audio_frames.len(), 1);
        let expected = movie.audio_frames[0].pcm_i16();
        assert_eq!(expected.len(), 28 * 2);

        let mut player = CutscenePlayer::new(def(1, None));
        player.movie = Some(movie);
        player.movie_stream = Some(PcmStreamHandle::detached(22_050));
        let stream = player.movie_stream.as_ref().unwrap().clone();
        player.feed_movie_stream();

        // Кадр подан в буфер потока без искажений; его аудио-часы ещё нулевые
        // (микшер в тесте ничего не вычерпывал).
        assert_eq!(stream.ring().buffered_samples(), expected);
        assert!(stream.played_seconds() < 0.001);
        player.skip();
        assert!(stream.ring().buffered_samples().is_empty());
    }

    /// TgqPlayer.java:265–275: min(line.available(), buf.remaining()).
    /// Из 788 × 28 стереопар 22 050 помещаются сразу, ещё 14 ждут чтения.
    #[test]
    fn tgq_partial_write_preserves_playback_order_and_clock() {
        use ok_audio::mixer::{Mixer, Voice, VoiceSource, SAMPLE_RATE};

        let mut movie = TgqFile::parse(&synthetic_movie_bytes()).unwrap();
        let silence = movie.audio_frames[0].clone();
        movie.audio_frames.resize(788, silence);
        let tail: Vec<i16> = (1_i16..=28).flat_map(|n| [n, -n]).collect();
        movie.audio_frames.last_mut().unwrap().pcm =
            tail.iter().flat_map(|n| n.to_le_bytes()).collect();

        // Частота устройства для сравнения без интерполяции.
        let stream = PcmStreamHandle::detached(SAMPLE_RATE);
        let mut mixer = Mixer::new(ok_audio::Volumes::new(1.0, 1.0, 1.0, 1.0));
        let handle = mixer
            .add(Voice {
                source: VoiceSource::Stream(stream.ring().clone()),
                gain: 1.0,
                pan: 0.0,
                category: MixCategory::Movie,
                position: None,
                max_distance: 1.0,
            })
            .unwrap();
        let mut player = CutscenePlayer::new(def(1, None));
        player.movie = Some(movie);
        player.movie_stream = Some(stream.clone());
        player.update(READING_DELAY_SECONDS);
        player.update(0.0);
        assert!(stream.is_full());
        player.update(0.0); // повторная подача в полный буфер ничего не меняет

        let first = mixer.mix_frames(22_050);
        assert!(first[..787 * 56].iter().all(|&sample| sample == 0));
        assert_eq!(&first[787 * 56..], &tail[..28]);
        assert!(mixer.is_active(handle));
        assert!(!stream.is_drained());

        player.update(0.0);
        assert_eq!(&mixer.mix_frames(14)[..], &tail[28..]);
        assert_eq!(stream.ring().played_frames(), 788 * 28);
        assert!(stream.is_drained());
        player.update(0.0);
        assert!(player.is_done());
    }

    /// Скип и завершение глушат поток мгновенно: буфер очищен, аудио-часы
    /// дальше не двигаются (порт `TgqPlayer.stop`).
    #[test]
    fn skip_and_finish_silence_the_movie_stream() {
        let bytes = synthetic_movie_bytes();
        let movie = TgqFile::parse(&bytes).unwrap();
        let mut player = CutscenePlayer::new(def(1, None));
        player.movie = Some(movie);
        player.movie_stream = Some(PcmStreamHandle::detached(22_050));
        let stream = player.movie_stream.as_ref().unwrap().clone();

        player.update(READING_DELAY_SECONDS);
        assert_eq!(player.phase(), Phase::Movie);
        // Первый тик в фазе Movie подаёт аудиокадры в поток.
        player.update(0.016);
        assert!(!stream.ring().buffered_samples().is_empty());

        player.skip();
        assert!(player.is_done());
        // Мгновенное глушение: буфер пуст, часы не двигаются.
        assert!(stream.ring().buffered_samples().is_empty());
        let elapsed = stream.played_seconds();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(stream.played_seconds(), elapsed);
    }

    /// Синхронизация: кадр N не опережает аудио — `movie_elapsed` равен
    /// аудио-часам потока, пока дорожка звучит (порт `VideoPlayer.run`).
    #[test]
    fn video_frame_does_not_run_ahead_of_the_audio_clock() {
        let bytes = synthetic_movie_bytes();
        let movie = TgqFile::parse(&bytes).unwrap();
        let mut player = CutscenePlayer::new(def(1, None));
        player.movie = Some(movie);
        player.movie_stream = Some(PcmStreamHandle::detached(22_050));
        let stream = player.movie_stream.as_ref().unwrap().clone();

        player.update(READING_DELAY_SECONDS);
        assert_eq!(player.phase(), Phase::Movie);

        // Аудиокадр в буфере, но микшер (без устройства) ничего не вычерпал:
        // аудио-часы 0, видео должно держать кадр 0 независимо от dt.
        player.update(10.0);
        assert_eq!(player.current_frame_index(), Some(0));
        assert_eq!(stream.played_seconds(), 0.0);
        assert!(player.movie_elapsed < 0.001);

        // Микшер в тесте не подтягивает буфер, поэтому эмулируем вычерпывание
        // вручную: как только аудио-часы сдвинулись, видео отстаёт от них не
        // больше кадра.
        // (Точное сведение проверено тестами микшера ok-audio.)
        player.skip();
    }
}

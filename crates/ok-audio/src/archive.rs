//! Разрешение категорий и событий звука через `SFX.map`, `BANK.map` и `*.sdt`.
//!
//! Порт `toniarts.openkeeper.game.sound.SoundCategory` / `SoundArchive` /
//! `SoundEvent` / `SoundEventGroup` / `SoundLink` / `SoundSample`.
//!
//! `SFX.map` рантайма разбирает [`crate::category`]; legacy
//! `ok_assets::sound::SfxMapFile` здесь намеренно не используется. `BANK.map`
//! читается существующим [`ok_assets::sound::BankMapFile`] — это тот же формат
//! и он не является legacy-описанием `SFX.map`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ok_assets::sound::{BankMapFile, SoundType};
use thiserror::Error;

use crate::category::{self, event_flag, SfxError};
use crate::mixer::MixCategory;

/// Префикс имён речевых категорий (`SoundCategory.SPEECH_PREFIX`).
pub const SPEECH_PREFIX: &str = "SPEECH";
pub const SPEECH_MENTOR: &str = "SPEECH_MENTOR";
pub const SPEECH_MULTIPLAYER: &str = "SPEECH_MULTIPLAYER";
pub const SPEECH_HORNY: &str = "SPEECH_HORNY";
pub const SPEECH_MYPETDUNGEON: &str = "SPEECH_MYPETDUNGEON";

/// Каналы из `SoundManager`: номера битов маски канала категории.
pub const CHANNEL_MASTER: u8 = 0;
pub const CHANNEL_MUSIC: u8 = 1;
pub const CHANNEL_SPEECH: u8 = 2;
pub const CHANNEL_EFFECTS: u8 = 3;

/// Ошибка загрузки звукового банка.
#[derive(Error, Debug)]
pub enum ArchiveError {
    #[error("sound archive I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Assets(#[from] ok_assets::sound::SoundError),
    #[error(transparent)]
    Category(#[from] SfxError),
    #[error("SDT clip index {index} is out of range (0..{count})")]
    ClipOutOfRange { index: u32, count: usize },
    #[error("SDT clip {0} is a BLANK entry")]
    BlankClip(u32),
    #[error("SDT clip {0} points past the end of the archive")]
    TruncatedClip(u32),
    #[error("SDT clip {0} has an unknown sound type")]
    UnknownClipFormat(u32),
}

/// Формат закодированных данных клипа.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipFormat {
    /// PCM без контейнера (Java добавляет RIFF-заголовок только при экспорте).
    Wav,
    /// MPEG-1/2 audio layer 1/2.
    Mp2,
}

/// Клип, извлечённый из `*.sdt` по 1-based индексу.
#[derive(Debug, Clone)]
pub struct SdtClip {
    /// Имя клипа из 16-байтного поля записи (с исправленным расширением).
    pub name: String,
    /// Данные клипа как они лежат в архиве.
    pub bytes: Arc<[u8]>,
    pub format: ClipFormat,
    pub sample_rate: u32,
    /// 1 — моно, 2 — стерео.
    pub channels: u8,
    pub bits_per_sample: u8,
    /// Длина декодированного клипа в байтах 16-битного PCM (`nSamples`).
    pub pcm_bytes: Option<u32>,
}

/// Запись `*.sdt`: 40-байтный заголовок и абсолютное смещение данных.
#[derive(Debug, Clone)]
pub struct SdtFile {
    data: Arc<[u8]>,
    entries: Vec<Option<ok_assets::sound::SdtFileEntry>>,
}

impl SdtFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ArchiveError> {
        let data = std::fs::read(path)?;
        Self::parse(&data)
    }

    pub fn parse(data: &[u8]) -> Result<Self, ArchiveError> {
        let parsed = ok_assets::sound::SdtFile::parse(data)?;
        Ok(Self {
            data: Arc::from(data),
            entries: parsed.entries,
        })
    }

    /// Число записей, включая пустые BLANK-слоты.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Все слоты; `None` — BLANK-запись, как `null` в Java.
    pub fn entries(&self) -> impl Iterator<Item = Option<&ok_assets::sound::SdtFileEntry>> {
        self.entries.iter().map(Option::as_ref)
    }

    /// Извлекает клип по 1-based индексу (`SoundArchive` использует 1-based).
    pub fn read_clip(&self, index: u32) -> Result<SdtClip, ArchiveError> {
        let slot = index
            .checked_sub(1)
            .and_then(|i| self.entries.get(i as usize))
            .ok_or(ArchiveError::ClipOutOfRange {
                index,
                count: self.entries.len(),
            })?;
        let entry = slot.as_ref().ok_or(ArchiveError::BlankClip(index))?;

        let start = entry.data_offset as usize;
        let end = start
            .checked_add(entry.data_size as usize)
            .filter(|end| *end <= self.data.len())
            .ok_or(ArchiveError::TruncatedClip(index))?;

        let (format, channels) = match entry.sound_type {
            Some(SoundType::WavMono) => (ClipFormat::Wav, 1),
            Some(SoundType::WavStereo) => (ClipFormat::Wav, 2),
            Some(SoundType::Mp2Mono) => (ClipFormat::Mp2, 1),
            Some(SoundType::Mp2Stereo) => (ClipFormat::Mp2, 2),
            _ => return Err(ArchiveError::UnknownClipFormat(index)),
        };
        let name = entry
            .fixed_file_name()
            .unwrap_or_else(|_| entry.name.clone());

        Ok(SdtClip {
            name,
            bytes: Arc::from(&self.data[start..end]),
            format,
            sample_rate: entry.sample_rate as u32,
            channels,
            bits_per_sample: entry.bits_per_sample,
            pcm_bytes: (entry.n_samples > 0).then_some(entry.n_samples),
        })
    }
}

/// Готовый к проигрыванию клип, выбранный из события.
#[derive(Debug, Clone)]
pub struct ClipRequest {
    /// Закодированные данные клипа.
    pub payload: Arc<[u8]>,
    /// Формат данных (WAV PCM или MPEG layer 1/2).
    pub format: ClipFormat,
    /// Имя клипа для диагностики.
    pub clip_name: String,
    /// Частота из заголовка `*.sdt`.
    pub sample_rate: u32,
    pub channels: u8,
    pub bits_per_sample: u8,
    /// Длина в байтах 16-битного PCM: клипы обрезаются до неё, чтобы
    /// последовательные сегменты музыки стыковались без щелчков.
    pub pcm_bytes: Option<u32>,
    /// SFX map metadata of this exact selected sample/group.
    pub duration_ms: i32,
    pub delay_min: u16,
    pub delay_max: u16,
    pub event_id: u32,
    pub event_flags: u16,
    pub priority: i32,
    /// Громкость группы (volumeMin..volumeMax), 0..1.
    pub gain: f32,
    /// Java SoundRng.pitch, as a rate multiplier (unity = 1).
    pub pitch: f32,
    /// Максимальная слышимость группы в тайлах (`SoundEventGroup.maxDistance`).
    pub max_distance: f32,
    /// Голос зациклен (музыка, ambience bed).
    pub looping: bool,
    /// Канал громкости.
    pub category: MixCategory,
}

impl ClipRequest {
    /// The decoder and metadata keep their native sample rate; only the
    /// rate consumed by the playback resampler is adjusted.
    pub(crate) fn playback_rate(&self, native_rate: u32) -> u32 {
        pitch_adjusted_rate(native_rate, self.pitch)
    }

    /// Представление для [`crate::decoder::decode_clip`].
    pub fn to_sdt_clip(&self) -> SdtClip {
        SdtClip {
            name: self.clip_name.clone(),
            bytes: self.payload.clone(),
            format: self.format,
            sample_rate: self.sample_rate,
            channels: self.channels,
            bits_per_sample: self.bits_per_sample,
            pcm_bytes: self.pcm_bytes,
        }
    }
}

fn authored_pitch(percent_offset: i32) -> f32 {
    ((100 + percent_offset) as f32 * 0.01).clamp(0.5, 2.0)
}

fn pitch_adjusted_rate(native_rate: u32, pitch: f32) -> u32 {
    (f64::from(native_rate) * f64::from(pitch)).round() as u32
}

/// Сегмент музыки, выбранный по property-ссылкам (`SoundSequencer.next`).
#[derive(Debug, Clone)]
pub struct MusicSegment {
    /// 0-based индекс группы в событии.
    pub group_index: usize,
    pub clip: ClipRequest,
}

/// Один клип внутри группы (`SoundSample`).
#[derive(Debug, Clone)]
pub struct SoundSample {
    /// 1-based индекс клипа в архиве.
    pub clip: u32,
    /// Накопленный вес для выбора клипа.
    pub cumulative_weight: i32,
    /// Длительность в мс для цепочек.
    pub duration_ms: i32,
    /// 1-based ссылка на `BANK.map`.
    pub bank_ref: u16,
    /// Разрешённый архив клипа.
    pub archive: Option<Arc<SoundArchive>>,
}

impl SoundSample {
    /// 1-based имя клипа, если архив найден.
    pub fn clip_name(&self) -> Option<&str> {
        self.archive.as_ref()?.clip_name(self.clip)
    }

    /// Извлекает данные клипа из `*.sdt`.
    pub fn read_clip(&self) -> Option<SdtClip> {
        self.archive.as_ref()?.read_clip(self.clip)
    }
}

/// Ссылка на другую группу события (`SoundLink`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundLink {
    /// 1-based индекс группы в событии.
    pub group_index: u16,
    pub property_min: u8,
    pub property_max: u8,
}

impl SoundLink {
    pub fn matches(&self, property: i32) -> bool {
        property < 0
            || (property >= self.property_min as i32 && property <= self.property_max as i32)
    }
}

/// Выбираемая группа клипов события (`SoundEventGroup`).
#[derive(Debug, Clone)]
pub struct SoundEventGroup {
    pub volume_min: u8,
    pub volume_max: u8,
    pub pitch_min: i8,
    pub pitch_max: i8,
    pub delay_min: u16,
    pub delay_max: u16,
    pub property_key1: u8,
    pub property_flags1: u8,
    pub property_key2: u8,
    pub property_flags2: u8,
    pub cumulative_weight: u16,
    pub max_distance: f32,
    pub samples: Vec<SoundSample>,
    pub links: Vec<SoundLink>,
}

/// Событие категории (`SoundEvent`).
#[derive(Debug, Clone)]
pub struct SoundEvent {
    pub id: u32,
    pub priority: i32,
    pub flags: u16,
    pub groups: Vec<SoundEventGroup>,
}

impl SoundEvent {
    /// Группа по 1-based индексу, как `SoundEvent.getGroup`.
    pub fn group(&self, index1_based: usize) -> Option<&SoundEventGroup> {
        self.groups.get(index1_based.checked_sub(1)?)
    }

    pub fn has_property_links(&self) -> bool {
        self.flags & event_flag::PROPERTY_LINKS != 0
    }

    pub fn is_deferred(&self) -> bool {
        self.flags & event_flag::DEFERRED != 0
    }

    pub fn is_repeating(&self) -> bool {
        self.flags & event_flag::REPEATING != 0
    }

    /// Порт `SoundSequencer.next`: 0-based группы, достижимые по ссылкам
    /// группы `from_group` (или первичной) и подходящие под `property`
    /// (интенсивность музыки). Ссылки повторяются в данных и тем самым
    /// взвешивают выбор, как в Java.
    pub fn music_link_targets(&self, property: i32, from_group: Option<usize>) -> Vec<usize> {
        let from = from_group
            .filter(|index| *index < self.groups.len())
            .unwrap_or(0);
        let Some(group) = self.groups.get(from) else {
            return Vec::new();
        };
        group
            .links
            .iter()
            .filter_map(|link| {
                let target = (link.group_index as usize).checked_sub(1)?;
                (target < self.groups.len() && link.matches(property)).then_some(target)
            })
            .collect()
    }

    /// Первая группа с сэмплами: file-based fallback, когда ни одна
    /// property-ссылка не подошла (в Java музыка замолкает, здесь играем
    /// базовый файл события).
    pub fn fallback_group(&self) -> Option<usize> {
        self.groups
            .iter()
            .position(|group| !group.samples.is_empty())
    }
}

/// Одна категория: `SFX.map` и `BANK.map` (`SoundCategory`).
#[derive(Debug, Clone)]
pub struct SoundCategory {
    pub name: String,
    pub folder: PathBuf,
    pub channel_mask: u8,
    pub eax_environment: u16,
    pub eax_volume: f32,
    pub eax_decay: f32,
    pub eax_damping: f32,
    pub events: BTreeMap<u32, SoundEvent>,
}

impl SoundCategory {
    pub fn event(&self, id: u32) -> Option<&SoundEvent> {
        self.events.get(&id)
    }

    pub fn has_event(&self, id: u32) -> bool {
        self.events.contains_key(&id)
    }

    /// Бит канала выставлен в маске категории.
    pub fn uses_channel(&self, channel: u8) -> bool {
        channel < 8 && self.channel_mask & (1 << channel) != 0
    }
}

/// Загруженный `*.sdt` с именами клипов (`SoundArchive`).
#[derive(Debug, Clone)]
pub struct SoundArchive {
    pub name: String,
    pub sdt_path: Option<PathBuf>,
    /// Разобранный архив, готовый отдавать клипы.
    pub sdt: Option<Arc<SdtFile>>,
    /// Имена клипов 0-based; `None` — пустая запись BLANK.
    pub clip_names: Vec<Option<String>>,
    /// Длина каждого клипа в байтах 16-битного PCM.
    pub clip_pcm_bytes: Vec<u32>,
}

impl SoundArchive {
    /// Загружает архив по имени из `BANK.map`; ищет `HD.sdt`, затем `HW.sdt`
    /// относительно `sfx` (`SoundArchive.doLoad`).
    pub fn load(sfx_root: &Path, archive_name: &str) -> Self {
        let name = archive_name
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_string();
        let sdt_path = find_sdt_file(sfx_root, &name);
        let sdt = sdt_path
            .as_ref()
            .and_then(|path| SdtFile::open(path).ok())
            .map(Arc::new);

        let mut clip_names = Vec::new();
        let mut clip_pcm_bytes = Vec::new();
        if let Some(archive) = &sdt {
            for entry in archive.entries() {
                clip_names.push(entry.and_then(|entry| entry.fixed_file_name().ok()));
                clip_pcm_bytes.push(entry.map(|entry| entry.n_samples).unwrap_or(0));
            }
        }

        Self {
            name,
            sdt_path,
            sdt,
            clip_names,
            clip_pcm_bytes,
        }
    }

    /// 1-based имя клипа.
    pub fn clip_name(&self, clip: u32) -> Option<&str> {
        self.clip_names
            .get(clip.checked_sub(1)? as usize)?
            .as_deref()
    }

    /// 1-based длина клипа в байтах PCM.
    pub fn clip_pcm_bytes(&self, clip: u32) -> Option<u32> {
        self.clip_pcm_bytes
            .get(clip.checked_sub(1)? as usize)
            .copied()
    }

    /// 1-based клип из `*.sdt`.
    pub fn read_clip(&self, clip: u32) -> Option<SdtClip> {
        self.sdt.as_ref()?.read_clip(clip).ok()
    }

    pub fn clip_count(&self) -> usize {
        self.clip_names.len()
    }
}

fn find_sdt_file(sfx_root: &Path, archive_name: &str) -> Option<PathBuf> {
    for part in ["HD.sdt", "HW.sdt"] {
        let path = sfx_root.join(format!("{archive_name}{part}"));
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

/// Разобранная категория или архив звука по требованию.
type LazySound<T> = Option<Arc<T>>;

/// Корень звуковых данных и кэш разобранных категорий/архивов.
#[derive(Debug)]
pub struct SoundBank {
    sfx_root: PathBuf,
    /// Ключ — (useGlobal, имя категории в верхнем регистре).
    categories: RefCell<HashMap<(bool, String), LazySound<SoundCategory>>>,
    /// Ключ — имя архива из `BANK.map` в нижнем регистре.
    archives: RefCell<HashMap<String, LazySound<SoundArchive>>>,
    rng: Cell<u64>,
}

impl SoundBank {
    /// `dk2_root/Data/Sound/sfx`, как `PathUtils.DKII_SFX_FOLDER`.
    pub fn open(dk2_root: impl AsRef<Path>) -> Result<Self, ArchiveError> {
        Ok(Self {
            sfx_root: dk2_root.as_ref().join("Data").join("Sound").join("sfx"),
            categories: RefCell::new(HashMap::new()),
            archives: RefCell::new(HashMap::new()),
            rng: Cell::new(0x9E37_79B9_7F4A_7C15),
        })
    }

    pub fn sfx_root(&self) -> &Path {
        &self.sfx_root
    }

    /// Категория по имени: SPEECH_* сначала локальная, остальные — сначала
    /// глобальная (`SoundManager.loadCategory`).
    pub fn category(&self, name: &str) -> Option<Arc<SoundCategory>> {
        if name.is_empty() {
            return None;
        }
        let speech = name.to_ascii_uppercase().starts_with(SPEECH_PREFIX);
        let order: [bool; 2] = if speech { [false, true] } else { [true, false] };
        for use_global in order {
            if let Some(category) = self.cached_category(name, use_global) {
                return Some(category);
            }
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn add_test_category(&self, category: SoundCategory) {
        self.categories.borrow_mut().insert((true, category.name.to_ascii_uppercase()), Some(Arc::new(category)));
    }

    fn cached_category(&self, name: &str, use_global: bool) -> Option<Arc<SoundCategory>> {
        let key = (use_global, name.to_ascii_uppercase());
        if let Some(hit) = self.categories.borrow().get(&key) {
            return hit.clone();
        }
        let loaded = self.parse_category(name, use_global).map(Arc::new);
        self.categories.borrow_mut().insert(key, loaded.clone());
        loaded
    }

    fn parse_category(&self, name: &str, use_global: bool) -> Option<SoundCategory> {
        let lower = name.to_ascii_lowercase();
        let folder = if use_global {
            self.sfx_root.join("Global")
        } else {
            self.sfx_root.join(&lower)
        };
        let data = std::fs::read(folder.join(format!("{lower}SFX.map"))).ok()?;
        let map = category::SfxMap::parse(&data).ok()?;
        if map.events.is_empty() {
            return None;
        }
        let bank = BankMapFile::open(folder.join(format!("{lower}BANK.map"))).ok();

        let category::SfxMap {
            channel_mask,
            eax_environment,
            eax_volume,
            eax_decay,
            eax_damping,
            events: sfx_events,
            ..
        } = map;

        let mut events = BTreeMap::new();
        for (id, sfx_event) in sfx_events {
            let groups = sfx_event
                .groups
                .into_iter()
                .map(|group| SoundEventGroup {
                    volume_min: group.volume_min,
                    volume_max: group.volume_max,
                    pitch_min: group.pitch_min,
                    pitch_max: group.pitch_max,
                    delay_min: group.delay_min,
                    delay_max: group.delay_max,
                    property_key1: group.property_key1,
                    property_flags1: group.property_flags1,
                    property_key2: group.property_key2,
                    property_flags2: group.property_flags2,
                    cumulative_weight: group.cumulative_weight,
                    max_distance: group.max_distance,
                    samples: group
                        .samples
                        .into_iter()
                        .map(|sample| SoundSample {
                            clip: sample.clip,
                            cumulative_weight: sample.cumulative_weight,
                            duration_ms: sample.duration_ms,
                            bank_ref: sample.bank_ref,
                            archive: self.archive_for(bank.as_ref(), sample.bank_ref),
                        })
                        .collect(),
                    links: group
                        .links
                        .into_iter()
                        .map(|link| SoundLink {
                            group_index: link.group_index,
                            property_min: link.property_min,
                            property_max: link.property_max,
                        })
                        .collect(),
                })
                .collect();
            events.insert(
                id,
                SoundEvent {
                    id,
                    priority: sfx_event.priority,
                    flags: sfx_event.flags,
                    groups,
                },
            );
        }

        Some(SoundCategory {
            name: name.to_string(),
            folder,
            channel_mask,
            eax_environment,
            eax_volume,
            eax_decay,
            eax_damping,
            events,
        })
    }

    fn archive_for(&self, bank: Option<&BankMapFile>, bank_ref: u16) -> Option<Arc<SoundArchive>> {
        let entry = bank?.entries.get((bank_ref as usize).checked_sub(1)?)?;
        let key = entry.name.to_ascii_lowercase();
        if let Some(hit) = self.archives.borrow().get(&key) {
            return hit.clone();
        }
        let archive = Arc::new(SoundArchive::load(&self.sfx_root, &entry.name));
        self.archives
            .borrow_mut()
            .insert(key, Some(archive.clone()));
        Some(archive)
    }

    /// Событие `event` категории `category`, с разрешением property-ссылок.
    pub fn resolve(
        &self,
        category_name: &str,
        event_id: u32,
        property: i32,
    ) -> Option<ClipRequest> {
        let category = self.category(category_name)?;
        let event = category.events.get(&event_id)?;
        let group = self.select_group(event, property)?;
        let sample = self.pick_sample(&group.samples)?;
        let clip = sample.read_clip()?;
        Some(self.clip_request(category_name, group, event, clip, sample.duration_ms))
    }

    /// Собирает [`ClipRequest`] из группы и уже извлечённого клипа.
    fn clip_request(
        &self,
        category_name: &str,
        group: &SoundEventGroup,
        event: &SoundEvent,
        clip: SdtClip,
        duration_ms: i32,
    ) -> ClipRequest {
        ClipRequest {
            payload: clip.bytes,
            format: clip.format,
            clip_name: clip.name,
            sample_rate: clip.sample_rate,
            channels: clip.channels,
            bits_per_sample: clip.bits_per_sample,
            pcm_bytes: clip.pcm_bytes,
            duration_ms,
            delay_min: group.delay_min,
            delay_max: group.delay_max,
            gain: self.group_gain(group),
            pitch: authored_pitch(if group.pitch_min == group.pitch_max {
                i32::from(group.pitch_min)
            } else {
                self.random_range(i32::from(group.pitch_min), i32::from(group.pitch_max))
            }),
            max_distance: group.max_distance,
            looping: event.is_repeating(),
            event_id: event.id,
            event_flags: event.flags,
            priority: event.priority,
            category: mix_category(category_name),
        }
    }

    /// Chained events choose from all groups afresh, not only the primary
    /// group used to create the voice (SoundEngine.updateChain).
    pub(crate) fn resolve_chain_child(&self, category_name: &str, event_id: u32) -> Option<ClipRequest> {
        let category = self.category(category_name)?;
        let event = category.events.get(&event_id)?;
        let groups: Vec<_> = (0..event.groups.len()).collect();
        if groups.is_empty() {
            return None;
        }
        let index = self.pick_index(&groups, |index| i32::from(event.groups[index].cumulative_weight));
        let group = &event.groups[index];
        let sample = self.pick_sample(&group.samples)?;
        let mut request = self.clip_request(category_name, group, event, sample.read_clip()?, sample.duration_ms);
        request.looping = false;
        Some(request)
    }

    /// Речь по id события (`SoundManager.playSound` для SPEECH_*).
    pub fn resolve_speech(&self, id: u32) -> Option<ClipRequest> {
        self.resolve(SPEECH_MENTOR, id, -1)
    }

    /// Следующий сегмент музыки строго по `SoundSequencer`: идём по ссылкам
    /// `from_group` (или первичной группы) и выбираем равномерно среди
    /// подходящих под интенсивность. `None` — ни одна ссылка не подошла.
    pub fn next_music_segment(
        &self,
        track: u32,
        intensity: i32,
        from_group: Option<usize>,
    ) -> Option<MusicSegment> {
        let category = self.category("MUSIC")?;
        let event = category.events.get(&track)?;
        let targets = event.music_link_targets(intensity, from_group);
        if targets.is_empty() {
            return None;
        }
        let index = targets[(self.next_rand() % targets.len() as u64) as usize];
        self.music_segment(category.as_ref(), event, index)
    }

    /// Сегмент музыки с file-based fallback: если property-ссылки не
    /// подошли, играем базовую группу события вместо тишины.
    pub fn resolve_music_segment(
        &self,
        track: u32,
        intensity: i32,
        from_group: Option<usize>,
    ) -> Option<MusicSegment> {
        if let Some(segment) = self.next_music_segment(track, intensity, from_group) {
            return Some(segment);
        }
        let category = self.category("MUSIC")?;
        let event = category.events.get(&track)?;
        let index = event.fallback_group()?;
        self.music_segment(category.as_ref(), event, index)
    }

    /// Сегмент музыки по треку и интенсивности 0..100 (`SoundSequencer`).
    pub fn resolve_music(&self, track: u32, intensity: i32) -> Option<ClipRequest> {
        self.resolve_music_segment(track, intensity, None)
            .map(|segment| segment.clip)
    }

    fn music_segment(
        &self,
        category: &SoundCategory,
        event: &SoundEvent,
        index: usize,
    ) -> Option<MusicSegment> {
        let group = event.groups.get(index)?;
        let sample = self.pick_sample(&group.samples)?;
        let clip = sample.read_clip()?;
        Some(MusicSegment {
            group_index: index,
            clip: self.clip_request(&category.name, group, event, clip, sample.duration_ms),
        })
    }

    /// `SoundEngine.selectGroup`: первичная группа либо группа, достижимая по
    /// property-ссылкам и подходящая под текущее свойство.
    fn select_group<'a>(
        &self,
        event: &'a SoundEvent,
        property: i32,
    ) -> Option<&'a SoundEventGroup> {
        let primary = event.groups.first()?;
        if property < 0 || !event.has_property_links() {
            return Some(primary);
        }

        // Все группы, достижимые из первичной (primary.resolve()).
        let mut reachable = vec![false; event.groups.len()];
        let mut queue = vec![0usize];
        reachable[0] = true;
        while let Some(index) = queue.pop() {
            for link in &event.groups[index].links {
                if let Some(target) = (link.group_index as usize).checked_sub(1) {
                    if target < reachable.len() && !reachable[target] {
                        reachable[target] = true;
                        queue.push(target);
                    }
                }
            }
        }

        let candidates: Vec<usize> = event
            .groups
            .iter()
            .enumerate()
            .filter(|(index, group)| {
                reachable[*index]
                    && group.links.iter().any(|link| {
                        link.group_index as usize == index + 1 || link.matches(property)
                    })
            })
            .map(|(index, _)| index)
            .collect();

        if candidates.is_empty() {
            return Some(primary);
        }
        let chosen = self.pick_index(&candidates, |index| {
            event.groups[index].cumulative_weight as i32
        });
        event.groups.get(chosen)
    }

    fn pick_sample<'a>(&self, samples: &'a [SoundSample]) -> Option<&'a SoundSample> {
        if samples.is_empty() {
            return None;
        }
        let indices: Vec<usize> = (0..samples.len()).collect();
        let index = self.pick_index(&indices, |index| samples[index].cumulative_weight);
        samples.get(index)
    }

    /// Взвешенный выбор по схеме DKII: веса — накопленные суммы, общий вес
    /// равен весу последнего кандидата (`SoundRng.pick`).
    fn pick_index(&self, candidates: &[usize], weight: impl Fn(usize) -> i32) -> usize {
        let total = candidates
            .last()
            .map(|index| weight(*index).max(0))
            .unwrap_or(0);
        if total <= 0 {
            return candidates[0];
        }
        let roll = (self.next_rand() % total as u64) as i32;
        for candidate in candidates {
            if roll < weight(*candidate) {
                return *candidate;
            }
        }
        *candidates.last().unwrap()
    }

    fn group_gain(&self, group: &SoundEventGroup) -> f32 {
        let low = group.volume_min as i32 - 100;
        let high = group.volume_max as i32 - 100;
        let volume = 100 + self.random_range(low, high);
        (volume.clamp(0, 127) as f32 / 100.0).clamp(0.0, 1.0)
    }

    fn random_range(&self, low: i32, high: i32) -> i32 {
        let span = (high - low + 1).max(1) as u64;
        low + (self.next_rand() % span) as i32
    }

    fn next_rand(&self) -> u64 {
        let mut x = self.rng.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng.set(x);
        x
    }
}

fn mix_category(name: &str) -> MixCategory {
    let upper = name.to_ascii_uppercase();
    if upper.starts_with(SPEECH_PREFIX) {
        MixCategory::Voice
    } else if upper == "MUSIC" {
        MixCategory::Music
    } else {
        MixCategory::Sfx
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_u16(b: &mut Vec<u8>, v: u16) {
        b.extend_from_slice(&v.to_le_bytes());
    }

    fn put_u32(b: &mut Vec<u8>, v: u32) {
        b.extend_from_slice(&v.to_le_bytes());
    }

    /// Минимальный `*.sdt`: одна WAV_MONO-запись с 4 байтами PCM.
    fn synthetic_sdt() -> Vec<u8> {
        let mut b = Vec::new();
        put_u32(&mut b, 1); // count
        put_u32(&mut b, 8); // entry offset
        put_u32(&mut b, 40); // header size
        put_u32(&mut b, 4); // data size
        let mut name = [0u8; 16];
        name[..8].copy_from_slice(b"TEST.WAV");
        b.extend_from_slice(&name);
        put_u16(&mut b, 22_050);
        b.push(16); // bits per sample
        b.push(2); // WavMono
        put_u32(&mut b, 0);
        put_u32(&mut b, 4); // nSamples
        put_u32(&mut b, 0);
        b.extend_from_slice(&[1, 0, 2, 0]);
        b
    }

    #[test]
    fn event_group_pitch_changes_only_the_playback_rate_and_clamps_as_java() {
        assert_eq!(pitch_adjusted_rate(48_000, authored_pitch(0)), 48_000);
        assert_eq!(pitch_adjusted_rate(48_000, authored_pitch(25)), 60_000);
        assert_eq!(pitch_adjusted_rate(48_000, authored_pitch(-25)), 36_000);
        assert_eq!(pitch_adjusted_rate(48_000, authored_pitch(-128)), 24_000);
        assert_eq!(pitch_adjusted_rate(48_000, authored_pitch(127)), 96_000);
    }

    #[test]
    fn reads_a_synthetic_sdt_clip() {
        let sdt = SdtFile::parse(&synthetic_sdt()).unwrap();
        let clip = sdt.read_clip(1).unwrap();
        assert_eq!(clip.name, "TEST.WAV");
        assert_eq!(clip.format, ClipFormat::Wav);
        assert_eq!(clip.channels, 1);
        assert_eq!(clip.bits_per_sample, 16);
        assert_eq!(clip.sample_rate, 22_050);
        assert_eq!(clip.pcm_bytes, Some(4));
        assert_eq!(&*clip.bytes, &[1, 0, 2, 0]);
    }

    #[test]
    fn rejects_out_of_range_and_blank_clips() {
        let sdt = SdtFile::parse(&synthetic_sdt()).unwrap();
        assert!(matches!(
            sdt.read_clip(2),
            Err(ArchiveError::ClipOutOfRange { .. })
        ));
        assert!(matches!(
            sdt.read_clip(0),
            Err(ArchiveError::ClipOutOfRange { .. })
        ));
    }

    fn sample_group(links: &[(u16, u8, u8)], with_sample: bool) -> SoundEventGroup {
        SoundEventGroup {
            volume_min: 100,
            volume_max: 100,
            pitch_min: 0,
            pitch_max: 0,
            delay_min: 0,
            delay_max: 0,
            property_key1: 0,
            property_flags1: 0,
            property_key2: 0,
            property_flags2: 0,
            cumulative_weight: 1,
            max_distance: 0.0,
            samples: if with_sample {
                vec![SoundSample {
                    clip: 1,
                    cumulative_weight: 1,
                    duration_ms: 1_000,
                    bank_ref: 1,
                    archive: None,
                }]
            } else {
                Vec::new()
            },
            links: links
                .iter()
                .map(|&(group_index, property_min, property_max)| SoundLink {
                    group_index,
                    property_min,
                    property_max,
                })
                .collect(),
        }
    }

    #[test]
    fn resolves_timing_from_selected_property_group_and_sample() {
        let mut primary = sample_group(&[(2, 40, 60)], true);
        let mut selected = sample_group(&[(2, 40, 60)], true);
        let archive = Arc::new(SoundArchive {
            name: "fixture".into(), sdt_path: None,
            sdt: Some(Arc::new(SdtFile::parse(&synthetic_sdt()).unwrap())),
            clip_names: vec![Some("TEST.WAV".into())],
            clip_pcm_bytes: vec![4],
        });
        primary.samples[0].archive = Some(archive.clone());
        primary.samples[0].duration_ms = 600;
        primary.cumulative_weight = 0;
        selected.samples[0].archive = Some(archive);
        selected.samples[0].duration_ms = 2100;
        selected.delay_min = 250;
        selected.delay_max = 400;
        let category = SoundCategory {
            name: "AMBIENCE".into(), folder: PathBuf::new(), channel_mask: 0,
            eax_environment: 0, eax_volume: 0.0, eax_decay: 0.0, eax_damping: 0.0,
            events: [(1, SoundEvent {
                id: 1, priority: 0, flags: event_flag::PROPERTY_LINKS,
                groups: vec![primary, selected],
            })].into(),
        };
        let bank = SoundBank::open(Path::new("/")).unwrap();
        bank.categories.borrow_mut().insert((true, category.name.clone()), Some(Arc::new(category)));
        let primary = bank.resolve("AMBIENCE", 1, -1).unwrap();
        assert_eq!((primary.duration_ms, primary.delay_min, primary.delay_max), (600, 0, 0));
        let selected = bank.resolve("AMBIENCE", 1, 50).unwrap();
        assert_eq!((selected.duration_ms, selected.delay_min, selected.delay_max), (2100, 250, 400));
    }

    /// MUSIC-событие как 343/345: первичная группа без сэмплов ссылается на
    /// сегменты по диапазонам интенсивности.
    fn music_event() -> SoundEvent {
        SoundEvent {
            id: 343,
            priority: 0,
            flags: event_flag::PROPERTY_LINKS | event_flag::REPEATING,
            groups: vec![
                sample_group(&[(2, 0, 39), (3, 40, 100)], false),
                sample_group(&[(2, 0, 39)], true),
                sample_group(&[(3, 40, 100)], true),
            ],
        }
    }

    #[test]
    fn music_intensity_selects_the_linked_group() {
        let event = music_event();
        assert_eq!(event.music_link_targets(0, None), vec![1]);
        assert_eq!(event.music_link_targets(20, None), vec![1]);
        assert_eq!(event.music_link_targets(40, None), vec![2]);
        assert_eq!(event.music_link_targets(100, None), vec![2]);
        // Из текущего сегмента ссылка ведёт только в его же диапазон.
        assert_eq!(event.music_link_targets(20, Some(1)), vec![1]);
        assert!(event.music_link_targets(80, Some(1)).is_empty());
    }

    #[test]
    fn music_falls_back_to_the_first_group_with_a_file() {
        let event = music_event();
        assert_eq!(event.fallback_group(), Some(1));
        let no_samples = SoundEvent {
            groups: vec![sample_group(&[], false)],
            ..music_event()
        };
        assert_eq!(no_samples.fallback_group(), None);
    }
}

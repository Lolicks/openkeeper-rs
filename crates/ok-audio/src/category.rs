//! Runtime-парсер `SFX.map` категорий звука Dungeon Keeper II.
//!
//! Порт полей `toniarts.openkeeper.game.sound.SoundCategory.EventHeader` /
//! `GroupHeader` и логики `parseEvents`/`readEvent`. Это отдельный модуль:
//! legacy `ok_assets::sound::SfxMapFile` описывает другой, инструментальный
//! формат (`sound.sfx.*`) и для рантайма не подходит.
//!
//! Формат little-endian:
//! - заголовок 0x1C байт, число записей — `u32` по смещению 0x18;
//! - запись: 24-байтный заголовок, затем `eventCount` 20-байтных заголовков
//!   событий, затем для каждого события его группы;
//! - группа: 42-байтный заголовок, затем `sampleCount` 16-байтных сэмплов и
//!   `linkCount` 8-байтных ссылок.

use std::collections::BTreeMap;

use ok_assets::bytes::{ByteReader, UnexpectedEof};

/// Размер заголовка файла (`SoundCategory.SFX_HEADER_SIZE`).
pub const HEADER_SIZE: usize = 0x1C;
/// Смещение числа записей в заголовке (`SoundCategory.SFX_ENTRY_COUNT_OFFSET`).
pub const ENTRY_COUNT_OFFSET: usize = 0x18;

/// Флаги события (`SoundEventFlag`).
pub mod event_flag {
    pub const DEFERRED: u16 = 0x0001;
    pub const SEGMENTED: u16 = 0x0002;
    pub const REPEATING: u16 = 0x0004;
    pub const LOOP_EACH: u16 = 0x0008;
    pub const LINEAR_SEQUENCE: u16 = 0x0010;
    pub const BACKEND_EVENT: u16 = 0x0020;
    pub const HEAD_RELATIVE: u16 = 0x0200;
    pub const PROPERTY_LINKS: u16 = 0x0400;
}

#[derive(thiserror::Error, Debug)]
pub enum SfxError {
    #[error("unexpected end of SFX.map: requested {requested} byte(s) at offset {offset}, only {remaining} left")]
    Eof {
        offset: usize,
        requested: usize,
        remaining: usize,
    },
    #[error("SFX.map is shorter than its {HEADER_SIZE}-byte header")]
    TruncatedHeader,
    #[error("SFX.map has trailing data at offset {0}")]
    TrailingData(usize),
}

impl From<UnexpectedEof> for SfxError {
    fn from(e: UnexpectedEof) -> Self {
        SfxError::Eof {
            offset: e.offset,
            requested: e.requested,
            remaining: e.remaining,
        }
    }
}

/// Разобранный `SFX.map` одной категории.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SfxMap {
    /// Маска каналов: биты [`crate::archive::CHANNEL_MASTER`] и т. д.
    pub channel_mask: u8,
    pub eax_environment: u16,
    pub eax_volume: f32,
    pub eax_decay: f32,
    pub eax_damping: f32,
    pub events: BTreeMap<u32, SfxEvent>,
    /// Байты после последней записи (Java только предупреждает о них).
    pub trailing_bytes: usize,
}

/// Событие категории (20-байтный заголовок + группы).
#[derive(Debug, Clone, PartialEq)]
pub struct SfxEvent {
    pub id: u32,
    pub group_count: u32,
    pub priority: i32,
    pub flags: u16,
    pub groups: Vec<SfxGroup>,
}

impl SfxEvent {
    pub fn has_property_links(&self) -> bool {
        self.flags & event_flag::PROPERTY_LINKS != 0
    }

    pub fn is_deferred(&self) -> bool {
        self.flags & event_flag::DEFERRED != 0
    }

    pub fn is_repeating(&self) -> bool {
        self.flags & event_flag::REPEATING != 0
    }

    pub fn is_segmented(&self) -> bool {
        self.flags & event_flag::SEGMENTED != 0
    }

    /// 1-based группа, как `SoundEvent.getGroup`.
    pub fn group(&self, index1_based: u32) -> Option<&SfxGroup> {
        self.groups.get(index1_based.checked_sub(1)? as usize)
    }
}

/// Выбираемая группа события (42-байтный заголовок + сэмплы и ссылки).
#[derive(Debug, Clone, PartialEq)]
pub struct SfxGroup {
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
    pub samples: Vec<SfxSample>,
    pub links: Vec<SfxLink>,
}

/// Сэмпл группы (16 байт): 1-based клип в архиве и 1-based ссылка на BANK.map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SfxSample {
    pub clip: u32,
    pub cumulative_weight: i32,
    pub duration_ms: i32,
    pub bank_ref: u16,
}

/// Ссылка на другую группу события (8 байт).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SfxLink {
    pub group_index: u16,
    pub property_min: u8,
    pub property_max: u8,
}

impl SfxLink {
    pub fn matches_property(self, property: i32) -> bool {
        property < 0
            || (property >= self.property_min as i32 && property <= self.property_max as i32)
    }
}

#[derive(Debug, Clone, Copy)]
struct EventHeader {
    id: u32,
    group_count: u32,
    priority: i32,
    flags: u16,
}

impl EventHeader {
    fn read(r: &mut ByteReader<'_>) -> Result<Self, SfxError> {
        let id = r.read_u32()?;
        let group_count = r.read_u32()?;
        let _unknown = r.read_u32()?;
        let priority = r.read_i32()?;
        let flags = r.read_u16()?;
        // Не flags: id первого звукового параметра события.
        let _parameter = r.read_u16()?;
        Ok(Self {
            id,
            group_count,
            priority,
            flags,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct GroupHeader {
    sample_count: u32,
    link_count: u32,
    volume_min: u8,
    volume_max: u8,
    pitch_min: i8,
    pitch_max: i8,
    delay_min: u16,
    delay_max: u16,
    property_key1: u8,
    property_flags1: u8,
    property_key2: u8,
    property_flags2: u8,
    cumulative_weight: u16,
    max_distance: f32,
}

impl GroupHeader {
    fn read(r: &mut ByteReader<'_>) -> Result<Self, SfxError> {
        let sample_count = r.read_u32()?;
        let link_count = r.read_u32()?;
        let _unknown1 = r.read_u32()?;
        let volume_min = r.read_u8()?;
        let volume_max = r.read_u8()?;
        let pitch_min = r.read_u8()? as i8;
        let pitch_max = r.read_u8()? as i8;
        let delay_min = r.read_u16()?;
        let delay_max = r.read_u16()?;
        r.skip(2)?;
        let property_key1 = r.read_u8()?;
        r.skip(1)?;
        let property_flags1 = r.read_u8()?;
        r.skip(1)?;
        let property_key2 = r.read_u8()?;
        r.skip(1)?;
        let property_flags2 = r.read_u8()?;
        r.skip(1)?;
        let cumulative_weight = r.read_u16()?;
        r.skip(2)?;
        let max_distance = r.read_f32()?;
        let _unknown2 = r.read_u32()?;
        Ok(Self {
            sample_count,
            link_count,
            volume_min,
            volume_max,
            pitch_min,
            pitch_max,
            delay_min,
            delay_max,
            property_key1,
            property_flags1,
            property_key2,
            property_flags2,
            cumulative_weight,
            max_distance,
        })
    }
}

impl SfxMap {
    /// Разбирает весь `SFX.map`. Хвостовые байты допускаются, как в Java,
    /// но фиксируются в [`SfxMap::trailing_bytes`].
    pub fn parse(data: &[u8]) -> Result<Self, SfxError> {
        if data.len() < HEADER_SIZE {
            return Err(SfxError::TruncatedHeader);
        }
        let mut r = ByteReader::new(data);
        r.set_position(ENTRY_COUNT_OFFSET)?;
        let entry_count = r.read_u32()? as usize;

        let mut map = SfxMap::default();
        for _ in 0..entry_count {
            let event_count = r.read_u32()? as usize;
            let _unknown = r.read_u32()?;
            map.channel_mask = r.read_u8()?;
            r.skip(1)?;
            map.eax_environment = r.read_u16()?;
            map.eax_volume = r.read_f32()?;
            map.eax_decay = r.read_f32()?;
            map.eax_damping = r.read_f32()?;

            let mut headers = Vec::with_capacity(event_count);
            for _ in 0..event_count {
                headers.push(EventHeader::read(&mut r)?);
            }
            for header in headers {
                let event = read_event(&mut r, header)?;
                map.events.entry(event.id).or_insert(event);
            }
        }

        map.trailing_bytes = data.len().saturating_sub(r.position());
        Ok(map)
    }

    /// Число байтов после последней записи (Java только логирует их).
    pub fn trailing(&self) -> usize {
        self.trailing_bytes
    }
}

fn read_event(r: &mut ByteReader<'_>, header: EventHeader) -> Result<SfxEvent, SfxError> {
    let mut headers = Vec::with_capacity(header.group_count as usize);
    for _ in 0..header.group_count {
        headers.push(GroupHeader::read(r)?);
    }

    let mut groups = Vec::with_capacity(headers.len());
    for group_header in &headers {
        let mut samples = Vec::with_capacity(group_header.sample_count as usize);
        for _ in 0..group_header.sample_count {
            samples.push(SfxSample {
                clip: r.read_i32()? as u32,
                cumulative_weight: r.read_i32()?,
                duration_ms: r.read_i32()?,
                bank_ref: r.read_u16()?,
            });
            r.skip(2)?;
        }

        let mut links = Vec::with_capacity(group_header.link_count as usize);
        for _ in 0..group_header.link_count {
            let group_index = r.read_u16()?;
            r.skip(4)?;
            let property_min = r.read_u8()?;
            let property_max = r.read_u8()?;
            links.push(SfxLink {
                group_index,
                property_min,
                property_max,
            });
        }

        groups.push(SfxGroup {
            volume_min: group_header.volume_min,
            volume_max: group_header.volume_max,
            pitch_min: group_header.pitch_min,
            pitch_max: group_header.pitch_max,
            delay_min: group_header.delay_min,
            delay_max: group_header.delay_max,
            property_key1: group_header.property_key1,
            property_flags1: group_header.property_flags1,
            property_key2: group_header.property_key2,
            property_flags2: group_header.property_flags2,
            cumulative_weight: group_header.cumulative_weight,
            max_distance: group_header.max_distance,
            samples,
            links,
        });
    }

    Ok(SfxEvent {
        id: header.id,
        group_count: header.group_count,
        priority: header.priority,
        flags: header.flags,
        groups,
    })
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

    fn put_f32(b: &mut Vec<u8>, v: f32) {
        b.extend_from_slice(&v.to_le_bytes());
    }

    /// Один `SFX.map` с одним событием, одной группой, одним сэмплом и
    /// одной ссылкой.
    fn synthetic_map() -> Vec<u8> {
        let mut b = vec![0u8; ENTRY_COUNT_OFFSET];
        put_u32(&mut b, 1); // entry count
                            // запись: 24 байта
        put_u32(&mut b, 1); // eventCount
        put_u32(&mut b, 0);
        b.push(0x02); // channelMask
        b.push(0);
        put_u16(&mut b, 7); // eaxEnvironment
        put_f32(&mut b, 0.5);
        put_f32(&mut b, 0.25);
        put_f32(&mut b, 0.125);
        // событие: 20 байт
        put_u32(&mut b, 0x1234);
        put_u32(&mut b, 1); // groupCount
        put_u32(&mut b, 0);
        put_u32(&mut b, 5); // priority
        put_u16(&mut b, event_flag::PROPERTY_LINKS | event_flag::REPEATING);
        put_u16(&mut b, 2);
        // группа: 42 байта
        put_u32(&mut b, 1); // sampleCount
        put_u32(&mut b, 1); // linkCount
        put_u32(&mut b, 0);
        b.extend_from_slice(&[50, 100]);
        b.extend_from_slice(&[(-10i8) as u8, 10u8]);
        put_u16(&mut b, 1);
        put_u16(&mut b, 2);
        b.extend_from_slice(&[0, 0]);
        b.extend_from_slice(&[3, 0, 4, 0, 5, 0, 6, 0]);
        put_u16(&mut b, 7);
        b.extend_from_slice(&[0, 0]);
        put_f32(&mut b, 8.0);
        put_u32(&mut b, 0);
        // сэмпл: 16 байт
        put_u32(&mut b, 3); // clip
        put_u32(&mut b, 7); // cumulative weight
        put_u32(&mut b, 1000); // duration
        put_u16(&mut b, 1); // bank ref
        b.extend_from_slice(&[0, 0]);
        // ссылка: 8 байт
        put_u16(&mut b, 1); // group index
        b.extend_from_slice(&[0, 0, 0, 0]);
        b.extend_from_slice(&[0, 100]);
        b
    }

    #[test]
    fn parses_a_synthetic_category() {
        let map = SfxMap::parse(&synthetic_map()).unwrap();
        assert_eq!(map.channel_mask, 0x02);
        assert_eq!(map.eax_environment, 7);
        assert_eq!(map.eax_volume, 0.5);
        assert_eq!(map.eax_decay, 0.25);
        assert_eq!(map.eax_damping, 0.125);
        assert_eq!(map.trailing(), 0);

        let event = map.events.get(&0x1234).unwrap();
        assert_eq!(event.priority, 5);
        assert!(event.has_property_links());
        assert!(event.is_repeating());
        assert!(!event.is_deferred());
        assert_eq!(event.groups.len(), 1);

        let group = &event.groups[0];
        assert_eq!((group.volume_min, group.volume_max), (50, 100));
        assert_eq!((group.pitch_min, group.pitch_max), (-10, 10));
        assert_eq!((group.delay_min, group.delay_max), (1, 2));
        assert_eq!(group.cumulative_weight, 7);
        assert_eq!(group.max_distance, 8.0);
        assert_eq!(group.samples[0].clip, 3);
        assert_eq!(group.samples[0].bank_ref, 1);
        assert_eq!(group.links[0].group_index, 1);
        assert!(group.links[0].matches_property(42));
        assert!(!group.links[0].matches_property(101));
    }

    #[test]
    fn rejects_a_truncated_header() {
        assert!(matches!(
            SfxMap::parse(&[0; 4]),
            Err(SfxError::TruncatedHeader)
        ));
    }
}

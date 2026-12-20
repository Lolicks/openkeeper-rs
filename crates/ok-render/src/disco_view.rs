//! Порт `DiscoViewState`: музыка дискотек Казино. Включается с началом
//! диско и выключается с концом последней; громкость затухает с расстоянием
//! от камеры, а музыка уровня приглушается на громкость самой слышной
//! дискотеки.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use std::collections::BTreeMap;

use ok_assets::kwd::KwdFile;
use ok_audio::{AudioEngine, SoundHandle};
use ok_game::world::{GameEvent, GameEventType};

/// `DISCO_FADE_TILES`: за сколько тайлов музыка дискотеки гаснет.
pub const DISCO_FADE_TILES: i32 = 45;
/// Событие музыки дискотеки Казино (`ROOM_CASINO_DISCO_MUSIC`).
const ROOM_CASINO_DISCO_MUSIC: u32 = 0x316;

/// Тайл события: `Math.round` координат x/z (порт `WorldUtils.vectorToPoint`).
fn event_tile(position: [f32; 3]) -> (i32, i32) {
    let round = |value: f32| (f64::from(value) + 0.5).floor() as i32;
    (round(position[0]), round(position[2]))
}

/// Музыка дискотек по центру Казино (порт `discoMusic`).
pub struct DiscoView {
    /// Центр Казино -> голос музыки.
    music: BTreeMap<(i32, i32), SoundHandle>,
    /// Множитель громкости музыки уровня (`SoundState.setMusicVolumeFactor`).
    music_volume_factor: f32,
}

impl Default for DiscoView {
    fn default() -> Self {
        Self::new()
    }
}

impl DiscoView {
    pub fn new() -> Self {
        Self {
            music: BTreeMap::new(),
            music_volume_factor: 1.0,
        }
    }

    /// `setEnabled` в Java: включено, пока играет хоть одна дискотека.
    pub fn is_active(&self) -> bool {
        !self.music.is_empty()
    }

    /// Множитель громкости музыки уровня: 1 без дискотек, меньше рядом с ними.
    pub fn music_volume_factor(&self) -> f32 {
        self.music_volume_factor
    }

    /// `onDiscoEvent`: `CASINO_DISCO_START` заводит музыку на центре
    /// события, `CASINO_DISCO_END` останавливает её.
    pub fn handle_event(
        &mut self,
        kwd: &KwdFile,
        audio: Option<&AudioEngine>,
        event: &GameEvent,
    ) {
        match event.event_type {
            GameEventType::CasinoDiscoStart => {
                let Some(audio) = audio else { return };
                let Some(position) = event.position else { return };
                let tile = event_tile(position);
                let category = kwd
                    .rooms
                    .as_ref()
                    .and_then(|rooms| rooms.get(&15))
                    .map(|room| room.sound_category.clone())
                    .unwrap_or_default();
                if category.trim().is_empty() {
                    return;
                }
                let handle = audio.play(&category, ROOM_CASINO_DISCO_MUSIC, None);
                if !handle.is_none() {
                    self.music.insert(tile, handle);
                }
            }
            GameEventType::CasinoDiscoEnd => {
                let Some(position) = event.position else { return };
                let tile = event_tile(position);
                if let (Some(audio), Some(handle)) = (audio, self.music.remove(&tile)) {
                    audio.stop(handle);
                }
            }
            _ => {}
        }
    }

    /// `update`: громкость каждой дискотеки по расстоянию от камеры (макс.
    /// из |dx|, |dy|), музыка уровня приглушается на самую громкую.
    pub fn update(&mut self, audio: Option<&AudioEngine>, listener: Option<(i32, i32)>, explored: impl Fn(i32, i32) -> bool) {
        let mut loudest = 0;
        self.music.retain(|&centre, &mut handle| {
            let Some(audio) = audio else { return false };
            if !audio.voice_is_live(handle) {
                return false;
            }
            let mut volume = 0;
            if let Some(listener) = listener {
                if explored(centre.0, centre.1) {
                    let distance = DISCO_FADE_TILES
                        .min((listener.0 - centre.0).abs().max((listener.1 - centre.1).abs()));
                    volume = 100 - 100 * distance / DISCO_FADE_TILES;
                }
            }
            audio.set_voice_volume(handle, volume);
            loudest = loudest.max(volume);
            true
        });
        self.music_volume_factor = 1.0 - loudest as f32 / 100.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Громкость падает линейно до нуля за `DISCO_FADE_TILES` тайлов.
    #[test]
    fn volume_fades_with_distance() {
        let fade = |distance: i32| {
            let distance = DISCO_FADE_TILES.min(distance);
            100 - 100 * distance / DISCO_FADE_TILES
        };
        assert_eq!(fade(0), 100);
        assert_eq!(fade(45), 0);
        assert_eq!(fade(100), 0);
        assert!(fade(20) > fade(30));
    }

    #[test]
    fn empty_disco_is_inactive() {
        let disco = DiscoView::new();
        assert!(!disco.is_active());
        assert_eq!(disco.music_volume_factor(), 1.0);
    }
}

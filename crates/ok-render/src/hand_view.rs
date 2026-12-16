//! Hand-viewport: поднятое существо рисуется у курсора отдельно от мира.
//!
//! Порт `KeeperHandState` (353-369) и `InHandLoaderCreatureModelContainer`:
//! для каждого `InHand`-существа создаётся `CreatureViewControl` сразу с
//! `Creature.AnimationType.IN_HAND`. `KeeperHandState.updateHand` ставит
//! модель в `queueNode` с масштабом 500 и поворотом `-QUARTER_PI` вокруг
//! `(-1, 1, 0)`, а `setPosition(x, y)` переносит её к курсору.
//!
//! `CreatureViewSystem` поднятое существо не видит: `GameWorldController
//! .putToKeeperHand` снимает у него `Position` (и `CreatureAi`). Поэтому
//! мировая сцена не должна рисовать существо с флагом `hand_carried`;
//! вместо неё интегратор строит [`HandViewModel`].

use std::f32::consts::FRAC_PI_4;

use ok_assets::kwd::art::ArtResource;
use ok_assets::kwd::KwdFile;
use ok_game::world::WorldCreatureId;
use ok_game::World;

use crate::creature_view;

/// `KeeperHandState.CURSOR_ITEM_SIZE`: размер иконки предмета в руке.
pub const CURSOR_ITEM_SIZE: f32 = 32.0;
/// `KeeperHandState.CURSOR_ITEMS_INLINE`: иконок в строке.
pub const CURSOR_ITEMS_INLINE: usize = 4;
/// `KeeperHandState.CURSOR_ITEMS_LINES`: строк очереди.
pub const CURSOR_ITEMS_LINES: usize = 2;
/// `KeeperHandState.HAND_CAMERA_DISTANCE`: параллельная камера руки.
pub const HAND_CAMERA_DISTANCE: f32 = 10_000.0;
/// `KeeperHandState.HAND_CAMERA_FAR_PLANE`.
pub const HAND_CAMERA_FAR_PLANE: f32 = HAND_CAMERA_DISTANCE * 2.0;
/// `KeeperHandState`: `queueNode.setLocalScale(500)`.
pub const HAND_MODEL_SCALE: f32 = 500.0;
/// `KeeperHandState`: ось `queueNode.setLocalRotation`.
pub const HAND_MODEL_ROTATION_AXIS: [f32; 3] = [-1.0, 1.0, 0.0];
/// `KeeperHandState`: угол `queueNode.setLocalRotation`
/// (`-FastMath.QUARTER_PI`).
pub const HAND_MODEL_ROTATION_ANGLE: f32 = -FRAC_PI_4;

/// Одна модель hand-viewport для существа в руке.
///
/// Поля повторяют данные, которые `KeeperHandState` передаёт сцене:
/// анимация `IN_HAND` из KWD, позиция у курсора, масштаб и поворот.
#[derive(Debug, Clone, PartialEq)]
pub struct HandViewModel {
    /// Существо мира, если модель собрана через [`HandViewModel::from_world`].
    pub creature: Option<WorldCreatureId>,
    /// `getInHandMesh()`: `Creature.getAnimation(IN_HAND)`.
    pub model: ArtResource,
    /// Тип анимации, выбранный существующим [`creature_view`]
    /// (`Creature.AnimationType.IN_HAND`).
    pub animation: u8,
    /// `CreatureViewControl.isStopAnimation`: `IN_HAND` повторяется.
    pub repeat: bool,
    /// `KeeperHandState.setPosition`: позиция курсора в экранных пикселях
    /// (как `MouseEvent.getX/getY` в `PlayerInteractionState:720`).
    pub cursor: [f32; 2],
    /// `queueNode.setLocalScale(500)`.
    pub scale: f32,
    /// `queueNode` rotation `(-1, 1, 0)` на `-QUARTER_PI`, кватернион
    /// `(x, y, z, w)`.
    pub rotation: [f32; 4],
    /// `InHand.index`: 0 — верхний предмет очереди (следующий на сброс).
    pub index: i32,
    /// `InHand.playerId`: чей hand-viewport строит модель.
    pub player_id: u8,
}

impl HandViewModel {
    /// Модель руки для поднятого объекта — `KeeperHandState.java:216-229`:
    /// `InHand.type == OBJECT` создаёт `ObjectViewControl`, и `updateHand`
    /// переключает модель на выделенный in-hand меш (`ObjectViewControl
    /// .getInHandMesh` → `GameObject.getInHandMeshResource`).
    ///
    /// `None`, если in-hand меша нет: Java тогда не создаёт `itemNode` и
    /// предмет видно только иконкой очереди (`getInHandMesh() == null`).
    pub fn from_object(
        kwd: &KwdFile,
        object_id: u8,
        cursor: [f32; 2],
        player_id: u8,
        index: i32,
    ) -> Option<Self> {
        let model = kwd
            .objects
            .as_ref()?
            .get(&object_id)?
            .in_hand_mesh_resource
            .clone()?;
        Some(Self {
            creature: None,
            model,
            // `AnimationLoader.playAnimation(itemNode, getInHandMesh())`:
            // меш объекта сам является анимацией; флаг повтора — тот же
            // `isStopAnimation` контракт, что у существ (`IN_HAND`).
            animation: creature_view::hand_view_animation(),
            repeat: creature_view::hand_view_repeats(),
            cursor,
            scale: HAND_MODEL_SCALE,
            rotation: hand_model_rotation(),
            index,
            player_id,
        })
    }

    /// Модель руки по `creature_id`.
    ///
    /// `None`, если у существа нет `animation_type::IN_HAND`: Java в этом
    /// случае тоже не создаёт `itemNode` (`getInHandMesh() == null`).
    pub fn from_creature(
        kwd: &KwdFile,
        creature_id: i16,
        cursor: [f32; 2],
        player_id: u8,
        index: i32,
    ) -> Option<Self> {
        // Выбор анимации — через существующий `creature_view`, а не
        // отдельная копия правил `InHandLoader`.
        let animation = creature_view::hand_view_animation();
        let model = kwd
            .creatures
            .as_ref()?
            .get(&creature_id)?
            .animation(animation)?
            .clone();
        Some(Self {
            creature: None,
            model,
            animation,
            repeat: creature_view::hand_view_repeats(),
            cursor,
            scale: HAND_MODEL_SCALE,
            rotation: hand_model_rotation(),
            index,
            player_id,
        })
    }

    /// Модель руки для существа мира. `None`, если существо не в руке:
    /// `InHandLoader` подписан только на `InHand`-сущности.
    pub fn from_world(
        world: &World,
        kwd: &KwdFile,
        id: WorldCreatureId,
        cursor: [f32; 2],
        player_id: u8,
        index: i32,
    ) -> Option<Self> {
        let creature = world.creature(id)?;
        if !creature.hand_carried() {
            return None;
        }
        Self::from_creature(kwd, creature.creature_id, cursor, player_id, index).map(
            |mut model| {
                model.creature = Some(id);
                model
            },
        )
    }
}

/// Поворот `queueNode` из `KeeperHandState` в кватернион `(x, y, z, w)`.
///
/// Java: `rotation.fromAngleAxis(-QUARTER_PI, new Vector3f(-1, 1, 0))`.
pub fn hand_model_rotation() -> [f32; 4] {
    let axis = HAND_MODEL_ROTATION_AXIS;
    let length = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let half = HAND_MODEL_ROTATION_ANGLE * 0.5;
    let (sin, cos) = half.sin_cos();
    let k = sin / length;
    [axis[0] * k, axis[1] * k, axis[2] * k, cos]
}

/// Порт `CreatureViewSystem`: поднятое существо скрыто из мира.
///
/// Java `GameWorldController.putToKeeperHand` снимает `Position`, поэтому
/// мировая сцена его не рисует. В Rust сущность остаётся с флагом
/// `WorldCreature::hand_carried`; интегратор проверяет его перед мировой
/// отрисовкой и строит [`HandViewModel`] вместо неё.
#[allow(unused_imports)] // API для интегратора появится в `scene`.
pub(crate) use crate::creature_view::hidden_in_world;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use ok_assets::kwd::art::ArtResourceData;
    use ok_assets::kwd::creatures::{animation_type, Creature};

    use super::*;

    fn art_resource(name: &str) -> ArtResource {
        ArtResource {
            name: name.into(),
            flags: 0,
            type_raw: 6,
            r#type: Some(ok_assets::kwd::art::ArtResourceType::AnimatingMesh),
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::AnimatingMesh {
                frames: 10,
                fps: 30,
                start_dist: 0,
                end_dist: 0,
            },
        }
    }

    fn kwd_with_in_hand(model: Option<ArtResource>) -> KwdFile {
        let mut animations: HashMap<u8, Option<ArtResource>> = HashMap::new();
        if let Some(model) = model {
            animations.insert(animation_type::IN_HAND, Some(model));
        }
        let creature = Creature {
            creature_id: 7,
            animations,
            ..Creature::default()
        };
        KwdFile {
            creatures: Some([(7, creature)].into_iter().collect()),
            ..KwdFile::default()
        }
    }

    #[test]
    fn creature_model_uses_in_hand_animation_and_keeper_hand_transform() {
        let kwd = kwd_with_in_hand(Some(art_resource("Warrior-Hand")));
        let model = HandViewModel::from_creature(&kwd, 7, [320.0, 240.0], 1, 0)
            .expect("IN_HAND model");

        assert_eq!(model.model.name, "Warrior-Hand");
        assert_eq!(model.animation, animation_type::IN_HAND);
        assert_eq!(model.animation, creature_view::hand_view_animation());
        // `CreatureViewControl.isStopAnimation`: IN_HAND не останавливается.
        assert!(model.repeat);
        assert_eq!(model.cursor, [320.0, 240.0]);
        assert_eq!(model.scale, HAND_MODEL_SCALE);
        assert_eq!(model.rotation, hand_model_rotation());
        assert_eq!(model.index, 0);
        assert_eq!(model.player_id, 1);
        // `from_creature` не привязан к существу мира.
        assert_eq!(model.creature, None);
    }

    #[test]
    fn creature_without_in_hand_animation_has_no_hand_model() {
        let kwd = kwd_with_in_hand(None);
        assert!(HandViewModel::from_creature(&kwd, 7, [0.0, 0.0], 1, 0).is_none());
        // Нет и самого существа в KWD.
        assert!(HandViewModel::from_creature(&kwd, 99, [0.0, 0.0], 1, 0).is_none());
    }

    #[test]
    fn object_model_uses_in_hand_mesh_and_keeper_hand_transform() {
        // R4-11 `KeeperHandState.updateHand` (Java 216-229): поднятый объект
        // показывается моделью `GameObject.getInHandMeshResource()`.
        let object = ok_assets::kwd::catalog::GameObject {
            in_hand_mesh_resource: Some(art_resource("Crate-Hand")),
            ..Default::default()
        };
        let kwd = KwdFile {
            objects: Some([(5u8, object)].into_iter().collect()),
            ..KwdFile::default()
        };
        let model = HandViewModel::from_object(&kwd, 5, [320.0, 240.0], 1, 0)
            .expect("in-hand mesh");

        assert_eq!(model.model.name, "Crate-Hand");
        assert_eq!(model.animation, creature_view::hand_view_animation());
        assert!(model.repeat);
        assert_eq!(model.cursor, [320.0, 240.0]);
        assert_eq!(model.scale, HAND_MODEL_SCALE);
        assert_eq!(model.rotation, hand_model_rotation());
        assert_eq!(model.index, 0);
        assert_eq!(model.player_id, 1);
        assert_eq!(model.creature, None);
    }

    #[test]
    fn object_without_in_hand_mesh_has_no_hand_model() {
        // `getInHandMesh() == null`: в руке только иконки очереди.
        let kwd = KwdFile {
            objects: Some([(5u8, ok_assets::kwd::catalog::GameObject::default())]
                .into_iter()
                .collect()),
            ..KwdFile::default()
        };
        assert!(HandViewModel::from_object(&kwd, 5, [0.0, 0.0], 1, 0).is_none());
        // Нет и самого объекта в KWD.
        assert!(HandViewModel::from_object(&kwd, 99, [0.0, 0.0], 1, 0).is_none());
    }

    #[test]
    fn hand_rotation_is_minus_quarter_pi_about_keeper_hand_axis() {
        let q = hand_model_rotation();
        let length = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
        assert!((length - 1.0).abs() < 1e-6);

        // -45° вокруг (-1, 1, 0): q = (sin(π/8)/√2, -sin(π/8)/√2, 0, cos(π/8)).
        let half = HAND_MODEL_ROTATION_ANGLE * 0.5;
        let norm = 2f32.sqrt();
        let sin_half = half.sin();
        let expected = [
            -sin_half / norm,
            sin_half / norm,
            0.0,
            half.cos(),
        ];
        for (actual, expected) in q.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
        }
    }

    #[test]
    fn camera_constants_match_keeper_hand_state() {
        assert_eq!(HAND_CAMERA_DISTANCE, 10_000.0);
        assert_eq!(HAND_CAMERA_FAR_PLANE, 20_000.0);
        assert_eq!(CURSOR_ITEM_SIZE, 32.0);
        assert_eq!(CURSOR_ITEMS_INLINE, 4);
        assert_eq!(CURSOR_ITEMS_LINES, 2);
    }
}

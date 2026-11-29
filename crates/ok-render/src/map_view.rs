//! Первая визуализация мира OpenKeeper-rs: карта тайлов цветами terrain и
//! владельцев, ортографическая камера сверху с панорамированием.
//!
//! Порт (этап 1) `toniarts.openkeeper.view.map.MapViewController` —
//! полноценная геометрия из KMF добавляется следующим этапом.

use std::sync::Arc;

use bevy::pbr::StandardMaterial;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;

/// Ресурс: загруженный уровень.
#[derive(Resource)]
pub struct OkMap {
    pub kwd: Arc<KwdFile>,
}

/// Ресурс: скорость панорамирования камеры.
#[derive(Resource)]
pub struct CameraPan {
    pub speed: f32,
}

/// Ресурс: авто-скриншот для автономной проверки (путь + задержка, сек).
#[derive(Resource)]
pub struct AutoShot {
    pub path: String,
    pub delay: f32,
    pub exit_after: f32,
    taken: bool,
}

/// Цвета игроков (приближение; точная палитра DK2 — отдельным этапом).
fn player_color(player_id: u8) -> [f32; 3] {
    match player_id {
        0 => [1.0, 1.0, 1.0],   // Hero/Good
        1 => [0.15, 0.35, 0.9], // Keeper 1 — синий
        2 => [0.9, 0.2, 0.15],  // Keeper 2 — красный
        3 => [0.2, 0.85, 0.25], // Keeper 3 — зелёный
        4 => [0.95, 0.9, 0.2],  // Keeper 4 — жёлтый
        _ => [0.6, 0.6, 0.6],   // Нейтральный
    }
}

/// Базовый цвет terrain из данных (terrain_light).
fn terrain_color(terrain: &ok_assets::kwd::terrain::Terrain) -> [f32; 3] {
    let l = &terrain.terrain_light;
    let max = (l.red.max(l.green).max(l.blue)).max(1) as f32;
    [
        (l.red as f32 / max * 0.8 + 0.15).min(1.0),
        (l.green as f32 / max * 0.8 + 0.15).min(1.0),
        (l.blue as f32 / max * 0.8 + 0.15).min(1.0),
    ]
}

/// Один mesh с вершинными цветами.
fn make_mesh(positions: Vec<[f32; 3]>, colors: Vec<[f32; 4]>, indices: Vec<u32>) -> Option<Mesh> {
    if positions.is_empty() {
        return None;
    }
    let vertex_count = colors.len();
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; vertex_count]);
    mesh.insert_indices(Indices::U32(indices));
    Some(mesh)
}

/// Построение mesh: полы + стены карты одним мешем с вершинными цветами.
pub fn build_map_meshes(kwd: &KwdFile) -> Option<(Mesh, Option<Mesh>)> {
    let map = kwd.map.as_ref()?;
    let terrain = kwd.terrain_tiles.as_ref()?;
    let width = map.width as f32;
    let height = map.height as f32;

    let mut floor_pos = Vec::new();
    let mut floor_col = Vec::new();
    let mut floor_idx = Vec::new();
    let mut wall_pos = Vec::new();
    let mut wall_col = Vec::new();
    let mut wall_idx = Vec::new();

    for idx in 0..map.tiles.len() {
        let tile = &map.tiles[idx];
        let Some(t) = terrain.get(&tile.terrain_id) else {
            continue;
        };
        let x = (idx % map.width as usize) as f32;
        let y = (idx / map.width as usize) as f32;

        let cx = x - width / 2.0 + 0.5;
        let cz = y - height / 2.0 + 0.5;

        let is_solid = t.has_flag(terrain_flag::SOLID);
        let is_room = t.has_flag(terrain_flag::ROOM);
        let base = terrain_color(t);
        let owner = player_color(tile.player_id);
        let water = t.has_flag(terrain_flag::WATER);
        let lava = t.has_flag(terrain_flag::LAVA);

        // Цвет: base с оттенком владельца на ownable поверхностях
        let (r, g, b) = if is_room || (!is_solid && tile.player_id > 0) {
            (
                (base[0] * owner[0].mul_add(0.6, 0.4)).min(1.0),
                (base[1] * owner[1].mul_add(0.6, 0.4)).min(1.0),
                (base[2] * owner[2].mul_add(0.6, 0.4)).min(1.0),
            )
        } else {
            (base[0], base[1], base[2])
        };

        let positions: &mut Vec<[f32; 3]> = if is_solid { &mut wall_pos } else { &mut floor_pos };
        let colors: &mut Vec<[f32; 4]> = if is_solid { &mut wall_col } else { &mut floor_col };
        let indices: &mut Vec<u32> = if is_solid { &mut wall_idx } else { &mut floor_idx };

        let v = positions.len() as u32;
        let y0 = if is_solid {
            0.35 // стены чуть выше для псевдо-3D сверху
        } else if water || lava {
            -0.05
        } else {
            0.0
        };

        positions.extend([
            [cx - 0.5, y0, cz - 0.5],
            [cx + 0.5, y0, cz - 0.5],
            [cx + 0.5, y0, cz + 0.5],
            [cx - 0.5, y0, cz + 0.5],
        ]);
        let color = [r, g, b, 1.0];
        colors.extend([color, color, color, color]);
        indices.extend([v, v + 2, v + 1, v, v + 3, v + 2]);
    }

    let floor = make_mesh(floor_pos, floor_col, floor_idx)?;
    let wall = make_mesh(wall_pos, wall_col, wall_idx);
    Some((floor, wall))
}

/// Система: спавн мира карты и камеры.
pub fn setup_map(
    map: Res<OkMap>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut commands: Commands,
) {
    let Some((floor_mesh, wall_mesh)) = build_map_meshes(&map.kwd) else {
        warn!("Карта пуста — нечего рендерить");
        return;
    };

    let unlit = || StandardMaterial {
        base_color: Color::WHITE,
        unlit: true,
        ..default()
    };

    commands.spawn((
        Mesh3d(meshes.add(floor_mesh)),
        MeshMaterial3d(materials.add(unlit())),
    ));
    if let Some(wall_mesh) = wall_mesh {
        commands.spawn((
            Mesh3d(meshes.add(wall_mesh)),
            MeshMaterial3d(materials.add(unlit())),
        ));
    }

    // Камера уровня: ортографическая, сверху (порт PlayerCamera, этап 1)
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 60.0, 0.0).looking_at(Vec3::ZERO, Vec3::Y),
        Projection::from(OrthographicProjection {
            scale: 40.0,
            near: 0.1,
            far: 300.0,
            ..OrthographicProjection::default_3d()
        }),
    ));

    info!("Мир карты заспавнен");
}

/// Система: панорамирование камеры (WASD/стрелки, PgUp/PgDn — зум).
pub fn camera_pan(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut query: Query<(&mut Transform, &mut Projection), With<Camera>>,
    pan: Res<CameraPan>,
) {
    let Ok((mut transform, mut projection)) = query.single_mut() else {
        return;
    };

    let mut dir = Vec2::ZERO;
    if keys.pressed(KeyCode::KeyW) || keys.pressed(KeyCode::ArrowUp) {
        dir.y -= 1.0;
    }
    if keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown) {
        dir.y += 1.0;
    }
    if keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft) {
        dir.x -= 1.0;
    }
    if keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight) {
        dir.x += 1.0;
    }
    if dir != Vec2::ZERO {
        transform.translation.x += dir.x * pan.speed * time.delta_secs();
        transform.translation.z += dir.y * pan.speed * time.delta_secs();
    }

    if let Projection::Orthographic(ortho) = projection.as_mut() {
        if keys.pressed(KeyCode::PageUp) {
            ortho.scale = (ortho.scale * 0.95).max(4.0);
        }
        if keys.pressed(KeyCode::PageDown) {
            ortho.scale = (ortho.scale * 1.05).min(200.0);
        }
    }
}

/// Система: авто-скриншот и выход (автономная проверка рендера).
pub fn auto_shot(
    time: Res<Time>,
    mut shot: ResMut<AutoShot>,
    mut commands: Commands,
) {
    let t = time.elapsed_secs();
    if !shot.taken && t >= shot.delay {
        shot.taken = true;
        info!("Автоскриншот -> {}", shot.path);
        commands
            .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
            .observe(
                bevy::render::view::screenshot::save_to_disk(shot.path.clone()),
            );
    }
    if shot.taken && t >= shot.delay + shot.exit_after {
        info!("Выход после скриншота");
        std::process::exit(0);
    }
}

/// Система: ESC — выход.
pub fn exit_on_escape(keys: Res<ButtonInput<KeyCode>>) {
    if keys.just_pressed(KeyCode::Escape) {
        std::process::exit(0);
    }
}

/// Плагин мира OpenKeeper.
pub struct OkWorldPlugin {
    pub kwd: Arc<KwdFile>,
    /// Путь к скриншоту (None — окно живёт до ESC).
    pub shot: Option<(String, f32)>,
}

impl Plugin for OkWorldPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(OkMap {
            kwd: self.kwd.clone(),
        })
        .insert_resource(CameraPan { speed: 12.0 })
        .add_systems(Startup, setup_map)
        .add_systems(Update, (camera_pan, exit_on_escape));

        if let Some((path, delay)) = &self.shot {
            app.insert_resource(AutoShot {
                path: path.clone(),
                delay: *delay,
                exit_after: 1.5,
                taken: false,
            })
            .add_systems(Update, auto_shot);
        }
    }
}

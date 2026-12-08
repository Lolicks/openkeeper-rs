//! Тесты на реальной разметке GameHUD.xml и MyControls.xml.

use ok_ui::{ControlDefinition, DrawCommand, DrawKind, Screen, UiDocument};

const GAME_HUD: &str =
    include_str!("../../../vendor/OpenKeeper/assets/Interface/GameHUD.xml");
const MY_CONTROLS: &str =
    include_str!("../../../vendor/OpenKeeper/assets/Interface/MyControls.xml");

fn hud_document() -> UiDocument {
    UiDocument::parse(GAME_HUD).expect("GameHUD.xml должен разбираться")
}

fn images<'a>(commands: &'a [DrawCommand], needle: &str) -> Vec<&'a DrawCommand> {
    commands
        .iter()
        .filter(|c| match &c.kind {
            DrawKind::Image { texture, .. } => texture.contains(needle),
            _ => false,
        })
        .collect()
}

#[test]
fn parses_game_hud_screens() {
    let doc = hud_document();
    for id in ["hud", "cinematic", "possession"] {
        assert!(doc.screen(id).is_some(), "нет экрана {id}");
    }
    assert_eq!(doc.screens.len(), 3, "экранов {}", doc.screens.len());
}

#[test]
fn layout_1024x768_does_not_panic_and_stays_on_screen() {
    let doc = hud_document();
    for id in ["hud", "cinematic", "possession"] {
        let screen = doc.screen(id).unwrap();
        let commands = screen.layout(1024.0, 768.0);
        assert!(!commands.is_empty(), "экран {id}: нет команд");
        for command in &commands {
            let r = command.rect;
            assert!(r[0] >= -0.01 && r[1] >= -0.01, "{id}: отрицательное начало {r:?}");
            assert!(
                r[0] + r[2] <= 1024.01 && r[1] + r[3] <= 768.01,
                "{id}: прямоугольник вне экрана {r:?}"
            );
        }
    }
}

#[test]
fn repeat_image_mode_gives_several_commands() {
    let doc = hud_document();
    let screen = doc.screen("hud").unwrap();
    let commands = screen.layout(1024.0, 768.0);
    let tiles = images(&commands, "Bar-00.png");
    assert!(tiles.len() > 1, "repeat дал {} команд", tiles.len());
    for tile in &tiles {
        assert!(tile.rect[2] > 0.0 && tile.rect[3] > 0.0);
        match &tile.kind {
            DrawKind::Image { uv, .. } => {
                assert_eq!(uv[0], 0.0);
                assert_eq!(uv[1], 0.0);
                assert!(uv[2] > 0.0 && uv[2] <= 1.0, "uv {uv:?}");
                assert!(uv[3] > 0.0 && uv[3] <= 1.0, "uv {uv:?}");
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn nine_slice_image_mode_gives_several_commands() {
    let doc = UiDocument::parse(MY_CONTROLS).expect("MyControls.xml должен разбираться");
    let def: &ControlDefinition = doc.control("nifty-default-hint").expect("нет nifty-default-hint");
    let screen = Screen::new("hint", def.root.clone());
    let commands = screen.layout(200.0, 100.0);
    let parts = images(&commands, "text_box-00.png");
    assert!(parts.len() > 1, "9-slice дал {} команд", parts.len());
    // Угловые куски имеют разные uv.
    let uvs: Vec<[f32; 4]> = parts
        .iter()
        .filter_map(|c| match &c.kind {
            DrawKind::Image { uv, .. } => Some(*uv),
            _ => None,
        })
        .collect();
    assert!(uvs.iter().any(|uv| *uv != uvs[0]), "uv кусков совпадают: {uvs:?}");
}

#[test]
fn absolute_coordinates_and_visibility() {
    let mut doc = hud_document();
    let screen = doc.screen_mut("hud").unwrap();
    screen.layout(1024.0, 768.0);
    assert!(screen.rect("messageBox").is_none(), "скрытый messageBox попал в раскладку");
    let middle = screen.rect("middle").expect("нет middle");
    screen.set_visible("messageBox", true);
    screen.layout(1024.0, 768.0);
    let message_box = screen.rect("messageBox").expect("messageBox не раскрылся");
    let expected_x = middle[0] + middle[2] * 0.45;
    let expected_y = middle[1] + middle[3] * 0.5;
    assert!((message_box[0] - expected_x).abs() < 1.0, "x {}", message_box[0]);
    assert!((message_box[1] - expected_y).abs() < 1.0, "y {}", message_box[1]);
    assert!((message_box[2] - 450.0).abs() < 0.5, "ширина {}", message_box[2]);
    assert!((message_box[3] - 250.0).abs() < 0.5, "высота {}", message_box[3]);
}

#[test]
fn absolute_inside_children_fill_parent() {
    let doc = hud_document();
    let screen = doc.screen("hud").unwrap();
    screen.layout(1024.0, 768.0);
    let viewport = screen.rect("tab-creature-viewport").expect("нет viewport");
    let visible = screen.rect("tab-creature-visible").expect("нет visible");
    for i in 0..4 {
        assert!(
            (viewport[i] - visible[i]).abs() < 0.5,
            "поле {i}: {} против {}",
            viewport[i],
            visible[i]
        );
    }
}

#[test]
fn panel_background_is_drawn_before_children() {
    let doc = hud_document();
    let screen = doc.screen("hud").unwrap();
    let commands = screen.layout(1024.0, 768.0);
    let bar = commands
        .iter()
        .position(|c| images(std::slice::from_ref(c), "Bar-00.png").len() == 1)
        .expect("нет фона Bar-00");
    let heart = commands
        .iter()
        .position(|c| images(std::slice::from_ref(c), "heart-bg.png").len() == 1)
        .expect("нет heart-bg");
    assert!(bar < heart, "фон панели нарисован после детей: {bar} >= {heart}");
}

#[test]
fn hiding_panel_hides_children() {
    let mut doc = hud_document();
    let screen = doc.screen_mut("hud").unwrap();
    screen.layout(1024.0, 768.0);
    assert!(screen.rect("minimapImage").is_some(), "миникарта не разложена");
    screen.set_visible("bottomPanel", false);
    screen.layout(1024.0, 768.0);
    assert!(screen.rect("minimapImage").is_none(), "скрытая миникарта осталась");
    screen.set_visible("bottomPanel", true);
    screen.layout(1024.0, 768.0);
    assert!(screen.rect("minimapImage").is_some(), "миникарта не вернулась");
}

#[test]
fn set_image_replaces_texture_and_uv() {
    let mut doc = hud_document();
    let screen = doc.screen_mut("hud").unwrap();
    screen.set_image("payDay", "Textures/custom.png", [0.1, 0.2, 0.3, 0.4]);
    let commands = screen.layout(1024.0, 768.0);
    let replaced = images(&commands, "custom.png");
    assert_eq!(replaced.len(), 1, "замен не найдено");
    match &replaced[0].kind {
        DrawKind::Image { uv, .. } => assert_eq!(*uv, [0.1, 0.2, 0.3, 0.4]),
        _ => unreachable!(),
    }
}

#[test]
fn text_uses_ingame_font_from_style() {
    let doc = hud_document();
    let screen = doc.screen("cinematic").unwrap();
    let commands = screen.layout(1024.0, 768.0);
    let fonts: Vec<(String, u32)> = commands
        .iter()
        .filter_map(|c| match &c.kind {
            DrawKind::Text { font, size, .. } => Some((font.clone(), *size)),
            _ => None,
        })
        .collect();
    assert!(
        fonts.iter().any(|(f, s)| f.contains("Ingame18") && *s == 18),
        "нет шрифта Ingame18: {fonts:?}"
    );
}

#[test]
fn my_controls_definitions_are_parsed() {
    let doc = UiDocument::parse(MY_CONTROLS).expect("MyControls.xml должен разбираться");
    for name in [
        "guiIcon",
        "messageBox",
        "tabScroll",
        "reaperTalisman",
        "fight",
        "flowLayout",
        "table",
    ] {
        assert!(doc.control(name).is_some(), "нет контрола {name}");
    }
    let gui = doc.control("guiIcon").unwrap();
    assert!(gui.root.attrs.contains_key("filename") || !gui.root.children.is_empty());
}

#[test]
fn control_params_are_substituted() {
    let doc = UiDocument::parse(MY_CONTROLS).expect("MyControls.xml должен разбираться");
    let def = doc.control("guiIcon").expect("нет guiIcon");
    let mut params = std::collections::HashMap::new();
    params.insert("image".to_owned(), "Textures/icon.png".to_owned());
    params.insert("id".to_owned(), "myIcon".to_owned());
    let node = def.instantiate(&params);
    assert_eq!(node.attrs.get("filename").map(String::as_str), Some("Textures/icon.png"));
    assert_eq!(node.attrs.get("id").map(String::as_str), Some("myIcon"));
}

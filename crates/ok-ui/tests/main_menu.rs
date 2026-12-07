//! Тесты парсера и раскладки на реальной разметке MainMenu.xml.

use ok_ui::{DrawCommand, DrawKind, UiDocument};

const MAIN_MENU: &str =
    include_str!("../../../vendor/OpenKeeper/assets/Interface/MainMenu.xml");

fn start_document() -> UiDocument {
    UiDocument::parse(MAIN_MENU).expect("MainMenu.xml должен разбираться")
}

fn find_image<'a>(commands: &'a [DrawCommand], needle: &str) -> &'a [f32; 4] {
    commands
        .iter()
        .find_map(|command| match &command.kind {
            DrawKind::Image { texture, .. } if texture.contains(needle) => Some(&command.rect),
            _ => None,
        })
        .unwrap_or_else(|| panic!("в командах нет картинки {needle}"))
}

fn texts(commands: &[DrawCommand]) -> Vec<(&str, [f32; 4])> {
    commands
        .iter()
        .filter_map(|command| match &command.kind {
            DrawKind::Text { text, .. } => Some((text.as_str(), command.rect)),
            _ => None,
        })
        .collect()
}

#[test]
fn parses_all_screens() {
    let doc = start_document();
    assert!(
        doc.screens.len() >= 15,
        "ожидалось не меньше 15 экранов, найдено {}",
        doc.screens.len()
    );
    for id in [
        "start",
        "singlePlayer",
        "quitGame",
        "optionsMain",
        "extras",
        "credits",
        "skirmishLobby",
    ] {
        assert!(doc.screen(id).is_some(), "нет экрана {id}");
    }
}

#[test]
fn logo_is_sized_and_placed_in_first_panel() {
    let doc = start_document();
    let screen = doc.screen("start").unwrap();
    let commands = screen.layout(800.0, 600.0);
    let logo = find_image(&commands, "Logo.png");

    assert!((logo[2] - 327.0).abs() < 0.5, "ширина лого {}", logo[2]);
    assert!((logo[3] - 123.0).abs() < 0.5, "высота лого {}", logo[3]);

    let centered_x = (800.0 - 327.0) / 2.0;
    assert!(
        (logo[0] - centered_x).abs() < 1.0,
        "лого не по центру: x {} вместо {}",
        logo[0],
        centered_x
    );
    // Первая панель — 20% высоты экрана, то есть 120 px.
    assert!(logo[1] >= 0.0 && logo[1] < 120.0, "лого вне первой панели");
    assert!(logo[1] + logo[3] <= 600.0, "лого ниже экрана");
}

#[test]
fn every_rect_stays_on_screen() {
    let doc = start_document();
    let screen = doc.screen("start").unwrap();
    for command in screen.layout(800.0, 600.0) {
        let r = command.rect;
        assert!(r[0] >= -0.01 && r[1] >= -0.01, "отрицательное начало {r:?}");
        assert!(
            r[0] + r[2] <= 800.01 && r[1] + r[3] <= 600.01,
            "прямоугольник выходит за экран {r:?}"
        );
    }
}

#[test]
fn menu_items_are_vertically_centered() {
    let doc = start_document();
    let screen = doc.screen("start").unwrap();
    let commands = screen.layout(800.0, 600.0);
    // menuText -> шрифт Frontend28, высота строки 28 px.
    let menu: Vec<_> = texts(&commands)
        .into_iter()
        .filter(|(_, rect)| (rect[3] - 28.0).abs() < 0.5)
        .collect();
    assert!(menu.len() >= 5, "пунктов меню {}", menu.len());

    let top = menu.iter().map(|(_, r)| r[1]).fold(f32::INFINITY, f32::min);
    let bottom = menu
        .iter()
        .map(|(_, r)| r[1] + r[3])
        .fold(f32::NEG_INFINITY, f32::max);
    let center = (top + bottom) / 2.0;
    // Меню занимает область под заголовком (120 px), его центр — около 360 px.
    assert!((center - 360.0).abs() < 40.0, "центр меню {center}");
}

#[test]
fn hit_menu_item_returns_its_action() {
    let doc = start_document();
    let screen = doc.screen("start").unwrap();
    let commands = screen.layout(800.0, 600.0);
    let menu: Vec<_> = texts(&commands)
        .into_iter()
        .filter(|(_, rect)| (rect[3] - 28.0).abs() < 0.5)
        .collect();
    let rect = menu[0].1;
    let action = screen.hit(rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    assert_eq!(action.as_deref(), Some("goToScreen(singlePlayer)"));
}

#[test]
fn set_text_replaces_substitution() {
    let mut doc = start_document();
    let screen = doc.screen_mut("start").unwrap();
    screen.set_text("menu.71", "Single Player");
    assert_eq!(screen.text("menu.71"), Some("Single Player"));

    let commands = screen.layout(800.0, 600.0);
    let drawn: Vec<&str> = commands
        .iter()
        .filter_map(|command| match &command.kind {
            DrawKind::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let joined = drawn.join("|");
    assert!(joined.contains("Single Player"), "нет подстановки: {joined}");
    assert!(!joined.contains("${menu.71}"), "подстановка не заменена: {joined}");
}

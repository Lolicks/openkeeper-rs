//! Модель интерфейса: документ, экраны, узлы и команды отрисовки.

use std::cell::RefCell;
use std::collections::HashMap;
use std::error::Error;
use std::fmt;

use crate::xml;

/// Горизонтальное выравнивание.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Вертикальное выравнивание.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

/// Чем закрашивается прямоугольник команды отрисовки.
#[derive(Debug, Clone, PartialEq)]
pub enum DrawKind {
    /// Сплошная заливка цветом (0xAARRGGBB).
    Solid { color: u32 },
    /// Изображение с текстурой и УФ-координатами (u0, v0, u1, v1).
    Image {
        texture: String,
        uv: [f32; 4],
        color: u32,
    },
    /// Fraction of a rectangular image/solid revealed clockwise from 12 o'clock
    /// (Java ProgressIndicator.frag). Unlike a circular mask this includes corners.
    ProgressSector { fraction: f32, texture: Option<String>, color: u32 },
    /// Текст с шрифтом и выравниванием внутри прямоугольника.
    Text {
        text: String,
        font: String,
        size: u32,
        color: u32,
        halign: HAlign,
        valign: VAlign,
    },
}

/// Одна команда отрисовки: прямоугольник (x, y, w, h) и способ заливки.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawCommand {
    pub rect: [f32; 4],
    pub kind: DrawKind,
}

/// Объявление собственного контрола (`<controlDefinition name=...>`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControlDefinition {
    /// Имя контрола, на которое ссылается `<control name=...>`.
    pub name: String,
    /// Стиль контрола (`style`), если задан.
    pub style: Option<String>,
    /// Атрибуты самого объявления.
    pub attrs: HashMap<String, String>,
    /// Шаблон содержимого контрола; содержит `$param`-подстановки.
    pub root: UiNode,
}

impl ControlDefinition {
    /// Копия шаблона с подстановкой `$param` из атрибутов экземпляра.
    pub fn instantiate(&self, params: &HashMap<String, String>) -> UiNode {
        let mut node = self.root.clone();
        apply_params(&mut node, params);
        node
    }
}

/// Подставляет `$name` в атрибуты, текст и действие узла и его детей.
pub fn apply_params(node: &mut UiNode, params: &HashMap<String, String>) {
    for value in node.attrs.values_mut() {
        *value = expand_params(value.as_str(), params);
    }
    if let Some(text) = node.text.as_mut() {
        *text = expand_params(text.as_str(), params);
    }
    if let Some((_, action)) = node.interact.as_mut() {
        *action = expand_params(action.as_str(), params);
    }
    if let Some(id) = node.id.as_mut() {
        *id = expand_params(id.as_str(), params);
    }
    for child in &mut node.children {
        apply_params(child, params);
    }
}

/// Разворачивает `$name` вхождения по таблице параметров.
pub fn expand_params(text: &str, params: &HashMap<String, String>) -> String {
    if !text.contains('$') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('$') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + 1..];
        let end = tail
            .char_indices()
            .take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
            .map(|(i, c)| i + c.len_utf8())
            .last()
            .unwrap_or(0);
        if end == 0 {
            out.push('$');
            rest = tail;
            continue;
        }
        let key = &tail[..end];
        match params.get(key) {
            Some(value) => out.push_str(value),
            None => {
                out.push('$');
                out.push_str(key);
            }
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Ошибка интерфейса.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiError {
    Parse(String),
}

impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UiError::Parse(msg) => write!(f, "ошибка разметки UI: {}", msg),
        }
    }
}

impl Error for UiError {}

/// Узел дерева интерфейса.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UiNode {
    pub id: Option<String>,
    pub tag: String,
    pub attrs: HashMap<String, String>,
    pub children: Vec<UiNode>,
    pub text: Option<String>,
    pub interact: Option<(String, String)>,
}

/// Заменённое изображение узла (для динамики).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ImageOverride {
    pub texture: String,
    pub uv: [f32; 4],
}

/// Экран интерфейса: корневой узел, подписи по id и действия по id.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub id: String,
    pub root: UiNode,
    pub(crate) texts: HashMap<String, String>,
    pub actions: HashMap<String, String>,
    /// Явные переопределения видимости по id (`visible`/`visibleToMouse`).
    pub(crate) visible: HashMap<String, bool>,
    /// Явные переопределения изображения по id (текстура и uv).
    pub(crate) images: HashMap<String, ImageOverride>,
    /// Прямоугольники всех узлов по id после последней раскладки.
    pub(crate) rects: RefCell<HashMap<String, [f32; 4]>>,
    /// Прямоугольники интерактивных узлов в порядке отрисовки (z-index).
    pub(crate) hit_rects: RefCell<Vec<([f32; 4], String)>>,
    /// Значения ползунков по id (0..1 доля между `min` и `max`).
    pub(crate) slider_values: RefCell<HashMap<String, f32>>,
    /// Состояние чекбоксов по id.
    pub(crate) checked_values: RefCell<HashMap<String, bool>>,
    /// Выбранный текст выпадающих списков по id.
    pub(crate) drop_down_values: RefCell<HashMap<String, String>>,
    /// Введённый текст текстовых полей по id.
    pub(crate) text_values: RefCell<HashMap<String, String>>,
    /// Позиция каретки текстовых полей по id (в символах).
    pub(crate) caret_positions: RefCell<HashMap<String, usize>>,
    /// Выбранная строка таблиц по id (индекс строки).
    pub(crate) table_selections: RefCell<HashMap<String, usize>>,
    /// Смещение прокрутки scrollPanel по id: [x, y].
    pub(crate) scroll_offsets: RefCell<HashMap<String, [f32; 2]>>,
    /// Предел прокрутки scrollPanel по id (содержимое минус видимая область).
    pub(crate) scroll_limits: RefCell<HashMap<String, [f32; 2]>>,
    /// Прямоугольники строк таблиц: (id таблицы, индекс строки, прямоугольник).
    pub(crate) table_rows: RefCell<Vec<(String, usize, [f32; 4])>>,
}

impl Screen {
    /// Создаёт экран с пустыми подписями и действиями.
    pub fn new(id: impl Into<String>, root: UiNode) -> Self {
        Screen {
            id: id.into(),
            root,
            texts: HashMap::new(),
            actions: HashMap::new(),
            visible: HashMap::new(),
            images: HashMap::new(),
            rects: RefCell::new(HashMap::new()),
            hit_rects: RefCell::new(Vec::new()),
            slider_values: RefCell::new(HashMap::new()),
            checked_values: RefCell::new(HashMap::new()),
            drop_down_values: RefCell::new(HashMap::new()),
            text_values: RefCell::new(HashMap::new()),
            caret_positions: RefCell::new(HashMap::new()),
            table_selections: RefCell::new(HashMap::new()),
            scroll_offsets: RefCell::new(HashMap::new()),
            scroll_limits: RefCell::new(HashMap::new()),
            table_rows: RefCell::new(Vec::new()),
        }
    }

    /// Задать значение ползунка (0..1).
    pub fn set_slider_value(&self, id: &str, value: f32) {
        self.slider_values
            .borrow_mut()
            .insert(id.to_owned(), value.clamp(0.0, 1.0));
    }

    /// Значение ползунка: заданное, иначе `initial`/`min` из разметки.
    pub fn slider_value(&self, id: &str) -> Option<f32> {
        if let Some(value) = self.slider_values.borrow().get(id) {
            return Some(*value);
        }
        let node = find_node(&self.root, id)?;
        let (min, max) = slider_range(node);
        let initial = node
            .attrs
            .get("initial")
            .and_then(|value| value.trim().parse::<f32>().ok())
            .unwrap_or(min);
        Some(slider_fraction(initial, min, max))
    }

    /// Задать абсолютное значение ползунка (в диапазоне `min`..`max`).
    pub fn set_slider_absolute(&self, id: &str, value: f32) {
        if let Some(node) = find_node(&self.root, id) {
            let (min, max) = slider_range(node);
            self.set_slider_value(id, slider_fraction(value, min, max));
        }
    }

    /// Абсолютное значение ползунка (`min`..`max`), если узел есть.
    pub fn slider_absolute_value(&self, id: &str) -> Option<f32> {
        let node = find_node(&self.root, id)?;
        let (min, max) = slider_range(node);
        let fraction = self.slider_value(id).unwrap_or(0.0);
        Some(slider_value_at(fraction, min, max))
    }

    /// Задать состояние чекбокса.
    pub fn set_checked(&self, id: &str, checked: bool) {
        self.checked_values.borrow_mut().insert(id.to_owned(), checked);
    }

    /// Состояние чекбокса: заданное, иначе атрибут `checked` разметки.
    pub fn is_checked(&self, id: &str) -> bool {
        if let Some(value) = self.checked_values.borrow().get(id) {
            return *value;
        }
        find_node(&self.root, id)
            .and_then(|node| node.attrs.get("checked"))
            .map(|value| value.trim() == "true")
            .unwrap_or(false)
    }

    /// Задать видимый текст выпадающего списка.
    pub fn set_drop_down_value(&self, id: &str, value: &str) {
        self.drop_down_values
            .borrow_mut()
            .insert(id.to_owned(), value.to_owned());
    }

    /// Текст выпадающего списка (по умолчанию — атрибут `text`).
    pub fn drop_down_value(&self, id: &str) -> Option<String> {
        if let Some(value) = self.drop_down_values.borrow().get(id) {
            return Some(value.clone());
        }
        find_node(&self.root, id)
            .and_then(|node| node.attrs.get("text"))
            .cloned()
    }

    /// Задаёт текст по id узла.
    pub fn set_text(&mut self, id: &str, text: &str) {
        self.texts.insert(id.to_owned(), text.to_owned());
    }

    /// Возвращает подпись по id узла, если она задана.
    pub fn text(&self, id: &str) -> Option<&str> {
        self.texts.get(id).map(String::as_str)
    }

    /// Показывает или скрывает узел (и его поддерево) по id.
    pub fn set_visible(&mut self, id: &str, visible: bool) {
        self.visible.insert(id.to_owned(), visible);
    }

    /// Переопределение видимости: `Some` после [`Screen::set_visible`].
    pub fn is_visible(&self, id: &str) -> Option<bool> {
        self.visible.get(id).copied()
    }

    /// Заменяет изображение узла текстурой и uv (для полос здоровья, иконок).
    pub fn set_image(&mut self, id: &str, texture: &str, uv: [f32; 4]) {
        self.images.insert(
            id.to_owned(),
            ImageOverride {
                texture: texture.to_owned(),
                uv,
            },
        );
    }

    /// Текущее переопределение изображения узла.
    pub fn image(&self, id: &str) -> Option<(&str, [f32; 4])> {
        self.images
            .get(id)
            .map(|o| (o.texture.as_str(), o.uv))
    }

    /// Прямоугольник узла после последней раскладки, если узел видим.
    pub fn rect(&self, id: &str) -> Option<[f32; 4]> {
        if self.rects.borrow().is_empty() {
            let _ = self.layout(crate::layout::DEFAULT_W, crate::layout::DEFAULT_H);
        }
        self.rects.borrow().get(id).copied()
    }

    /// Видимость узла с учётом атрибута `visible` и переопределения.
    pub(crate) fn effective_visible(&self, node: &UiNode) -> bool {
        if let Some(id) = &node.id {
            if let Some(visible) = self.visible.get(id) {
                return *visible;
            }
        }
        node.attrs
            .get("visible")
            .map(|v| v.trim() != "false")
            .unwrap_or(true)
    }

    /// Вычисляет команды отрисовки для области w x h.
    pub fn layout(&self, w: f32, h: f32) -> Vec<DrawCommand> {
        let (commands, hits, rects) = crate::layout::layout_screen(self, w, h);
        *self.hit_rects.borrow_mut() = hits;
        *self.rects.borrow_mut() = rects;
        commands
    }

    /// Возвращает действие (onClick) или id интерактивного узла под точкой.
    pub fn hit(&self, x: f32, y: f32) -> Option<String> {
        if self.hit_rects.borrow().is_empty() {
            let _ = self.layout(crate::layout::DEFAULT_W, crate::layout::DEFAULT_H);
        }
        let hits = self.hit_rects.borrow();
        hits.iter()
            .rev()
            .find(|(r, _)| {
                x >= r[0] && y >= r[1] && x <= r[0] + r[2] && y <= r[1] + r[3]
            })
            .map(|(_, action)| action.clone())
    }
}

/// Документ интерфейса: набор экранов.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UiDocument {
    pub screens: Vec<Screen>,
    /// Объявленные стили по id.
    pub styles: HashMap<String, HashMap<String, String>>,
    /// Объявленные контролы (`controlDefinition`) по имени.
    pub controls: HashMap<String, ControlDefinition>,
}

impl UiDocument {
    /// Находит экран по id.
    pub fn screen(&self, id: &str) -> Option<&Screen> {
        self.screens.iter().find(|s| s.id == id)
    }

    /// Находит экран по id для изменения.
    pub fn screen_mut(&mut self, id: &str) -> Option<&mut Screen> {
        self.screens.iter_mut().find(|s| s.id == id)
    }

    /// Объявленный контрол по имени (`<controlDefinition name=...>`).
    pub fn control(&self, name: &str) -> Option<&ControlDefinition> {
        self.controls.get(name)
    }

    /// Атрибуты стиля по id (ведущий `#` допускается).
    pub fn style(&self, id: &str) -> Option<&HashMap<String, String>> {
        styles_lookup(&self.styles, id)
    }

    /// Разбирает XML-разметку и собирает все экраны документа.
    pub fn parse(xml_text: &str) -> Result<UiDocument, UiError> {
        let root = xml::parse_xml(xml_text)?;
        let mut styles: HashMap<String, HashMap<String, String>> = HashMap::new();
        collect_styles(&root, &mut styles);
        resolve_bases(&mut styles);
        let mut controls = HashMap::new();
        collect_controls(&root, &styles, &mut controls);
        let mut screens = Vec::new();
        collect_screens(&root, &styles, &mut screens)?;
        Ok(UiDocument {
            screens,
            styles,
            controls,
        })
    }
}

/// Ищет узел по id в поддереве.
pub(crate) fn find_node<'a>(node: &'a UiNode, id: &str) -> Option<&'a UiNode> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| find_node(child, id))
}

/// Диапазон ползунка из атрибутов `min`/`max` (по умолчанию 0..1).
pub(crate) fn slider_range(node: &UiNode) -> (f32, f32) {
    let min = node
        .attrs
        .get("min")
        .and_then(|value| value.trim().parse::<f32>().ok())
        .unwrap_or(0.0);
    let max = node
        .attrs
        .get("max")
        .and_then(|value| value.trim().parse::<f32>().ok())
        .unwrap_or(1.0);
    if max <= min {
        (min, min + 1.0)
    } else {
        (min, max)
    }
}

/// Доля ползунка 0..1 для абсолютного значения.
pub(crate) fn slider_fraction(value: f32, min: f32, max: f32) -> f32 {
    if max <= min {
        return 0.0;
    }
    ((value - min) / (max - min)).clamp(0.0, 1.0)
}

/// Обратное преобразование доли ползунка в абсолютное значение.
pub(crate) fn slider_value_at(fraction: f32, min: f32, max: f32) -> f32 {
    min + fraction.clamp(0.0, 1.0) * (max - min)
}

/// Ищет узел по id, допуская ссылку с ведущим `#`.
fn styles_lookup<'a>(
    styles: &'a HashMap<String, HashMap<String, String>>,
    id: &str,
) -> Option<&'a HashMap<String, String>> {
    let plain = id.trim_start_matches('#');
    styles.get(plain).or_else(|| styles.get(id))
}

/// Собирает объявления `<style id=...>` с их `<attributes>`.
fn collect_styles(node: &xml::XmlNode, styles: &mut HashMap<String, HashMap<String, String>>) {
    if node.tag == "style" {
        if let Some(id) = node.attrs.get("id") {
            let mut attrs = HashMap::new();
            for child in &node.children {
                if child.tag == "attributes" {
                    for (k, v) in &child.attrs {
                        attrs.insert(k.clone(), v.clone());
                    }
                }
            }
            styles.insert(id.clone(), attrs);
        }
    }
    for child in &node.children {
        collect_styles(child, styles);
    }
}

/// Подмешивает атрибуты базовых стилей (`base="..."`).
fn resolve_bases(styles: &mut HashMap<String, HashMap<String, String>>) {
    for _ in 0..8 {
        let snapshot = styles.clone();
        let mut changed = false;
        for attrs in styles.values_mut() {
            let Some(base) = attrs.get("base").cloned() else { continue };
            let Some(base_attrs) = snapshot.get(&base) else { continue };
            for (k, v) in base_attrs {
                if k != "base" && !attrs.contains_key(k) {
                    attrs.insert(k.clone(), v.clone());
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Собирает объявления `<controlDefinition>` в таблицу по имени.
fn collect_controls(
    node: &xml::XmlNode,
    styles: &HashMap<String, HashMap<String, String>>,
    controls: &mut HashMap<String, ControlDefinition>,
) {
    if node.tag == "controlDefinition" {
        if let Some(name) = node.attrs.get("name") {
            let mut parts = Vec::new();
            for child in &node.children {
                if matches!(child.tag.as_str(), "effect" | "interact") {
                    continue;
                }
                if let Ok(part) = convert_node(child, styles) {
                    parts.push(part);
                }
            }
            let root = if parts.len() == 1 {
                parts.remove(0)
            } else {
                UiNode {
                    id: node.attrs.get("id").cloned(),
                    tag: "panel".into(),
                    attrs: node.attrs.clone(),
                    children: parts,
                    text: None,
                    interact: None,
                }
            };
            controls.insert(
                name.clone(),
                ControlDefinition {
                    name: name.clone(),
                    style: node.attrs.get("style").cloned(),
                    attrs: node.attrs.clone(),
                    root,
                },
            );
        }
    }
    for child in &node.children {
        collect_controls(child, styles, controls);
    }
}

/// Рекурсивно находит `<screen>` и строит экраны.
fn collect_screens(
    node: &xml::XmlNode,
    styles: &HashMap<String, HashMap<String, String>>,
    screens: &mut Vec<Screen>,
) -> Result<(), UiError> {
    if node.tag == "screen" {
        let id = match node.attrs.get("id") {
            Some(id) => id.clone(),
            None => return Err(UiError::Parse("экран без атрибута id".into())),
        };
        let mut children = Vec::new();
        let mut interact = None;
        for child in &node.children {
            if child.tag == "screen" {
                continue;
            }
            if child.tag == "interact" {
                if interact.is_none() {
                    // Nifty: у узла бывает onClick и onSecondaryClick; основное — onClick.
                    let chosen = child
                        .attrs
                        .get("onClick")
                        .map(|value| ("onClick".to_string(), value.clone()))
                        .or_else(|| {
                            child
                                .attrs
                                .iter()
                                .next()
                                .map(|(key, value)| (key.clone(), value.clone()))
                        });
                    interact = chosen;
                }
                continue;
            }
            children.push(convert_node(child, styles)?);
        }
        let root = UiNode {
            id: Some(id.clone()),
            tag: node.tag.clone(),
            attrs: node.attrs.clone(),
            children,
            text: None,
            interact,
        };
        screens.push(Screen::new(id, root));
    }
    for child in &node.children {
        collect_screens(child, styles, screens)?;
    }
    Ok(())
}

/// Преобразует XML-узел в узел интерфейса, подмешивая стиль и interact.
fn convert_node(
    node: &xml::XmlNode,
    styles: &HashMap<String, HashMap<String, String>>,
) -> Result<UiNode, UiError> {
    let mut attrs = node.attrs.clone();
    let merge_style = |name: &str, attrs: &mut HashMap<String, String>| {
        if let Some(style) = styles_lookup(styles, name) {
            for (k, v) in style {
                attrs.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    };
    if let Some(style) = node.attrs.get("style") {
        merge_style(style, &mut attrs);
    }
    if let Some(style) = node.attrs.get("textStyle") {
        merge_style(style, &mut attrs);
    }
    let tag = node.tag.clone();
    let text = attrs
        .get("text")
        .cloned()
        .or_else(|| (!node.text.is_empty()).then(|| node.text.clone()));
    let mut interact = None;
    let mut children = Vec::new();
    for child in &node.children {
        if child.tag == "interact" {
            if interact.is_none() {
                // Nifty: у узла бывает onClick и onSecondaryClick; основное — onClick.
                let chosen = child
                    .attrs
                    .get("onClick")
                    .map(|value| ("onClick".to_string(), value.clone()))
                    .or_else(|| {
                        child
                            .attrs
                            .iter()
                            .next()
                            .map(|(key, value)| (key.clone(), value.clone()))
                    });
                interact = chosen;
            }
            continue;
        }
        if child.tag == "effect" {
            continue;
        }
        children.push(convert_node(child, styles)?);
    }
    Ok(UiNode {
        id: attrs.get("id").cloned(),
        tag,
        attrs,
        children,
        text,
        interact,
    })
}

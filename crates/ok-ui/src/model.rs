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

/// Экран интерфейса: корневой узел, подписи по id и действия по id.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub id: String,
    pub root: UiNode,
    pub(crate) texts: HashMap<String, String>,
    pub actions: HashMap<String, String>,
    /// Прямоугольники интерактивных узлов в порядке отрисовки (z-index).
    pub(crate) hit_rects: RefCell<Vec<([f32; 4], String)>>,
}

impl Screen {
    /// Создаёт экран с пустыми подписями и действиями.
    pub fn new(id: impl Into<String>, root: UiNode) -> Self {
        Screen {
            id: id.into(),
            root,
            texts: HashMap::new(),
            actions: HashMap::new(),
            hit_rects: RefCell::new(Vec::new()),
        }
    }

    /// Задаёт текст по id узла.
    pub fn set_text(&mut self, id: &str, text: &str) {
        self.texts.insert(id.to_owned(), text.to_owned());
    }

    /// Возвращает подпись по id узла, если она задана.
    pub fn text(&self, id: &str) -> Option<&str> {
        self.texts.get(id).map(String::as_str)
    }

    /// Вычисляет команды отрисовки для области w x h.
    pub fn layout(&self, w: f32, h: f32) -> Vec<DrawCommand> {
        let (commands, hits) = crate::layout::layout_screen(self, w, h);
        *self.hit_rects.borrow_mut() = hits;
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

    /// Разбирает XML-разметку и собирает все экраны документа.
    pub fn parse(xml_text: &str) -> Result<UiDocument, UiError> {
        let root = xml::parse_xml(xml_text)?;
        let mut styles: HashMap<String, HashMap<String, String>> = HashMap::new();
        collect_styles(&root, &mut styles);
        resolve_bases(&mut styles);
        let mut screens = Vec::new();
        collect_screens(&root, &styles, &mut screens)?;
        Ok(UiDocument { screens })
    }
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
                    if let Some((k, v)) = child.attrs.iter().next() {
                        interact = Some((k.clone(), v.clone()));
                    }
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
    if let Some(style) = node.attrs.get("style").and_then(|s| styles.get(s)) {
        for (k, v) in style {
            attrs.entry(k.clone()).or_insert_with(|| v.clone());
        }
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
                if let Some((k, v)) = child.attrs.iter().next() {
                    interact = Some((k.clone(), v.clone()));
                }
            }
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

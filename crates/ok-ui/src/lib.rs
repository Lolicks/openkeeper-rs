//! Общий crate интерфейса OpenKeeper-rs.
//!
//! `model` — типы документа, узлов, экранов, стилей, контролов и команд отрисовки.
//! `xml` — парсер XML-разметки.
//! `layout` — прямоугольники узлов и команды отрисовки: overlay/absolute,
//! childClip, backgroundImage, imageMode repeat и resize (9-slice), стили и шрифты.

pub mod model;
pub mod xml;
pub mod layout;

pub use model::*;
pub use xml::{parse_xml, XmlNode};

/// Разбирает XML-разметку и собирает все экраны документа.
///
/// Удобная обёртка над [`UiDocument::parse`].
pub fn parse(xml_text: &str) -> Result<UiDocument, UiError> {
    UiDocument::parse(xml_text)
}

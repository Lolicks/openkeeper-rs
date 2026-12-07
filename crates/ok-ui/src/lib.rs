//! Общий crate интерфейса OpenKeeper-rs.
//!
//! `model` — типы документа, узлов, экранов и команд отрисовки.
//! `xml` — парсер XML-разметки (заполняется следующим агентом).
//! `layout` — вычисление прямоугольников и команд отрисовки (следующий агент).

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

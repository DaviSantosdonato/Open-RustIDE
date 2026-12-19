//! Screen reader names for controls the workbench paints itself (AccessKit, through egui):
//! egui's own widgets describe themselves; tabs, rows and icon buttons drawn with the painter
//! get their role and label here.

use eframe::egui::{Response, WidgetInfo, WidgetType};

/// Names a painted control for assistive technology.
pub fn name(resp: &Response, kind: WidgetType, label: impl Into<String>) {
    let label = label.into();
    let enabled = resp.enabled();
    resp.widget_info(|| WidgetInfo::labeled(kind, enabled, label.clone()));
}

pub trait Named {
    /// Names an icon button (usually with its tooltip).
    fn named(self, label: impl Into<String>) -> Self;
}

impl Named for Response {
    fn named(self, label: impl Into<String>) -> Self {
        name(&self, WidgetType::Button, label);
        self
    }
}

/// The code editor for assistive technology: a text field named after the file and the line,
/// whose value is the text of the line with the cursor, so moving and typing read the line.
pub fn editor(resp: &Response, file: &str, line: usize, text: String) {
    let label = crate::tf!("Editor, {file}, linha {}", "Editor, {file}, line {}", line + 1);
    resp.widget_info(|| {
        let mut info = WidgetInfo::labeled(WidgetType::TextEdit, true, label.clone());
        info.current_text_value = Some(text.clone());
        info
    });
}

/// Gives a text field a name while keeping its text for assistive technology.
pub fn text_field(resp: &Response, label: &str, text: &str) {
    resp.widget_info(|| {
        let mut info = WidgetInfo::labeled(WidgetType::TextEdit, true, label);
        info.current_text_value = Some(text.to_string());
        info
    });
}

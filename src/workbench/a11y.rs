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

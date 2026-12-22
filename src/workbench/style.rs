//! Workbench colors resolved from the active theme (VS Code color registry ids), and the
//! layout sizes (see docs/DECISOES.md).

use eframe::egui::{pos2, vec2, Color32, FontId, Painter, Pos2, Rect, Stroke, StrokeKind};
use rustide_extensions::theme::Theme;

/// Font family name for titles: Segoe UI Semibold where present, else the UI font.
pub const SEMIBOLD: &str = "semibold";
pub fn semibold(size: f32) -> eframe::egui::FontId {
    eframe::egui::FontId::new(size, eframe::egui::FontFamily::Name(SEMIBOLD.into()))
}

// Measures of VS Code's current interface at its default density (the `modernUI` contribution
// and `floatingPanels.css` in microsoft/vscode, MIT).

/// The side bar, the editor and the panel; also menus, hovers, dialogs and quick input.
pub const RADIUS_LARGE: u8 = 8;
/// The active tab's upper corners and the command center.
pub const RADIUS_MEDIUM: u8 = 6;
/// Buttons, inputs, list rows, toolbar items.
pub const RADIUS_SMALL: u8 = 4;
/// Space between the cards, and between them and the window.
pub const GAP: f32 = 4.0;
pub const ACTIVITYBAR_WIDTH: f32 = 44.0;
pub const ACTIVITY_ACTION_HEIGHT: f32 = 36.0;
pub const ACTIVITY_ACTION_GAP: f32 = 8.0;
pub const ACTIVITY_ICON: f32 = 24.0;
/// 22 for the items, 2 above and 4 below them.
pub const STATUSBAR_HEIGHT: f32 = 28.0;
pub const STATUSBAR_FONT: f32 = 12.0;
pub const TAB_HEIGHT: f32 = 32.0;
/// Title row of the side bar and of the panel.
pub const PART_TITLE_HEIGHT: f32 = 32.0;
pub const TITLEBAR_HEIGHT: f32 = 35.0;
pub const BREADCRUMBS_HEIGHT: f32 = 22.0;
pub const PANE_HEADER_HEIGHT: f32 = 28.0;
pub const LIST_ROW_HEIGHT: f32 = 22.0;
pub const UI_FONT: f32 = 13.0;
/// View titles, pane headers, tabs of the panel.
pub const LABEL_FONT: f32 = 12.0;
pub const SMALL_FONT: f32 = 11.0;
pub const SCROLLBAR_SIZE: f32 = 14.0;
pub const CURSOR_BLINK_MS: u128 = 500;

/// A theme's color. Themes count on see-through colors being mixed as browsers do, on the
/// values as written; egui's own conversion goes through linear light and comes out stronger.
pub fn c(v: [u8; 4]) -> Color32 {
    let a = v[3] as u16;
    let m = |x: u8| ((x as u16 * a + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(m(v[0]), m(v[1]), m(v[2]), v[3])
}

/// `fg` at a share of its strength, as theme values.
fn fg_at(fg: Color32, a: f32) -> [u8; 4] {
    [fg.r(), fg.g(), fg.b(), (a * 255.0).round() as u8]
}

/// A see-through color laid over an opaque one.
pub fn over(top: Color32, under: Color32) -> Color32 {
    let a = 255 - top.a() as u16;
    let m = |t: u8, u: u8| (t as u16 + (u as u16 * a + 127) / 255).min(255) as u8;
    Color32::from_rgb(m(top.r(), under.r()), m(top.g(), under.g()), m(top.b(), under.b()))
}

#[derive(Clone)]
pub struct Palette {
    pub dark: bool,
    /// Window background behind the cards (title bar, activity bar, status bar).
    pub base: Color32,
    pub card_border: Color32,
    /// Hovered buttons of toolbars.
    pub surface: Color32,
    pub accent: Color32,
    pub accent_subtle: Color32,
    pub fg: Color32,
    pub desc: Color32,
    pub focus: Color32,
    pub editor_bg: Color32,
    pub editor_fg: Color32,
    pub line_num: Color32,
    pub line_num_active: Color32,
    pub selection: Color32,
    pub line_highlight: Color32,
    pub cursor: Color32,
    pub whitespace: Color32,
    pub indent_guide: Color32,
    pub indent_guide_active: Color32,
    pub inlay_fg: Color32,
    pub inlay_bg: Color32,
    pub symbol_highlight: Color32,
    pub brackets: [Color32; 3],
    pub find_match: Color32,
    pub find_match_hl: Color32,
    pub widget_bg: Color32,
    pub widget_border: Color32,
    pub error: Color32,
    pub warning: Color32,
    pub info: Color32,
    pub gutter_added: Color32,
    pub gutter_modified: Color32,
    pub gutter_deleted: Color32,
    pub sidebar_bg: Color32,
    pub sidebar_fg: Color32,
    pub activity_bg: Color32,
    pub activity_inactive: Color32,
    pub badge_bg: Color32,
    pub badge_fg: Color32,
    pub status_bg: Color32,
    pub status_fg: Color32,
    pub status_debug_bg: Color32,
    pub title_bg: Color32,
    pub title_fg: Color32,
    pub tab_active_fg: Color32,
    pub tab_inactive_fg: Color32,
    pub panel_bg: Color32,
    pub panel_border: Color32,
    pub panel_title_active: Color32,
    pub terminal_bg: Color32,
    pub terminal_fg: Color32,
    pub list_active: Color32,
    pub list_hover: Color32,
    pub list_highlight: Color32,
    pub input_bg: Color32,
    pub quick_input_bg: Color32,
    pub button_bg: Color32,
    pub button_fg: Color32,
    pub scrollbar: Color32,
    pub git_modified: Color32,
    pub git_untracked: Color32,
    pub git_deleted: Color32,
    pub git_added: Color32,
    pub breakpoint: Color32,
    pub stack_frame: Color32,
    pub minimap_bg: Color32,
    /// Behind the tabs, where the active one opens into the editor.
    pub strip_bg: Color32,
    pub tab_divider: Color32,
    pub group_border: Color32,
    pub icon_fg: Color32,
    pub activity_item_active: Color32,
    pub activity_item_hover: Color32,
    pub activity_item_fg: Color32,
    pub list_inactive: Color32,
    pub section_border: Color32,
    pub section_fg: Color32,
    pub menubar_sel: Color32,
    pub cc_bg: Color32,
    pub cc_fg: Color32,
    pub cc_border: Color32,
    pub cc_hover: Color32,
    pub cc_hover_border: Color32,
    pub status_hover: Color32,
    pub status_hover_fg: Color32,
    pub status_debug_fg: Color32,
    pub input_fg: Color32,
    pub input_border: Color32,
    pub check_bg: Color32,
    pub check_border: Color32,
    pub placeholder: Color32,
    pub option_bg: Color32,
    pub option_border: Color32,
    pub option_fg: Color32,
    pub quick_focus_bg: Color32,
    pub quick_focus_fg: Color32,
    pub suggest_selected: Color32,
    pub button_hover: Color32,
    pub button2_bg: Color32,
    pub button2_fg: Color32,
    pub button2_border: Color32,
    pub button2_hover: Color32,
    pub menu_bg: Color32,
    pub menu_border: Color32,
    pub menu_sel: Color32,
    pub menu_sep: Color32,
    pub notif_bg: Color32,
    pub notif_border: Color32,
    pub count_bg: Color32,
    pub count_fg: Color32,
    pub link: Color32,
    pub crumb_fg: Color32,
    pub crumb_focus: Color32,
    pub code_bg: Color32,
    pub settings_header: Color32,
    pub modified_mark: Color32,
    pub verified: Color32,
    pub stars: Color32,
    pub debug_start: Color32,
    pub test_passed: Color32,
    pub test_failed: Color32,
    pub key_bg: Color32,
    pub key_fg: Color32,
    pub key_border: Color32,
    pub ansi: [Color32; 16],
}

impl Palette {
    pub fn from_theme(t: &Theme) -> Palette {
        let d = t.dark;
        let g = |keys: &[&str], dark: [u8; 4], light: [u8; 4]| c(t.pick(keys, if d { dark } else { light }));
        let fg = g(&["foreground"], [0xcc, 0xcc, 0xcc, 255], [0x3b, 0x3b, 0x3b, 255]);
        let editor_bg = g(&["editor.background"], [0x1e, 0x1e, 0x1e, 255], [255, 255, 255, 255]);
        let editor_fg = g(&["editor.foreground", "foreground"], [0xd4, 0xd4, 0xd4, 255], [0, 0, 0, 255]);
        let sidebar_bg = g(&["sideBar.background", "editor.background"], [0x25, 0x25, 0x26, 255], [0xf3, 0xf3, 0xf3, 255]);
        let title_bg = g(&["titleBar.activeBackground"], [0x3c, 0x3c, 0x3c, 255], [0xdd, 0xdd, 0xdd, 255]);
        // The defaults of the color registry that come from other colors.
        let card_border = over(g(&["openWorld.cardBorder", "modernPanel.border", "surface.border"], fg_at(fg, 0.15), fg_at(fg, 0.15)), sidebar_bg);
        let tabs_bg = g(&["editorGroupHeader.tabsBackground"], [0x25, 0x25, 0x26, 255], [0xf3, 0xf3, 0xf3, 255]);
        let desc = g(&["descriptionForeground"], fg_at(fg, 0.7), fg_at(fg, 0.7));
        let focus = g(&["focusBorder"], [0x00, 0x7f, 0xd4, 255], [0x00, 0x90, 0xf1, 255]);
        let button_bg = g(&["button.background"], [0x0e, 0x63, 0x9c, 255], [0x00, 0x7a, 0xcc, 255]);
        let widget_bg = g(&["editorWidget.background"], [0x25, 0x25, 0x26, 255], [0xf3, 0xf3, 0xf3, 255]);
        let widget_border = g(&["editorWidget.border", "widget.border"], [0x45, 0x45, 0x45, 255], [0xc8, 0xc8, 0xc8, 255]);
        let list_hover = g(&["list.hoverBackground"], [0x2a, 0x2d, 0x2e, 255], [0xf0, 0xf0, 0xf0, 255]);
        let list_active = g(&["list.activeSelectionBackground"], [0x04, 0x39, 0x5e, 255], [0x00, 0x60, 0xc0, 255]);
        let list_inactive = g(&["list.inactiveSelectionBackground"], [0x37, 0x37, 0x3d, 255], [0xe4, 0xe6, 0xf1, 255]);
        let or = |keys: &[&str], other: Color32| keys.iter().find_map(|k| t.color(k)).map(c).unwrap_or(other);
        let input_bg = g(&["input.background"], [0x3c, 0x3c, 0x3c, 255], [255, 255, 255, 255]);
        let link = g(&["textLink.foreground"], [0x37, 0x94, 0xff, 255], [0x00, 0x6a, 0xb1, 255]);
        let badge_bg = g(&["activityBarBadge.background"], [0x00, 0x7a, 0xcc, 255], [0x00, 0x7a, 0xcc, 255]);
        let icon_fg = g(&["icon.foreground"], [0xc5, 0xc5, 0xc5, 255], [0x42, 0x42, 0x42, 255]);
        let title_fg = g(&["titleBar.activeForeground"], [0xcc, 0xcc, 0xcc, 255], [0x33, 0x33, 0x33, 255]);
        let ansi_default: [[u8; 4]; 16] = if d {
            [
                [0x00, 0x00, 0x00, 255],
                [0xcd, 0x31, 0x31, 255],
                [0x0d, 0xbc, 0x79, 255],
                [0xe5, 0xe5, 0x10, 255],
                [0x24, 0x72, 0xc8, 255],
                [0xbc, 0x3f, 0xbc, 255],
                [0x11, 0xa8, 0xcd, 255],
                [0xe5, 0xe5, 0xe5, 255],
                [0x66, 0x66, 0x66, 255],
                [0xf1, 0x4c, 0x4c, 255],
                [0x23, 0xd1, 0x8b, 255],
                [0xf5, 0xf5, 0x43, 255],
                [0x3b, 0x8e, 0xea, 255],
                [0xd6, 0x70, 0xd6, 255],
                [0x29, 0xb8, 0xdb, 255],
                [0xe5, 0xe5, 0xe5, 255],
            ]
        } else {
            [
                [0x00, 0x00, 0x00, 255],
                [0xcd, 0x31, 0x31, 255],
                [0x10, 0x7c, 0x10, 255],
                [0x94, 0x98, 0x00, 255],
                [0x04, 0x51, 0xa5, 255],
                [0xbc, 0x05, 0xbc, 255],
                [0x05, 0x98, 0xbc, 255],
                [0x55, 0x55, 0x55, 255],
                [0x66, 0x66, 0x66, 255],
                [0xcd, 0x31, 0x31, 255],
                [0x14, 0xce, 0x14, 255],
                [0xb5, 0xba, 0x00, 255],
                [0x04, 0x51, 0xa5, 255],
                [0xbc, 0x05, 0xbc, 255],
                [0x05, 0x98, 0xbc, 255],
                [0xa5, 0xa5, 0xa5, 255],
            ]
        };
        let names = [
            "Black",
            "Red",
            "Green",
            "Yellow",
            "Blue",
            "Magenta",
            "Cyan",
            "White",
            "BrightBlack",
            "BrightRed",
            "BrightGreen",
            "BrightYellow",
            "BrightBlue",
            "BrightMagenta",
            "BrightCyan",
            "BrightWhite",
        ];
        let mut ansi = [Color32::BLACK; 16];
        for i in 0..16 {
            ansi[i] = c(t.color(&format!("terminal.ansi{}", names[i])).unwrap_or(ansi_default[i]));
        }
        Palette {
            dark: d,
            base: or(&["openWorld.windowBackground", "modernUI.shellBackground"], title_bg),
            card_border,
            surface: g(&["openWorld.surface", "toolbar.hoverBackground"], [0x5a, 0x5d, 0x5e, 0x50], [0xb8, 0xb8, 0xb8, 0x50]),
            accent: or(&["openWorld.accent"], focus),
            accent_subtle: or(&["openWorld.accentSubtle"], g(&["inputOption.activeBackground"], [0x00, 0x7f, 0xd4, 0x66], [0x00, 0x90, 0xf1, 0x33])),
            fg,
            desc,
            focus,
            editor_bg,
            editor_fg,
            line_num: g(&["editorLineNumber.foreground"], [0x85, 0x85, 0x85, 255], [0x6e, 0x76, 0x81, 255]),
            line_num_active: g(&["editorLineNumber.activeForeground", "editor.foreground"], [0xc6, 0xc6, 0xc6, 255], [0x0b, 0x21, 0x6f, 255]),
            selection: g(&["editor.selectionBackground"], [0x26, 0x4f, 0x78, 255], [0xad, 0xd6, 0xff, 255]),
            line_highlight: g(&["editor.lineHighlightBackground"], [0x28, 0x28, 0x28, 255], [0xf3, 0xf3, 0xf3, 255]),
            cursor: g(&["editorCursor.foreground", "editor.foreground"], [0xae, 0xaf, 0xad, 255], [0, 0, 0, 255]),
            whitespace: g(&["editorWhitespace.foreground"], [0x3b, 0x3a, 0x32, 255], [0xbf, 0xbf, 0xbf, 255]),
            indent_guide_active: g(
                &["editorIndentGuide.activeBackground1", "editorIndentGuide.activeBackground"],
                [0x70, 0x76, 0x80, 255],
                [0x93, 0x93, 0x93, 255],
            ),
            inlay_fg: g(&["editorInlayHint.foreground"], [0x96, 0x96, 0x96, 255], [0x6e, 0x6e, 0x6e, 255]),
            inlay_bg: g(&["editorInlayHint.background"], [0x2a, 0x2a, 0x2a, 255], [0xec, 0xec, 0xec, 255]),
            symbol_highlight: g(&["editor.wordHighlightBackground"], [0x57, 0x57, 0x57, 0x90], [0x57, 0x57, 0x57, 0x40]),
            brackets: [
                g(&["editorBracketHighlight.foreground1"], [0xff, 0xd7, 0x00, 255], [0x04, 0x31, 0xfa, 255]),
                g(&["editorBracketHighlight.foreground2"], [0xda, 0x70, 0xd6, 255], [0x31, 0x93, 0x31, 255]),
                g(&["editorBracketHighlight.foreground3"], [0x17, 0x9f, 0xff, 255], [0x7b, 0x38, 0x14, 255]),
            ],
            indent_guide: g(&["editorIndentGuide.background1", "editorIndentGuide.background"], [0x40, 0x40, 0x40, 255], [0xd3, 0xd3, 0xd3, 255]),
            find_match: g(&["editor.findMatchBackground"], [0x51, 0x5c, 0x6a, 255], [0xa8, 0xac, 0x94, 255]),
            find_match_hl: g(&["editor.findMatchHighlightBackground"], [0xea, 0x5c, 0x00, 0x55], [0xea, 0x5c, 0x00, 0x55]),
            widget_bg,
            widget_border,
            error: g(&["editorError.foreground", "errorForeground"], [0xf1, 0x4c, 0x4c, 255], [0xe5, 0x14, 0x00, 255]),
            warning: g(&["editorWarning.foreground"], [0xcc, 0xa7, 0x00, 255], [0xbf, 0x88, 0x03, 255]),
            info: g(&["editorInfo.foreground"], [0x37, 0x94, 0xff, 255], [0x1a, 0x85, 0xff, 255]),
            gutter_added: g(&["editorGutter.addedBackground"], [0x2e, 0xa0, 0x43, 255], [0x2e, 0xa0, 0x43, 255]),
            gutter_modified: g(&["editorGutter.modifiedBackground"], [0x00, 0x78, 0xd4, 255], [0x00, 0x5f, 0xb8, 255]),
            gutter_deleted: g(&["editorGutter.deletedBackground"], [0xf8, 0x51, 0x49, 255], [0xf8, 0x51, 0x49, 255]),
            sidebar_bg,
            sidebar_fg: g(&["sideBar.foreground", "foreground"], [0xcc, 0xcc, 0xcc, 255], [0x3b, 0x3b, 0x3b, 255]),
            activity_bg: g(&["activityBar.background"], [0x33, 0x33, 0x33, 255], [0x2c, 0x2c, 0x2c, 255]),
            activity_inactive: g(&["activityBar.inactiveForeground"], [0x85, 0x85, 0x85, 255], [0x61, 0x61, 0x61, 255]),
            badge_bg,
            badge_fg: g(&["activityBarBadge.foreground", "badge.foreground"], [255, 255, 255, 255], [255, 255, 255, 255]),
            status_bg: g(&["statusBar.background"], [0x00, 0x7a, 0xcc, 255], [0xf8, 0xf8, 0xf8, 255]),
            status_fg: g(&["statusBar.foreground"], [255, 255, 255, 255], [0x3b, 0x3b, 0x3b, 255]),
            status_debug_bg: g(&["statusBar.debuggingBackground"], [0xcc, 0x66, 0x33, 255], [0xfd, 0x71, 0x6a, 255]),
            title_bg,
            title_fg,
            tab_active_fg: g(&["tab.activeForeground"], [255, 255, 255, 255], [0x33, 0x33, 0x33, 255]),
            tab_inactive_fg: g(&["tab.inactiveForeground"], [0x96, 0x96, 0x96, 255], [0x8e, 0x8e, 0x8e, 255]),
            panel_bg: g(&["panel.background", "editor.background"], [0x1e, 0x1e, 0x1e, 255], [255, 255, 255, 255]),
            panel_border: g(&["panel.border"], [0x80, 0x80, 0x80, 0x59], [0x80, 0x80, 0x80, 0x59]),
            panel_title_active: g(&["panelTitle.activeForeground"], [0xe7, 0xe7, 0xe7, 255], [0x42, 0x42, 0x42, 255]),
            terminal_bg: g(&["terminal.background", "panel.background", "editor.background"], [0x1e, 0x1e, 0x1e, 255], [255, 255, 255, 255]),
            terminal_fg: g(&["terminal.foreground", "foreground"], [0xcc, 0xcc, 0xcc, 255], [0x33, 0x33, 0x33, 255]),
            list_active,
            list_hover,
            list_highlight: g(&["list.highlightForeground"], [0x2a, 0xaa, 0xff, 255], [0x00, 0x66, 0xbf, 255]),
            input_bg,
            quick_input_bg: g(&["quickInput.background", "editorWidget.background"], [0x25, 0x25, 0x26, 255], [0xf3, 0xf3, 0xf3, 255]),
            button_bg,
            button_fg: g(&["button.foreground"], [255, 255, 255, 255], [255, 255, 255, 255]),
            scrollbar: g(&["scrollbarSlider.background"], [0x79, 0x79, 0x79, 0x66], [0x64, 0x64, 0x64, 0x66]),
            git_modified: g(&["gitDecoration.modifiedResourceForeground"], [0xe2, 0xc0, 0x8d, 255], [0x89, 0x55, 0x03, 255]),
            git_untracked: g(&["gitDecoration.untrackedResourceForeground"], [0x73, 0xc9, 0x91, 255], [0x00, 0x71, 0x00, 255]),
            git_deleted: g(&["gitDecoration.deletedResourceForeground"], [0xc7, 0x4e, 0x39, 255], [0xad, 0x07, 0x07, 255]),
            git_added: g(&["gitDecoration.addedResourceForeground"], [0x81, 0xb8, 0x8b, 255], [0x58, 0x7c, 0x0c, 255]),
            breakpoint: g(&["debugIcon.breakpointForeground"], [0xe5, 0x14, 0x00, 255], [0xe5, 0x14, 0x00, 255]),
            stack_frame: g(&["editor.stackFrameHighlightBackground"], [0xff, 0xff, 0x00, 0x33], [0xff, 0xff, 0x66, 0x73]),
            minimap_bg: g(&["minimap.background", "editor.background"], [0x1e, 0x1e, 0x1e, 255], [255, 255, 255, 255]),
            strip_bg: or(&["editorGroupHeader.connectedTabsBackground"], tabs_bg),
            tab_divider: or(&["tab.divider", "tab.border"], card_border),
            group_border: over(g(&["editorGroup.border"], [0x44, 0x44, 0x44, 255], [0xe7, 0xe7, 0xe7, 255]), editor_bg),
            icon_fg,
            activity_item_active: or(&["modernActivityBarItem.activeBackground", "modernActivityBar.activeBackground"], list_inactive),
            activity_item_hover: or(&["modernActivityBarItem.hoverBackground", "modernActivityBar.hoverBackground"], list_hover),
            activity_item_fg: or(&["modernActivityBarItem.activeForeground", "list.inactiveSelectionForeground"], fg),
            list_inactive,
            section_border: or(&["sideBarSectionHeader.border"], card_border),
            section_fg: or(&["sideBarSectionHeader.foreground", "sideBar.foreground"], fg),
            menubar_sel: g(&["menubar.selectionBackground", "toolbar.hoverBackground"], [0x5a, 0x5d, 0x5e, 0x50], [0xb8, 0xb8, 0xb8, 0x50]),
            cc_bg: g(&["commandCenter.background"], [255, 255, 255, 0x0d], [0, 0, 0, 0x0d]),
            cc_fg: or(&["commandCenter.foreground"], title_fg),
            cc_border: or(&["commandCenter.border"], title_fg.gamma_multiply(0.2)),
            cc_hover: g(&["commandCenter.activeBackground"], [255, 255, 255, 0x14], [0, 0, 0, 0x14]),
            cc_hover_border: or(&["commandCenter.activeBorder"], title_fg.gamma_multiply(0.3)),
            status_hover: g(&["statusBarItem.hoverBackground"], [255, 255, 255, 0x1f], [0, 0, 0, 0x1f]),
            status_hover_fg: or(&["statusBarItem.hoverForeground", "statusBar.foreground"], fg),
            status_debug_fg: g(&["statusBar.debuggingForeground"], [255, 255, 255, 255], [255, 255, 255, 255]),
            input_fg: or(&["input.foreground"], fg),
            check_bg: or(&["checkbox.background", "input.background"], editor_bg),
            check_border: or(&["checkbox.border", "input.border"], card_border),
            input_border: or(&["input.border", "settings.textInputBorder"], card_border),
            placeholder: g(&["input.placeholderForeground"], fg_at(fg, 0.5), fg_at(fg, 0.5)),
            option_bg: g(&["inputOption.activeBackground"], [0x00, 0x7f, 0xd4, 0x66], [0x00, 0x90, 0xf1, 0x33]),
            option_border: g(&["inputOption.activeBorder"], [0x00, 0x7a, 0xcc, 255], [0x00, 0x7a, 0xcc, 255]),
            option_fg: g(&["inputOption.activeForeground"], [255, 255, 255, 255], [0, 0, 0, 255]),
            quick_focus_bg: or(&["quickInputList.focusBackground"], list_active),
            quick_focus_fg: g(&["quickInputList.focusForeground", "list.activeSelectionForeground"], [255, 255, 255, 255], [255, 255, 255, 255]),
            suggest_selected: or(&["editorSuggestWidget.selectedBackground"], list_active),
            button_hover: or(&["button.hoverBackground"], button_bg.gamma_multiply(0.85)),
            button2_bg: g(&["button.secondaryBackground"], [0x3a, 0x3d, 0x41, 255], [0x5f, 0x6a, 0x79, 255]),
            button2_fg: g(&["button.secondaryForeground"], [255, 255, 255, 255], [255, 255, 255, 255]),
            button2_border: or(&["button.secondaryBorder", "button.border"], Color32::TRANSPARENT),
            button2_hover: g(&["button.secondaryHoverBackground"], [0x45, 0x49, 0x4e, 255], [0x4c, 0x55, 0x61, 255]),
            menu_bg: g(&["menu.background", "dropdown.background"], [0x3c, 0x3c, 0x3c, 255], [255, 255, 255, 255]),
            menu_border: or(&["menu.border"], widget_border),
            menu_sel: or(&["menu.selectionBackground"], list_active),
            menu_sep: g(&["menu.separatorBackground"], [0x60, 0x60, 0x60, 255], [0xd4, 0xd4, 0xd4, 255]),
            notif_bg: or(&["notifications.background"], widget_bg),
            notif_border: or(&["notificationToast.border"], widget_border),
            count_bg: g(&["badge.background"], [0x4d, 0x4d, 0x4d, 255], [0xc4, 0xc4, 0xc4, 255]),
            count_fg: g(&["badge.foreground"], [255, 255, 255, 255], [0x33, 0x33, 0x33, 255]),
            link,
            crumb_fg: or(&["breadcrumb.foreground"], desc),
            crumb_focus: or(&["breadcrumb.focusForeground"], fg),
            code_bg: g(&["textCodeBlock.background"], [0x0a, 0x0a, 0x0a, 0x66], [0xdc, 0xdc, 0xdc, 0x66]),
            settings_header: g(&["settings.headerForeground"], [0xe7, 0xe7, 0xe7, 255], [0x44, 0x44, 0x44, 255]),
            modified_mark: g(&["settings.modifiedItemIndicator"], [0x0c, 0x7d, 0x9d, 255], [0x66, 0xaf, 0xe0, 255]),
            verified: or(&["extensionIcon.verifiedForeground"], link),
            stars: g(&["extensionIcon.starForeground"], [0xff, 0x8e, 0x00, 255], [0xdf, 0x61, 0x00, 255]),
            debug_start: g(&["debugIcon.startForeground"], [0x89, 0xd1, 0x85, 255], [0x38, 0x8a, 0x34, 255]),
            test_passed: g(&["testing.iconPassed"], [0x73, 0xc9, 0x91, 255], [0x1a, 0x7f, 0x37, 255]),
            test_failed: g(&["testing.iconFailed"], [0xf1, 0x4c, 0x4c, 255], [0xcf, 0x22, 0x2e, 255]),
            key_bg: g(&["keybindingLabel.background"], [0x80, 0x80, 0x80, 0x2b], [0xdd, 0xdd, 0xdd, 0x66]),
            key_fg: or(&["keybindingLabel.foreground"], fg),
            key_border: g(&["keybindingLabel.border"], [0x33, 0x33, 0x33, 0x99], [0xcc, 0xcc, 0xcc, 0x66]),
            ansi,
        }
    }

    pub fn term_color(&self, col: rustide_terminal::Color, fg: bool) -> Color32 {
        use rustide_terminal::Color as C;
        match col {
            C::Default => {
                if fg {
                    self.terminal_fg
                } else {
                    self.terminal_bg
                }
            }
            C::Indexed(i) if i < 16 => self.ansi[i as usize],
            C::Indexed(i) if i < 232 => {
                let i = i - 16;
                let v = |x: u8| if x == 0 { 0 } else { 55 + x * 40 };
                Color32::from_rgb(v(i / 36), v((i / 6) % 6), v(i % 6))
            }
            C::Indexed(i) => {
                let g = 8 + (i - 232) * 10;
                Color32::from_rgb(g, g, g)
            }
            C::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        }
    }
}

/// Paints a list row background, inset from the card's edges as in VS Code.
pub fn row_fill(p: &Painter, r: Rect, col: Color32) {
    p.rect_filled(r.shrink2(vec2(4.0, 0.0)), RADIUS_SMALL, col);
}

/// The background of a list row: chosen (and focused or not) or under the mouse.
pub fn row_state(p: &Painter, r: Rect, pal: &Palette, chosen: bool, focused: bool, hovered: bool) {
    if chosen {
        row_fill(p, r, if focused { pal.list_active } else { pal.list_inactive });
    } else if hovered {
        row_fill(p, r, pal.list_hover);
    }
}

/// A button of a toolbar: 16 px icon in a 22 px box, filled under the mouse.
pub fn tool_button(p: &Painter, r: Rect, resp: &eframe::egui::Response, icon: super::icons::Icon, pal: &Palette) {
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(r, RADIUS_SMALL, pal.surface);
    }
    super::icons::small(p, r.center(), icon, pal.icon_fg);
}

/// A count in its round badge, centred on `at`; returns the badge's box.
pub fn count(p: &Painter, right: Pos2, n: &str, bg: Color32, fg: Color32) -> Rect {
    let g = p.layout_no_wrap(n.to_string(), FontId::proportional(10.0), fg);
    let w = (g.size().x + 8.0).max(18.0);
    let r = Rect::from_min_size(pos2(right.x - w, right.y - 9.0), vec2(w, 18.0));
    p.rect_filled(r, 9.0, bg);
    p.galley(r.center() - g.size() / 2.0, g, fg);
    r
}

/// Fills a card's body before its content is drawn.
pub fn card_bg(p: &Painter, r: Rect, fill: Color32) {
    p.rect_filled(r, RADIUS_LARGE, fill);
}

/// Rounds a card off after its content is drawn: content is clipped to a plain rectangle,
/// so a band of the window colour just outside the rounded outline hides the square
/// corners, then a hairline border is drawn on top. The band stays inside the `GAP`.
/// Parts that touch (activity bar and side bar) are finished as one card.
pub fn card_finish(p: &Painter, r: Rect, base: Color32, border: Color32) {
    let radius = RADIUS_LARGE as f32;
    p.rect_stroke(r.expand(GAP / 2.0), radius + GAP / 2.0, Stroke::new(GAP, base), StrokeKind::Middle);
    p.rect_stroke(r, radius, Stroke::new(1.0_f32, border), StrokeKind::Inside);
}

/// The strip behind a row of tabs, with the line that separates it from what is below.
pub fn tab_strip(p: &Painter, strip: Rect, pal: &Palette) {
    p.rect_filled(strip, 0.0, pal.strip_bg);
    p.hline(strip.x_range(), strip.max.y - 0.5, Stroke::new(1.0_f32, pal.card_border));
}

/// The active tab of a strip: it opens into the surface below, with rounded upper corners and
/// curved shoulders. Tabs at the start of the strip have no left shoulder.
pub fn connected_tab(p: &Painter, strip: Rect, r: Rect, fill: Color32, pal: &Palette) {
    use eframe::egui::{epaint::Mesh, CornerRadius, Shape};
    let first = r.min.x <= strip.min.x + 1.0;
    let (top, bottom) = (strip.min.y, strip.max.y);
    let cap = RADIUS_MEDIUM as f32 + 1.0;
    let body = Rect::from_min_max(pos2(if first { strip.min.x } else { r.min.x }, top), pos2(r.max.x, bottom));
    let nw = if first { 0 } else { cap as u8 };
    p.rect_filled(body, CornerRadius { nw, ne: cap as u8, sw: 0, se: 0 }, fill);
    // A quarter turn from the strip's floor up to the tab's side.
    let arc = |side: f32, x: f32| -> Vec<Pos2> {
        let c = pos2(x + side * cap, bottom - 0.5 - cap);
        (0..=8)
            .map(|i| {
                let a = i as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
                pos2(c.x - side * a.sin() * cap, c.y + a.cos() * cap)
            })
            .collect()
    };
    let shoulder = |pts: &[Pos2], corner: Pos2| {
        let mut m = Mesh::default();
        m.colored_vertex(corner, fill);
        for q in pts {
            m.colored_vertex(*q, fill);
        }
        for i in 1..pts.len() as u32 {
            m.add_triangle(0, i, i + 1);
        }
        p.add(Shape::mesh(m));
    };
    let stroke = Stroke::new(1.0_f32, pal.card_border);
    let mut line: Vec<Pos2> = Vec::new();
    let round = |c: Pos2, from: f32| {
        (0..=6).map(move |i| {
            let a = from + i as f32 / 6.0 * std::f32::consts::FRAC_PI_2;
            pos2(c.x + a.cos() * cap, c.y + a.sin() * cap)
        })
    };
    let (x0, x1, y0) = (body.min.x + 0.5, body.max.x - 0.5, top + 0.5);
    if !first {
        let left = arc(-1.0, x0);
        shoulder(&left, pos2(x0 + 0.5, bottom));
        line.extend(left);
        line.extend(round(pos2(x0 + cap, y0 + cap), std::f32::consts::PI));
    }
    line.extend(round(pos2(x1 - cap, y0 + cap), -std::f32::consts::FRAC_PI_2));
    let mut right = arc(1.0, x1);
    shoulder(&right, pos2(x1 - 0.5, bottom));
    right.reverse();
    line.extend(right);
    p.add(Shape::line(line, stroke));
}

/// A keyboard shortcut drawn as VS Code's key caps (`Ctrl` `P`), right-aligned at `right`.
/// Returns the width used.
pub fn kbd(p: &Painter, right: Pos2, keys: &str, pal: &Palette) -> f32 {
    let mut x = right.x;
    for (ci, chord) in keys.split(' ').filter(|s| !s.is_empty()).rev().enumerate() {
        if ci > 0 {
            x -= 6.0;
        }
        for (k, part) in chord.split('+').filter(|s| !s.is_empty()).rev().enumerate() {
            if k > 0 {
                let g = p.layout_no_wrap("+".into(), FontId::proportional(SMALL_FONT), pal.key_fg);
                x -= g.size().x;
                p.galley(pos2(x, right.y - g.size().y / 2.0), g, pal.key_fg);
                x -= 2.0;
            }
            let g = p.layout_no_wrap(part.to_string(), FontId::proportional(SMALL_FONT), pal.key_fg);
            let w = (g.size().x + 10.0).max(18.0);
            let r = Rect::from_min_size(pos2(x - w, right.y - 9.0), vec2(w, 18.0));
            p.rect(r, 3.0, pal.key_bg, Stroke::new(1.0_f32, pal.key_border), StrokeKind::Inside);
            p.galley(r.center() - g.size() / 2.0, g, pal.key_fg);
            x -= w + 2.0;
        }
    }
    right.x - x
}

/// The room `kbd` takes for these keys.
pub fn kbd_width(p: &Painter, keys: &str) -> f32 {
    let w = |t: &str| p.layout_no_wrap(t.to_string(), FontId::proportional(SMALL_FONT), Color32::WHITE).size().x;
    let mut x = 0.0;
    for (ci, chord) in keys.split(' ').filter(|s| !s.is_empty()).enumerate() {
        x += if ci > 0 { 6.0 } else { 0.0 };
        for (k, part) in chord.split('+').filter(|s| !s.is_empty()).enumerate() {
            x += if k > 0 { w("+") + 2.0 } else { 0.0 };
            x += (w(part) + 10.0).max(18.0) + 2.0;
        }
    }
    x
}

/// The palette in use, for widgets drawn far from the workbench.
pub fn of(ctx: &eframe::egui::Context) -> std::sync::Arc<Palette> {
    ctx.data(|d| d.get_temp(palette_id())).unwrap_or_else(|| std::sync::Arc::new(Palette::from_theme(&rustide_extensions::theme::Theme::default_dark())))
}

fn palette_id() -> eframe::egui::Id {
    eframe::egui::Id::new("rustide-palette")
}

pub fn publish(ctx: &eframe::egui::Context, pal: &Palette) {
    ctx.data_mut(|d| d.insert_temp(palette_id(), std::sync::Arc::new(pal.clone())));
}

/// A row of a menu: label at the left, shortcut at the right, filled under the mouse.
pub fn menu_item(ui: &mut eframe::egui::Ui, label: &str, key: &str) -> eframe::egui::Response {
    use eframe::egui::{Sense, WidgetType};
    let pal = of(ui.ctx());
    let g = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(UI_FONT), pal.fg);
    let k = ui.painter().layout_no_wrap(key.to_string(), FontId::proportional(LABEL_FONT), pal.desc);
    let need = 26.0 + g.size().x + if key.is_empty() { 26.0 } else { 40.0 + k.size().x + 16.0 };
    let w = if ui.is_sizing_pass() { need.max(180.0) } else { ui.available_width().max(need) };
    let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
    super::a11y::name(&resp, WidgetType::Button, label);
    let (mut fg, mut dim) = (pal.fg, pal.desc);
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r, RADIUS_SMALL, pal.menu_sel);
        // A strong selection color brings its own text color.
        if pal.menu_sel.a() > 200 {
            (fg, dim) = (pal.quick_focus_fg, pal.quick_focus_fg);
        }
    }
    let y = r.center().y;
    ui.painter().galley_with_override_text_color(pos2(r.min.x + 26.0, y - g.size().y / 2.0), g, fg);
    ui.painter().galley_with_override_text_color(pos2(r.max.x - 16.0 - k.size().x, y - k.size().y / 2.0), k, dim);
    resp
}

/// A filled button; the main one of a form or dialog, or a secondary one.
pub fn button(ui: &mut eframe::egui::Ui, text: &str, main: bool, width: Option<f32>) -> eframe::egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(UI_FONT), Color32::WHITE);
    let w = width.unwrap_or(g.size().x + 24.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, 26.0), eframe::egui::Sense::click());
    super::a11y::name(&resp, eframe::egui::WidgetType::Button, split_icon(text).1);
    button_at(ui.painter(), r, &resp, text, main);
    resp
}

/// The look of `button`, for one placed by hand.
pub fn button_at(p: &Painter, r: Rect, resp: &eframe::egui::Response, text: &str, main: bool) {
    let pal = of(p.ctx());
    let (fg, bg) = match (main, resp.hovered()) {
        (true, false) => (pal.button_fg, pal.button_bg),
        (true, true) => (pal.button_fg, pal.button_hover),
        (false, false) => (pal.button2_fg, pal.button2_bg),
        (false, true) => (pal.button2_fg, pal.button2_hover),
    };
    p.rect_filled(r, RADIUS_SMALL, bg);
    if !main {
        p.rect_stroke(r, RADIUS_SMALL, Stroke::new(1.0_f32, pal.button2_border), StrokeKind::Inside);
    }
    if resp.has_focus() {
        p.rect_stroke(r.expand(2.0), RADIUS_SMALL + 2, Stroke::new(1.0_f32, pal.focus), StrokeKind::Inside);
    }
    let (icon, text) = split_icon(text);
    let room = if icon.is_some() { 20.0 } else { 0.0 };
    let font = FontId::proportional(if r.height() < 20.0 { SMALL_FONT } else { UI_FONT });
    let mut job = eframe::egui::text::LayoutJob::simple_singleline(text.to_string(), font, fg);
    job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(r.width() - 8.0 - room);
    let g = p.layout_job(job);
    let x = r.center().x - (g.size().x + room) / 2.0;
    if let Some(i) = icon {
        super::icons::paint_named(p, Rect::from_center_size(pos2(x + 8.0, r.center().y), vec2(16.0, 16.0)), i, fg);
    }
    p.galley(pos2(x + room, r.center().y - g.size().y / 2.0), g, fg);
}

/// A check box with the measures and the theme colors of VS Code's.
pub fn checkbox(ui: &mut eframe::egui::Ui, pal: &Palette, on: &mut bool, label: &str) -> eframe::egui::Response {
    ui.scope(|ui| {
        let s = ui.spacing_mut();
        (s.icon_width, s.icon_width_inner) = (18.0, 12.0);
        let w = &mut ui.visuals_mut().widgets;
        for v in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            v.bg_fill = pal.check_bg;
            v.bg_stroke = eframe::egui::Stroke::new(1.0_f32, pal.check_border);
        }
        ui.checkbox(on, label)
    })
    .inner
}

/// The arrow of a list that opens, in place of egui's triangle.
pub fn combo_arrow(ui: &eframe::egui::Ui, r: Rect, _: &eframe::egui::style::WidgetVisuals, _: bool, _: eframe::egui::AboveOrBelow) {
    let at = Rect::from_center_size(r.center(), vec2(16.0, 16.0));
    super::icons::paint_named(ui.painter(), at, "chevron-down", of(ui.ctx()).icon_fg);
}

/// Where the small button of a list row goes, at the right of `at`.
pub fn small_button(p: &Painter, at: Rect, text: &str) -> Rect {
    let w = p.layout_no_wrap(text.to_string(), FontId::proportional(SMALL_FONT), Color32::WHITE).size().x + 12.0;
    Rect::from_min_size(pos2(at.max.x - w, at.center().y - 9.0), vec2(w, 18.0))
}

/// `$(check) Commit` as its icon and its text.
fn split_icon(text: &str) -> (Option<&str>, &str) {
    match text.strip_prefix("$(").and_then(|t| t.split_once(')')) {
        Some((icon, rest)) => (Some(icon), rest.trim_start()),
        None => (None, text),
    }
}

/// An option inside a text field, such as matching case: its icon, name and state.
pub type Toggle<'a> = (super::icons::Icon, &'static str, &'a mut bool);

/// A text field with its options inside it, at the right.
pub fn input(ui: &mut eframe::egui::Ui, text: &mut String, hint: &str, id: eframe::egui::Id, width: f32, toggles: &mut [Toggle]) -> eframe::egui::Response {
    use super::a11y::Named;
    use eframe::egui::{Margin, RichText, Sense, Shape, TextEdit, UiBuilder};
    let pal = of(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(width.max(40.0), 26.0), Sense::hover());
    let back = ui.painter().add(Shape::Noop);
    let left = r.max.x - 3.0 - toggles.len() as f32 * 22.0;
    let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(r.min, pos2(left, r.max.y))));
    let te = c.add_sized(
        vec2(left - r.min.x, 26.0),
        TextEdit::singleline(text)
            .id(id)
            .frame(false)
            .margin(Margin::symmetric(7, 4))
            .vertical_align(eframe::egui::Align::Center)
            .text_color(pal.input_fg)
            .hint_text(RichText::new(hint).color(pal.placeholder)),
    );
    super::a11y::text_field(&te, hint, text);
    let line = if te.has_focus() { pal.focus } else { pal.input_border };
    let shape = eframe::egui::epaint::RectShape::new(r, RADIUS_SMALL, pal.input_bg, Stroke::new(1.0_f32, line), StrokeKind::Inside);
    ui.painter().set(back, shape);
    for (k, (icon, tip, on)) in toggles.iter_mut().enumerate() {
        let b = Rect::from_center_size(pos2(left + 11.0 + k as f32 * 22.0, r.center().y), vec2(20.0, 20.0));
        let resp = ui.interact(b, id.with(k), Sense::click()).on_hover_text(*tip).named(*tip);
        if resp.clicked() {
            **on = !**on;
        }
        if **on {
            ui.painter().rect(b, 3.0, pal.option_bg, Stroke::new(1.0_f32, pal.option_border), StrokeKind::Inside);
        } else if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(b, 3.0, pal.surface);
        }
        super::icons::small(ui.painter(), b.center(), *icon, if **on { pal.option_fg } else { pal.icon_fg });
    }
    te
}

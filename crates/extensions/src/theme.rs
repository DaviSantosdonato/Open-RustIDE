//! Color themes in VS Code's format: `colors` (workbench color ids), `tokenColors`
//! (TextMate scope rules) and `include` (a base theme file, merged under this one).
//! VS Code's own current themes ship with the app (`themes/`, MIT, see themes/LICENSE.md) along
//! with three of the Open World palette; any theme file of an extension loads the same way.

use rustide_config::jsonc;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

pub type Rgba = [u8; 4];

#[derive(Clone, Debug)]
pub struct TokenRule {
    pub scopes: Vec<String>,
    pub foreground: Option<Rgba>,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: String,
    pub dark: bool,
    pub colors: HashMap<String, Rgba>,
    pub rules: Vec<TokenRule>,
    /// Scope paths already looked up, with the index of their rule.
    seen: std::cell::RefCell<HashMap<String, Option<usize>>>,
}

pub fn parse_hex(s: &str) -> Option<Rgba> {
    let h = s.strip_prefix('#').filter(|h| h.is_ascii())?;
    let p = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).ok();
    match h.len() {
        3 => Some([p(0, 1)? * 17, p(1, 1)? * 17, p(2, 1)? * 17, 255]),
        4 => Some([p(0, 1)? * 17, p(1, 1)? * 17, p(2, 1)? * 17, p(3, 1)? * 17]),
        6 => Some([p(0, 2)?, p(2, 2)?, p(4, 2)?, 255]),
        8 => Some([p(0, 2)?, p(2, 2)?, p(4, 2)?, p(6, 2)?]),
        _ => None,
    }
}

/// The themes that ship with the app, in the order the picker shows them.
pub const BUILTIN: [&str; 7] = ["Dark 2026", "Light 2026", "Dark Modern", "Light Modern", "Open World Escuro", "Open World Claro", "Open World Meia-noite"];

impl Theme {
    pub fn color(&self, key: &str) -> Option<Rgba> {
        self.colors.get(key).copied()
    }

    /// The first color found among `keys`, else `fallback`.
    pub fn pick(&self, keys: &[&str], fallback: Rgba) -> Rgba {
        keys.iter().find_map(|k| self.color(k)).unwrap_or(fallback)
    }

    /// The rule that colors a token, given its scope path, outermost first (`source.rs string.x`).
    /// As in VS Code: the innermost scope some rule names wins; among its rules the most specific,
    /// then the one asking for more parents, then the later. Answers are remembered.
    pub fn token_style(&self, scope: &str) -> Option<&TokenRule> {
        if let Some(i) = self.seen.borrow().get(scope) {
            return i.and_then(|i| self.rules.get(i));
        }
        let found = self.find_rule(scope);
        let mut seen = self.seen.borrow_mut();
        if seen.len() > 20_000 {
            seen.clear();
        }
        seen.insert(scope.to_string(), found);
        found.and_then(|i| self.rules.get(i))
    }

    fn find_rule(&self, scope: &str) -> Option<usize> {
        fn covers(rule: &str, scope: &str) -> bool {
            scope.strip_prefix(rule).is_some_and(|r| r.is_empty() || r.starts_with('.'))
        }
        let path: Vec<&str> = scope.split(' ').collect();
        for depth in (0..path.len()).rev() {
            let mut best: Option<((usize, usize), usize)> = None;
            for (i, r) in self.rules.iter().enumerate().filter(|(_, r)| r.foreground.is_some()) {
                for s in &r.scopes {
                    let mut parts = s.split_whitespace().rev().filter(|p| *p != ">");
                    let Some(last) = parts.next().filter(|l| covers(l, path[depth])) else { continue };
                    let mut above = path[..depth].iter().rev();
                    let mut parents = 0;
                    let all = parts.all(|p| {
                        parents += p.len() + 1;
                        above.any(|a| covers(p, a))
                    });
                    let weight = (last.len(), parents);
                    if all && best.is_none_or(|(w, _)| weight >= w) {
                        best = Some((weight, i));
                    }
                }
            }
            if let Some((_, i)) = best {
                return Some(i);
            }
        }
        None
    }

    pub fn load_file(path: &Path, name: &str, ui_theme: &str) -> Result<Theme, String> {
        let mut t = Theme { name: name.to_string(), dark: ui_theme != "vs", colors: HashMap::new(), rules: Vec::new(), seen: Default::default() };
        t.merge_file(path, 0)?;
        Ok(t)
    }

    fn merge_file(&mut self, path: &Path, depth: usize) -> Result<(), String> {
        if depth > 8 {
            return Err("theme include chain too deep".into());
        }
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let v = jsonc::parse(&text)?;
        if let Some(inc) = v["include"].as_str() {
            if let Some(dir) = path.parent() {
                self.merge_file(&dir.join(inc), depth + 1)?;
            }
        }
        self.merge_value(&v);
        Ok(())
    }

    pub fn merge_value(&mut self, v: &Value) {
        self.seen.borrow_mut().clear();
        if let Some(type_) = v["type"].as_str() {
            self.dark = type_ != "light" && type_ != "hcLight";
        }
        if let Some(c) = v["colors"].as_object() {
            for (k, val) in c {
                if let Some(rgba) = val.as_str().and_then(parse_hex) {
                    self.colors.insert(k.clone(), rgba);
                }
            }
        }
        if let Some(rules) = v["tokenColors"].as_array() {
            for r in rules {
                let scopes: Vec<String> = match &r["scope"] {
                    Value::String(s) => s.split(',').map(|x| x.trim().to_string()).collect(),
                    Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                    _ => vec![String::new()],
                };
                let st = r["settings"]["fontStyle"].as_str().unwrap_or("");
                self.rules.push(TokenRule {
                    scopes,
                    foreground: r["settings"]["foreground"].as_str().and_then(parse_hex),
                    bold: st.contains("bold"),
                    italic: st.contains("italic"),
                });
            }
        }
    }

    fn from_palette(name: &str, dark: bool, colors: &[(&str, &str)], tokens: &[(&str, &str)]) -> Theme {
        let mut t = Theme { name: name.into(), dark, colors: HashMap::new(), rules: Vec::new(), seen: Default::default() };
        for (k, v) in colors {
            if let Some(c) = parse_hex(v) {
                t.colors.insert(k.to_string(), c);
            }
        }
        for (scopes, fg) in tokens {
            t.rules.push(TokenRule {
                scopes: scopes.split(',').map(|s| s.trim().to_string()).collect(),
                foreground: parse_hex(fg),
                bold: false,
                italic: false,
            });
        }
        t
    }

    /// Rules for the finer scopes TextMate grammars give, in the colors the palette already has
    /// plus five more: plain text, escapes, regular expressions, constants and quiet marks.
    fn with_grammar_scopes(mut self, [plain, escape, regexp, constant, quiet]: [&str; 5]) -> Theme {
        let of = |t: &Theme, s: &str| t.token_style(s).and_then(|r| r.foreground);
        let own = |s: &str| of(&self, s);
        let more: [(Option<Rgba>, &str); 13] = [
            (
                parse_hex(plain),
                "keyword.operator,punctuation.separator,punctuation.terminator,punctuation.section,punctuation.accessor,\
                 punctuation.brackets,punctuation.squarebracket,punctuation.curlybrace,meta.brace,meta.template.expression,meta.embedded,\
                 string.unquoted.argument,string.unquoted.plain.out.yaml",
            ),
            (
                own("keyword"),
                "storage,constant.character,constant.other.color,variable.language,meta.preprocessor,keyword.operator.new,\
                 keyword.operator.expression,keyword.operator.cast,keyword.operator.sizeof,keyword.operator.logical.python,\
                 punctuation.definition.template-expression,punctuation.section.embedded,punctuation.definition.list.begin.markdown",
            ),
            (own("keyword.control"), "keyword.operator.delete,keyword.other.using,keyword.other.operator,entity.name.operator"),
            (own("entity.name.function"), "support.function,variable.function,entity.name.command,entity.other.attribute-name.id"),
            (
                own("entity.name.type"),
                "support.class,support.type,entity.name.class,entity.name.namespace,entity.name.scope-resolution,entity.other.inherited-class,\
                 storage.type.cs,storage.type.java,storage.type.generic,storage.type.annotation,storage.type.numeric.go,storage.type.string.go",
            ),
            (own("entity.name.tag"), "markup.underline.link,punctuation.definition.heading"),
            (own("variable"), "entity.other.attribute-name,support.variable,constant.other.placeholder,meta.object-literal.key,entity.name.variable"),
            (own("string"), "support.constant.property-value,support.constant.font-name,support.constant.color,markup.inline.raw,markup.deleted"),
            (own("constant.numeric"), "keyword.other.unit,keyword.operator.plus.exponent,keyword.operator.minus.exponent,markup.inserted"),
            (own("comment"), "punctuation.definition.quote.begin.markdown"),
            (
                parse_hex(escape),
                "constant.character.escape,entity.name.tag.css,entity.name.tag.less,entity.name.tag.scss,entity.other.attribute-name.class.css,\
                 entity.other.attribute-name.class.mixin,entity.other.attribute-name.pseudo-class,entity.other.attribute-name.pseudo-element",
            ),
            (parse_hex(regexp), "string.regexp,constant.regexp,invalid"),
            (parse_hex(constant), "variable.other.constant,variable.other.enummember,constant.other"),
        ];
        for (foreground, scopes) in more.into_iter().chain([(parse_hex(quiet), "punctuation.definition.tag")]) {
            self.rules.push(TokenRule { scopes: scopes.split(',').map(|s| s.trim().to_string()).collect(), foreground, bold: false, italic: false });
        }
        for (scope, bold, italic) in [("markup.bold", true, false), ("markup.italic", false, true)] {
            self.rules.push(TokenRule { scopes: vec![scope.into()], foreground: parse_hex(plain), bold, italic });
        }
        self.seen.borrow_mut().clear();
        self
    }

    /// A theme that ships with the app, by any of the names it has had.
    pub fn builtin(name: &str) -> Option<Theme> {
        let file = |name: &str, text: &str| {
            let mut t = Theme { name: name.into(), dark: true, colors: HashMap::new(), rules: Vec::new(), seen: Default::default() };
            t.merge_value(&jsonc::parse(text).unwrap_or_default());
            t
        };
        Some(match name {
            "Dark 2026" | "" => file("Dark 2026", include_str!("../themes/dark_2026.json")),
            "Light 2026" => file("Light 2026", include_str!("../themes/light_2026.json")),
            "Dark Modern" | "Default Dark Modern" => file("Dark Modern", include_str!("../themes/dark_modern.json")),
            "Light Modern" | "Default Light Modern" => file("Light Modern", include_str!("../themes/light_modern.json")),
            "Open World Escuro" => Theme::default_dark(),
            "Open World Claro" => Theme::default_light(),
            "Open World Meia-noite" => Theme::default_midnight(),
            _ => return None,
        })
    }

    /// The dark theme of the Open World palette (Open-Build `brand/tokens.json`).
    pub fn default_dark() -> Theme {
        Theme::from_palette(
            "Open World Escuro",
            true,
            &[
                ("openWorld.accentInk", "#6EA2F7"),
                ("openWorld.surface", "#2A2A2A"),
                ("openWorld.windowBackground", "#111111"),
                ("openWorld.accent", "#4287F5"),
                ("openWorld.cardBorder", "#2B2B2B"),
                ("openWorld.accentSubtle", "#1D3658"),
                ("foreground", "#B3B8C2"),
                ("focusBorder", "#4287F599"),
                ("editor.background", "#1C1C1C"),
                ("editor.foreground", "#D4D4D4"),
                ("editorLineNumber.foreground", "#6E7681"),
                ("editorLineNumber.activeForeground", "#B3B8C2"),
                ("editor.selectionBackground", "#1D3658"),
                ("editor.lineHighlightBackground", "#242424"),
                ("editor.findMatchBackground", "#44341D"),
                ("editor.findMatchHighlightBackground", "#44341D99"),
                ("editorCursor.foreground", "#4287F5"),
                ("editorWhitespace.foreground", "#333333"),
                ("editorIndentGuide.background1", "#404040"),
                ("editorWidget.background", "#202020"),
                ("editorWidget.border", "#333333"),
                ("editorError.foreground", "#F37C84"),
                ("editorWarning.foreground", "#F2B74A"),
                ("editorInfo.foreground", "#6EA2F7"),
                ("editorGutter.addedBackground", "#36C976"),
                ("editorGutter.modifiedBackground", "#4287F5"),
                ("editorGutter.deletedBackground", "#F05C66"),
                ("sideBar.background", "#181818"),
                ("sideBar.foreground", "#B3B8C2"),
                ("sideBarTitle.foreground", "#868C98"),
                ("sideBarSectionHeader.background", "#181818"),
                ("activityBar.background", "#111111"),
                ("activityBar.foreground", "#F2F4F7"),
                ("activityBar.inactiveForeground", "#868C98"),
                ("activityBar.activeBorder", "#4287F5"),
                ("activityBarBadge.background", "#1864DC"),
                ("statusBar.background", "#111111"),
                ("statusBar.foreground", "#868C98"),
                ("statusBar.debuggingBackground", "#1864DC"),
                ("statusBarItem.remoteBackground", "#1864DC"),
                ("statusBarItem.remoteForeground", "#FFFFFF"),
                ("titleBar.activeBackground", "#111111"),
                ("titleBar.activeForeground", "#B3B8C2"),
                ("tab.activeBackground", "#2A2A2A"),
                ("tab.inactiveBackground", "#1C1C1C"),
                ("tab.activeForeground", "#F2F4F7"),
                ("tab.inactiveForeground", "#868C98"),
                ("tab.activeBorderTop", "#4287F5"),
                ("tab.border", "#1C1C1C"),
                ("editorGroupHeader.tabsBackground", "#1C1C1C"),
                ("panel.background", "#1C1C1C"),
                ("panel.border", "#2B2B2B"),
                ("panelTitle.activeForeground", "#F2F4F7"),
                ("panelTitle.activeBorder", "#4287F5"),
                ("terminal.background", "#1C1C1C"),
                ("terminal.foreground", "#B3B8C2"),
                ("list.activeSelectionBackground", "#37373D"),
                ("list.hoverBackground", "#2A2A2A"),
                ("list.highlightForeground", "#6EA2F7"),
                ("input.background", "#1C1C1C"),
                ("input.border", "#333333"),
                ("input.foreground", "#F2F4F7"),
                ("quickInput.background", "#202020"),
                ("button.background", "#1864DC"),
                ("button.foreground", "#FFFFFF"),
                ("badge.background", "#1864DC"),
                ("badge.foreground", "#FFFFFF"),
                ("descriptionForeground", "#868C98"),
                ("scrollbarSlider.background", "#5A5A5A80"),
                ("gitDecoration.modifiedResourceForeground", "#F2B74A"),
                ("gitDecoration.untrackedResourceForeground", "#36C976"),
                ("gitDecoration.deletedResourceForeground", "#F37C84"),
                ("gitDecoration.addedResourceForeground", "#36C976"),
                ("minimap.background", "#1C1C1C"),
                ("debugIcon.breakpointForeground", "#F05C66"),
                ("editor.stackFrameHighlightBackground", "#44341D"),
            ],
            &[
                ("comment", "#6A9955"),
                ("string", "#CE9178"),
                ("constant.numeric", "#B5CEA8"),
                ("constant.language", "#569CD6"),
                ("keyword", "#569CD6"),
                ("keyword.control", "#C586C0"),
                ("storage.type", "#569CD6"),
                ("entity.name.function", "#DCDCAA"),
                ("entity.name.type", "#4EC9B0"),
                ("entity.name.tag", "#6EA2F7"),
                ("variable", "#9CDCFE"),
                ("support.type.property-name", "#9CDCFE"),
                ("markup.heading", "#6EA2F7"),
                ("entity.name.macro", "#DCDCAA"),
            ],
        )
        .with_grammar_scopes(["#D4D4D4", "#D7BA7D", "#D16969", "#4FC1FF", "#808893"])
    }

    /// The dark theme on true black, for OLED screens and dark rooms.
    pub fn default_midnight() -> Theme {
        let mut t = Theme::default_dark();
        t.name = "Open World Meia-noite".into();
        for (k, v) in [
            ("openWorld.windowBackground", "#000000"),
            ("openWorld.surface", "#1B1F27"),
            ("openWorld.cardBorder", "#1D222B"),
            ("openWorld.accentSubtle", "#16294A"),
            ("titleBar.activeBackground", "#000000"),
            ("activityBar.background", "#000000"),
            ("statusBar.background", "#000000"),
            ("editor.background", "#07090D"),
            ("tab.activeBackground", "#171B23"),
            ("editorGroupHeader.tabsBackground", "#07090D"),
            ("sideBar.background", "#07090D"),
            ("panel.background", "#07090D"),
            ("terminal.background", "#07090D"),
            ("minimap.background", "#07090D"),
            ("editor.lineHighlightBackground", "#10141B"),
            ("editor.selectionBackground", "#1B3563"),
            ("editorIndentGuide.background1", "#252B36"),
            ("editorWidget.background", "#0E1117"),
            ("editorWidget.border", "#262C37"),
            ("quickInput.background", "#0E1117"),
            ("input.background", "#12161E"),
            ("list.activeSelectionBackground", "#16294A"),
            ("list.hoverBackground", "#141922"),
        ] {
            t.colors.insert(k.into(), parse_hex(v).unwrap());
        }
        t
    }

    /// The Open World palette, light variant.
    pub fn default_light() -> Theme {
        Theme::from_palette(
            "Open World Claro",
            false,
            &[
                ("openWorld.accentInk", "#0C61E9"),
                ("openWorld.surface", "#ECEEF2"),
                ("openWorld.windowBackground", "#E6E9EE"),
                ("openWorld.accent", "#0C61E9"),
                ("openWorld.cardBorder", "#D6DAE1"),
                ("openWorld.accentSubtle", "#DCE8FC"),
                ("foreground", "#596273"),
                ("focusBorder", "#4287F599"),
                ("editor.background", "#FFFFFF"),
                ("editor.foreground", "#161A22"),
                ("editorLineNumber.foreground", "#A3ABB8"),
                ("editorLineNumber.activeForeground", "#596273"),
                ("editor.selectionBackground", "#E6EFFF"),
                ("editor.lineHighlightBackground", "#F5F7FA"),
                ("editor.findMatchBackground", "#FFF4DB"),
                ("editor.findMatchHighlightBackground", "#FFF4DB99"),
                ("editorCursor.foreground", "#4287F5"),
                ("editorWhitespace.foreground", "#E3E7ED"),
                ("editorIndentGuide.background1", "#E3E7ED"),
                ("editorWidget.background", "#FFFFFF"),
                ("editorWidget.border", "#E3E7ED"),
                ("editorError.foreground", "#C9131F"),
                ("editorWarning.foreground", "#8F600A"),
                ("editorInfo.foreground", "#0C61E9"),
                ("editorGutter.addedBackground", "#36C976"),
                ("editorGutter.modifiedBackground", "#4287F5"),
                ("editorGutter.deletedBackground", "#F05C66"),
                ("sideBar.background", "#F7F8FA"),
                ("sideBar.foreground", "#596273"),
                ("sideBarTitle.foreground", "#7B8493"),
                ("sideBarSectionHeader.background", "#F7F8FA"),
                ("activityBar.background", "#E6E9EE"),
                ("activityBar.foreground", "#161A22"),
                ("activityBar.inactiveForeground", "#7B8493"),
                ("activityBar.activeBorder", "#4287F5"),
                ("activityBarBadge.background", "#1864DC"),
                ("statusBar.background", "#E6E9EE"),
                ("statusBar.foreground", "#7B8493"),
                ("statusBar.debuggingBackground", "#1864DC"),
                ("statusBarItem.remoteBackground", "#1864DC"),
                ("statusBarItem.remoteForeground", "#FFFFFF"),
                ("titleBar.activeBackground", "#E6E9EE"),
                ("titleBar.activeForeground", "#596273"),
                ("tab.activeBackground", "#ECEEF2"),
                ("tab.inactiveBackground", "#FFFFFF"),
                ("tab.activeForeground", "#161A22"),
                ("tab.inactiveForeground", "#7B8493"),
                ("tab.activeBorderTop", "#4287F5"),
                ("tab.border", "#FFFFFF"),
                ("editorGroupHeader.tabsBackground", "#FFFFFF"),
                ("panel.background", "#FFFFFF"),
                ("panel.border", "#D6DAE1"),
                ("panelTitle.activeForeground", "#161A22"),
                ("panelTitle.activeBorder", "#4287F5"),
                ("terminal.background", "#FFFFFF"),
                ("terminal.foreground", "#596273"),
                ("list.activeSelectionBackground", "#DCE8FC"),
                ("list.hoverBackground", "#ECEEF2"),
                ("list.highlightForeground", "#0C61E9"),
                ("input.background", "#F7F8FA"),
                ("input.border", "#E3E7ED"),
                ("input.foreground", "#161A22"),
                ("quickInput.background", "#FFFFFF"),
                ("button.background", "#1864DC"),
                ("button.foreground", "#FFFFFF"),
                ("badge.background", "#1864DC"),
                ("badge.foreground", "#FFFFFF"),
                ("descriptionForeground", "#7B8493"),
                ("scrollbarSlider.background", "#C7CFDB99"),
                ("gitDecoration.modifiedResourceForeground", "#8F600A"),
                ("gitDecoration.untrackedResourceForeground", "#207947"),
                ("gitDecoration.deletedResourceForeground", "#C9131F"),
                ("gitDecoration.addedResourceForeground", "#207947"),
                ("minimap.background", "#FFFFFF"),
                ("debugIcon.breakpointForeground", "#F05C66"),
                ("editor.stackFrameHighlightBackground", "#FFF4DB"),
            ],
            &[
                ("comment", "#7B8493"),
                ("string", "#207947"),
                ("constant.numeric", "#F67D2C"),
                ("constant.language", "#0C61E9"),
                ("keyword", "#0C61E9"),
                ("keyword.control", "#7D4ED0"),
                ("storage.type", "#0C61E9"),
                ("entity.name.function", "#8F600A"),
                ("entity.name.type", "#1595D1"),
                ("entity.name.tag", "#0C61E9"),
                ("variable", "#161A22"),
                ("support.type.property-name", "#1557B8"),
                ("markup.heading", "#0C61E9"),
                ("entity.name.macro", "#7D4ED0"),
            ],
        )
        .with_grammar_scopes(["#3B4252", "#A85B00", "#B3261E", "#0A6FB8", "#7B8493"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scopes() {
        let t = Theme::default_dark();
        assert_eq!(t.token_style("keyword.control.rust").unwrap().foreground, parse_hex("#C586C0"));
        assert_eq!(t.token_style("keyword.other").unwrap().foreground, parse_hex("#569CD6"));
        // Scope paths: the innermost named scope, rules with parents, and falling back outwards.
        let mut t = Theme::default_dark();
        t.merge_value(&serde_json::json!({"tokenColors": [
            {"scope": "string", "settings": {"foreground": "#010101"}},
            {"scope": ["meta.tag string", "x"], "settings": {"foreground": "#020202"}},
            {"scope": "string.quoted.html", "settings": {"foreground": "#030303"}}]}));
        let fg = |s: &str| t.token_style(s).and_then(|r| r.foreground).map(|c| c[0]);
        assert_eq!(fg("source.a string.quoted.a unknown.b"), Some(1));
        assert_eq!(fg("text.h meta.tag.h string.quoted.a"), Some(2));
        assert_eq!(fg("text.h meta.tag.h string.quoted.html"), Some(3));
        assert_eq!(fg("source.a stringy"), None);
        assert_eq!(parse_hex("#3994BCB3"), Some([0x39, 0x94, 0xBC, 0xB3]));
    }
}

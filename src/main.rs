#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! IronPad — a crisp, fast notepad for Windows with genuine Persian/RTL support.
//!
//! The chrome (toolbar, tabs, find bar, status bar, gutter) is egui 0.31;
//! the text area is the native Win32 RichEdit control (`RICHEDIT50W`), because
//! egui 0.31 cannot shape or order RTL text (Persian/Arabic). The OS control
//! gives us Uniscribe shaping, bidi, RTL paragraphs, IME, native undo/redo —
//! and `EM_SETCHARFORMAT` / `EM_FORMATRANGE` give us theme-aware syntax
//! highlighting and crisp RTL PDF export.
//!
//! egui is pinned to 0.31 on purpose: 0.35+ ships a new renderer (vello) that
//! wedges the OpenGL driver on this machine.

mod doc;
mod pdfread;
mod pres_forms;
mod shape;
mod win_edit;

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Color, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;
use win_edit::Edit;

const HIGHLIGHT_DELAY: Duration = Duration::from_millis(220);
const DEFAULT_FONT_PT: i32 = 15;
const ICON_128_RGBA: &[u8] = include_bytes!("../assets/icon_128.rgba");

fn main() -> eframe::Result<()> {
    let icon = egui::IconData {
        rgba: ICON_128_RGBA.to_vec(),
        width: 128,
        height: 128,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("IronPad")
            .with_icon(icon)
            .with_inner_size([1020.0, 680.0])
            .with_min_inner_size([560.0, 360.0]),
        ..Default::default()
    };
    let startup_files: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    eframe::run_native(
        "IronPad",
        options,
        Box::new(move |cc| {
            let mut app = IronPad::new(cc);
            for path in startup_files {
                app.open_path(path);
            }
            if app.tabs.is_empty() {
                app.tabs.push(Tab::default());
                app.active = 0;
            }
            Ok(Box::new(app))
        }),
    )
}

#[derive(Default)]
struct Tab {
    path: Option<PathBuf>,
    text: String,
    dirty: bool,
    rtl: bool,
    /// Used so we avoid calling `set_text` redundantly when already synced.
    cursor: (i32, i32),
}

impl Tab {
    fn label(&self) -> String {
        let name = self
            .path
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into());
        format!("{name}{}", if self.dirty { " *" } else { "" })
    }

    fn syntax_label(&self) -> &'static str {
        match self
            .path
            .as_deref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("rs") => "Rust",
            Some("py") => "Python",
            Some("js") | Some("mjs") => "JavaScript",
            Some("ts") | Some("tsx") => "TypeScript",
            Some("json") => "JSON",
            Some("toml") => "TOML",
            Some("yaml") | Some("yml") => "YAML",
            Some("md") => "Markdown",
            Some("html") | Some("htm") => "HTML",
            Some("css") => "CSS",
            Some("c") | Some("h") => "C",
            Some("cpp") | Some("cc") | Some("hpp") => "C++",
            Some("kt") | Some("kts") => "Kotlin",
            Some("java") => "Java",
            Some("sh") | Some("bash") => "Shell",
            Some("ps1") => "PowerShell",
            Some("xml") => "XML",
            Some("sql") => "SQL",
            _ => "Plain Text",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Theme {
    Dark,
    Light,
    Sepia,
}

impl Theme {
    fn name(self) -> &'static str {
        match self {
            Theme::Dark => "Dark",
            Theme::Light => "Light",
            Theme::Sepia => "Sepia",
        }
    }

    fn is_dark(self) -> bool {
        self == Theme::Dark
    }

    fn syntect_theme(self) -> &'static str {
        match self {
            Theme::Dark => "base16-ocean.dark",
            Theme::Light => "InspiredGitHub",
            Theme::Sepia => "Solarized (light)",
        }
    }

    /// Win32 COLORREF (0x00BBGGRR) for (editor_bg, editor_fg, caption_bg, caption_fg).
    fn win32_colors(self) -> (u32, u32, u32, u32) {
        match self {
            // Editor #0F172A? Or rich slate charcoal #14171D with #E8EDF5 text (high contrast OLED-friendly)
            Theme::Dark => (0x001D_1714, 0x00F5_EDE8, 0x0024_1E1A, 0x00F5_EDE8),
            // Crisp Warm White #FCFDFE with deep slate #18202C text, toolbar/caption #EFF2F6
            Theme::Light => (0x00FE_FDFC, 0x002C_2018, 0x00F4_F0EC, 0x002C_2018),
            // Warm Paper #F6ECD9 with deep espresso #3D2E1E text, caption #EADBC3
            Theme::Sepia => (0x00D9_ECF6, 0x001E_2E3D, 0x00C3_DBEA, 0x001E_2E3D),
        }
    }

    fn editor_bg_egui(self) -> egui::Color32 {
        match self {
            Theme::Dark => egui::Color32::from_rgb(0x14, 0x17, 0x1D),
            Theme::Light => egui::Color32::from_rgb(0xFC, 0xFD, 0xFE),
            Theme::Sepia => egui::Color32::from_rgb(0xF6, 0xEC, 0xD9),
        }
    }

    fn chrome_bg(self) -> egui::Color32 {
        match self {
            Theme::Dark => egui::Color32::from_rgb(0x1A, 0x1E, 0x24),
            Theme::Light => egui::Color32::from_rgb(0xEC, 0xF0, 0xF4),
            Theme::Sepia => egui::Color32::from_rgb(0xEA, 0xDB, 0xC3),
        }
    }

    fn surface_bg(self) -> egui::Color32 {
        match self {
            Theme::Dark => egui::Color32::from_rgb(0x23, 0x28, 0x32),
            Theme::Light => egui::Color32::from_rgb(0xE0, 0xE6, 0xEE),
            Theme::Sepia => egui::Color32::from_rgb(0xDF, 0xCC, 0xAE),
        }
    }

    fn hover_bg(self) -> egui::Color32 {
        match self {
            Theme::Dark => egui::Color32::from_rgb(0x2C, 0x33, 0x40),
            Theme::Light => egui::Color32::from_rgb(0xD3, 0xDC, 0xE6),
            Theme::Sepia => egui::Color32::from_rgb(0xD4, 0xBE, 0x9B),
        }
    }

    fn border_color(self) -> egui::Color32 {
        match self {
            Theme::Dark => egui::Color32::from_rgb(0x2B, 0x31, 0x3C),
            Theme::Light => egui::Color32::from_rgb(0xCD, 0xD5, 0xDF),
            Theme::Sepia => egui::Color32::from_rgb(0xCE, 0xBA, 0x99),
        }
    }

    fn accent(self) -> egui::Color32 {
        match self {
            Theme::Dark => egui::Color32::from_rgb(0x22, 0xC5, 0x5E), // Run green
            Theme::Light => egui::Color32::from_rgb(0x0F, 0x76, 0x6E), // Deep teal
            Theme::Sepia => egui::Color32::from_rgb(0x9A, 0x5B, 0x13), // Warm amber
        }
    }

    fn accent_fg(self) -> egui::Color32 {
        match self {
            Theme::Dark => egui::Color32::from_rgb(0x07, 0x1E, 0x11),
            Theme::Light | Theme::Sepia => egui::Color32::WHITE,
        }
    }

    fn text_primary(self) -> egui::Color32 {
        match self {
            Theme::Dark => egui::Color32::from_rgb(0xE8, 0xED, 0xF5),
            Theme::Light => egui::Color32::from_rgb(0x18, 0x20, 0x2C),
            Theme::Sepia => egui::Color32::from_rgb(0x3D, 0x2E, 0x1E),
        }
    }

    fn text_muted(self) -> egui::Color32 {
        match self {
            Theme::Dark => egui::Color32::from_rgb(0x8D, 0x97, 0xA7),
            Theme::Light => egui::Color32::from_rgb(0x52, 0x60, 0x71),
            Theme::Sepia => egui::Color32::from_rgb(0x6E, 0x58, 0x42),
        }
    }

    /// (active_tab_fill, inactive_tab_fill, active_text, inactive_text, close_muted)
    fn tab_colors(
        self,
    ) -> (
        egui::Color32,
        egui::Color32,
        egui::Color32,
        egui::Color32,
        egui::Color32,
    ) {
        (
            self.editor_bg_egui(),
            self.surface_bg(),
            self.text_primary(),
            self.text_muted(),
            self.text_muted(),
        )
    }

    /// gutter background + line-number color
    fn gutter_colors(self) -> (egui::Color32, egui::Color32) {
        (self.chrome_bg(), self.text_muted())
    }

    fn apply_egui_visuals(self, ctx: &egui::Context) {
        let mut visuals = if self.is_dark() {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let chrome = self.chrome_bg();
        let surface = self.surface_bg();
        let hover = self.hover_bg();
        let border = self.border_color();
        let primary = self.text_primary();
        let muted = self.text_muted();
        let accent = self.accent();
        let accent_fg = self.accent_fg();

        visuals.dark_mode = self.is_dark();
        visuals.override_text_color = None;
        visuals.panel_fill = chrome;
        visuals.window_fill = chrome;
        visuals.faint_bg_color = surface;
        visuals.extreme_bg_color = self.editor_bg_egui();
        visuals.code_bg_color = surface;
        visuals.window_stroke = egui::Stroke::new(1.0_f32, border);
        visuals.selection.bg_fill = accent;
        visuals.selection.stroke = egui::Stroke::new(1.0_f32, accent_fg);

        visuals.widgets.noninteractive.bg_fill = chrome;
        visuals.widgets.noninteractive.weak_bg_fill = chrome;
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, border);
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, muted);
        visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(4);

        visuals.widgets.inactive.bg_fill = surface;
        visuals.widgets.inactive.weak_bg_fill = surface;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, border);
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, primary);
        visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(5);

        visuals.widgets.hovered.bg_fill = hover;
        visuals.widgets.hovered.weak_bg_fill = hover;
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, accent);
        visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.2_f32, primary);
        visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(5);

        visuals.widgets.active.bg_fill = accent;
        visuals.widgets.active.weak_bg_fill = accent;
        visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, accent);
        visuals.widgets.active.fg_stroke = egui::Stroke::new(1.5_f32, accent_fg);
        visuals.widgets.active.corner_radius = egui::CornerRadius::same(5);

        visuals.widgets.open.bg_fill = hover;
        visuals.widgets.open.weak_bg_fill = hover;
        visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, border);
        visuals.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, primary);

        ctx.set_visuals(visuals);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FontFamilyPref {
    CascadiaMono,
    Consolas,
    SegoeUi,
    Tahoma,
    Calibri,
    Times,
}

impl FontFamilyPref {
    const ALL: [FontFamilyPref; 6] = [
        FontFamilyPref::CascadiaMono,
        FontFamilyPref::Consolas,
        FontFamilyPref::SegoeUi,
        FontFamilyPref::Tahoma,
        FontFamilyPref::Calibri,
        FontFamilyPref::Times,
    ];
    fn face(self) -> &'static str {
        match self {
            FontFamilyPref::CascadiaMono => "Cascadia Mono",
            FontFamilyPref::Consolas => "Consolas",
            FontFamilyPref::SegoeUi => "Segoe UI",
            FontFamilyPref::Tahoma => "Tahoma",
            FontFamilyPref::Calibri => "Calibri",
            FontFamilyPref::Times => "Times New Roman",
        }
    }
    fn label(self) -> &'static str {
        match self {
            FontFamilyPref::CascadiaMono => "Cascadia Mono",
            FontFamilyPref::Consolas => "Consolas",
            FontFamilyPref::SegoeUi => "Segoe UI",
            FontFamilyPref::Tahoma => "Tahoma",
            FontFamilyPref::Calibri => "Calibri",
            FontFamilyPref::Times => "Times New Roman",
        }
    }
    fn from_face(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|f| f.face().eq_ignore_ascii_case(s))
            .unwrap_or(FontFamilyPref::CascadiaMono)
    }
}

/// User-chosen text colour; `None` means "use the theme's default ink".
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextInk {
    Default,
    White,
    Black,
    Amber,
    Green,
    Sky,
    Rose,
    Violet,
    Sepia,
}

impl TextInk {
    const ALL: [TextInk; 9] = [
        TextInk::Default,
        TextInk::White,
        TextInk::Black,
        TextInk::Amber,
        TextInk::Green,
        TextInk::Sky,
        TextInk::Rose,
        TextInk::Violet,
        TextInk::Sepia,
    ];
    fn label(self) -> &'static str {
        match self {
            TextInk::Default => "Default",
            TextInk::White => "White",
            TextInk::Black => "Black",
            TextInk::Amber => "Amber",
            TextInk::Green => "Green",
            TextInk::Sky => "Sky",
            TextInk::Rose => "Rose",
            TextInk::Violet => "Violet",
            TextInk::Sepia => "Sepia",
        }
    }
    /// COLORREF (0x00BBGGRR)
    fn colorref(self) -> Option<u32> {
        match self {
            TextInk::Default => None,
            TextInk::White => Some(0x00F5_F5F5),
            TextInk::Black => Some(0x0012_1212),
            TextInk::Amber => Some(0x0026_B8F2),
            TextInk::Green => Some(0x0076_DB4A),
            TextInk::Sky => Some(0x00F0_B45A),
            TextInk::Rose => Some(0x0080_7CE8),
            TextInk::Violet => Some(0x00D0_7AB8),
            TextInk::Sepia => Some(0x001E_2E3D),
        }
    }
    fn egui_color(self) -> Option<egui::Color32> {
        self.colorref().map(|c| {
            egui::Color32::from_rgb(
                (c & 0xFF) as u8,
                ((c >> 8) & 0xFF) as u8,
                ((c >> 16) & 0xFF) as u8,
            )
        })
    }
    fn from_name(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|i| i.label().eq_ignore_ascii_case(s.trim()))
            .unwrap_or(TextInk::Default)
    }
}

enum TabAction {
    Switch(usize),
    Close(usize),
    New,
}

struct IronPad {
    tabs: Vec<Tab>,
    active: usize,
    notice: Option<(String, bool)>, // (message, is_error)
    notice_at: Instant,
    last_title: String,
    edit: Option<Edit>,
    parent_hwnd: Option<windows_sys::Win32::Foundation::HWND>,
    pending_editor: Option<(String, bool)>, // (text, rtl)
    syntax_rx: Option<mpsc::Receiver<(SyntaxSet, ThemeSet)>>,
    syntaxes: Option<(SyntaxSet, ThemeSet)>,
    highlight_dirty: bool,
    last_edit: Instant,
    find_show: bool,
    find_focus_req: bool,
    find_needle: String,
    find_replacement: String,
    find_match_case: bool,
    find_whole_word: bool,
    goto_show: bool,
    goto_focus_req: bool,
    goto_input: String,
    theme: Theme,
    applied_visuals_theme: Option<Theme>,
    applied_editor_theme: Option<Theme>,
    wrap: bool,
    applied_wrap: Option<bool>,
    font_pt: i32,
    font_family: FontFamilyPref,
    applied_font: Option<(FontFamilyPref, i32)>,
    ink: TextInk,
    applied_ink: Option<TextInk>,
    aa_open: bool,
    aa_anchor: egui::Pos2,
    auto_scale: bool,
    scale_base_w: f32,
    scale_applied_pt: i32,
    need_editor_focus: bool,
}

impl IronPad {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let ps = SyntaxSet::load_defaults_newlines();
            let ts = ThemeSet::load_defaults();
            let _ = tx.send((ps, ts));
        });
        let (theme, wrap, font_pt, font_family, ink, auto_scale) = load_prefs();
        theme.apply_egui_visuals(&cc.egui_ctx);
        Self {
            tabs: Vec::new(),
            active: 0,
            notice: None,
            notice_at: Instant::now(),
            last_title: String::new(),
            edit: None,
            parent_hwnd: None,
            pending_editor: None,
            syntax_rx: Some(rx),
            syntaxes: None,
            highlight_dirty: false,
            last_edit: Instant::now(),
            find_show: false,
            find_focus_req: false,
            find_needle: String::new(),
            find_replacement: String::new(),
            find_match_case: false,
            find_whole_word: false,
            goto_show: false,
            goto_focus_req: false,
            goto_input: String::new(),
            theme,
            applied_visuals_theme: None,
            applied_editor_theme: None,
            wrap,
            applied_wrap: None,
            font_pt,
            font_family,
            applied_font: None,
            ink,
            applied_ink: None,
            aa_open: false,
            aa_anchor: egui::Pos2::ZERO,
            auto_scale,
            scale_base_w: 1020.0,
            scale_applied_pt: font_pt,
            need_editor_focus: true,
        }
    }

    fn set_notice(&mut self, msg: impl Into<String>, is_error: bool) {
        self.notice = Some((msg.into(), is_error));
        self.notice_at = Instant::now();
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn save_current_prefs(&self) {
        save_prefs(
            self.theme,
            self.wrap,
            self.font_pt,
            self.font_family,
            self.ink,
            self.auto_scale,
        );
    }

    /// Font size actually applied to the native editor: the user's size, or
    /// a width-proportional size when Auto-scale is on.
    fn effective_pt(&self, window_w: f32) -> i32 {
        if !self.auto_scale || window_w <= 0.0 {
            return self.font_pt;
        }
        let factor = (window_w / self.scale_base_w).clamp(0.65, 2.6);
        ((self.font_pt as f32 * factor).round() as i32).clamp(8, 96)
    }

    fn editor_fg(&self) -> Option<u32> {
        self.ink.colorref()
    }

    /// Put text into the native editor (next frame, once it exists).
    fn push_to_editor(&mut self, text: String, rtl: bool) {
        self.pending_editor = Some((text, rtl));
        self.highlight_dirty = true;
    }

    /// Pull the latest text out of the native editor.
    fn sync_from_editor(&mut self) {
        if self.pending_editor.is_some() {
            return;
        }
        let focused = self.edit.as_ref().map(|e| e.has_focus()).unwrap_or(false);
        if !focused && self.last_edit.elapsed() < Duration::from_millis(350) {
            return;
        }
        if let Some(edit) = self.edit.as_ref() {
            let t = normalize_newlines(&edit.get_text());
            let sel = edit.get_selection();
            let tab = &mut self.tabs[self.active];
            tab.cursor = sel;
            if t != tab.text {
                tab.text = t;
                tab.dirty = true;
                self.highlight_dirty = true;
                self.last_edit = Instant::now();
            }
        }
    }

    fn open_path(&mut self, path: PathBuf) {
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.path.as_deref() == Some(&path))
        {
            self.switch_to(i);
            return;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.set_notice(format!("Open failed: {e}"), true);
                return;
            }
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let extracted =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| doc::extract(&path, &bytes)));
        let (raw, notice): (String, Option<String>) = match extracted {
            Err(_) => {
                self.set_notice("Open failed: unreadable document", true);
                return;
            }
            Ok(Some(Ok(t))) => (t, None),
            Ok(Some(Err(e))) => {
                self.set_notice(format!("Open failed: {e}"), true);
                return;
            }
            Ok(None) if matches!(ext.as_str(), "docx" | "epub" | "pdf") => {
                self.set_notice("Open failed: unreadable document", true);
                return;
            }
            Ok(None) => (String::from_utf8_lossy(&bytes).into_owned(), None),
        };
        {
            {
                let s = normalize_newlines(&raw);
                let rtl = looks_persian(&s);
                // Replace the sole untouched empty Untitled tab instead of leaving clutter.
                if self.tabs.len() == 1
                    && self.tabs[0].path.is_none()
                    && !self.tabs[0].dirty
                    && self.tabs[0].text.is_empty()
                {
                    self.tabs[0] = Tab {
                        path: Some(path),
                        text: s.clone(),
                        dirty: false,
                        rtl,
                        cursor: (0, 0),
                    };
                    self.active = 0;
                } else {
                    self.sync_from_editor();
                    self.tabs.push(Tab {
                        path: Some(path),
                        text: s.clone(),
                        dirty: false,
                        rtl,
                        cursor: (0, 0),
                    });
                    self.active = self.tabs.len() - 1;
                }
                self.push_to_editor(s, rtl);
                self.need_editor_focus = true;
                if let Some(n) = notice {
                    self.set_notice(n, false);
                }
            }
        }
    }

    fn open_file(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Text & Code",
                &[
                    "txt", "md", "rs", "toml", "json", "csv", "xml", "html", "css", "js", "ts",
                    "py", "log", "yaml", "yml", "ini", "conf",
                ],
            )
            .add_filter("Documents", &["docx", "epub", "pdf"])
            .add_filter("All files", &["*"])
            .pick_file()
        {
            self.open_path(path);
        }
        self.need_editor_focus = true;
    }

    fn switch_to(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        self.sync_from_editor();
        if idx == self.active {
            self.need_editor_focus = true;
            return;
        }
        self.active = idx;
        let text = self.tabs[idx].text.clone();
        let rtl = self.tabs[idx].rtl;
        self.push_to_editor(text, rtl);
        self.need_editor_focus = true;
    }

    fn new_tab(&mut self) {
        self.sync_from_editor();
        self.tabs.push(Tab::default());
        self.active = self.tabs.len() - 1;
        self.push_to_editor(String::new(), false);
        self.need_editor_focus = true;
    }

    fn close_tab(&mut self, idx: usize, parent: windows_sys::Win32::Foundation::HWND) {
        if idx >= self.tabs.len() {
            return;
        }
        if idx == self.active {
            self.sync_from_editor();
        }
        if self.tabs[idx].dirty {
            let lbl = self.tabs[idx].label();
            match Edit::confirm_discard(parent, &lbl) {
                win_edit::Confirm::Save => {
                    if !self.save_tab(idx, false) {
                        return;
                    }
                }
                win_edit::Confirm::Discard => {}
                win_edit::Confirm::Cancel => return,
            }
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.tabs.push(Tab::default());
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        let text = self.tabs[self.active].text.clone();
        let rtl = self.tabs[self.active].rtl;
        self.push_to_editor(text, rtl);
        self.need_editor_focus = true;
    }

    fn save_tab(&mut self, idx: usize, save_as: bool) -> bool {
        if idx >= self.tabs.len() {
            return false;
        }
        if idx == self.active {
            self.sync_from_editor();
        }
        let tab = &mut self.tabs[idx];
        let path = if save_as || tab.path.is_none() {
            let name = tab
                .path
                .as_deref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "untitled.txt".into());
            match rfd::FileDialog::new().set_file_name(&name).save_file() {
                Some(p) => p,
                None => return false,
            }
        } else {
            tab.path.clone().unwrap()
        };
        match std::fs::write(&path, &tab.text) {
            Ok(()) => {
                self.tabs[idx].path = Some(path);
                self.tabs[idx].dirty = false;
                self.highlight_dirty = true;
                self.set_notice("Saved", false);
                true
            }
            Err(e) => {
                self.set_notice(format!("Save failed: {e}"), true);
                false
            }
        }
    }

    fn save_all_dirty(&mut self) -> bool {
        for i in 0..self.tabs.len() {
            if self.tabs[i].dirty && !self.save_tab(i, false) {
                return false;
            }
        }
        true
    }

    fn any_dirty(&self) -> bool {
        self.tabs.iter().any(|t| t.dirty)
    }

    fn export_pdf(&mut self) {
        self.sync_from_editor();
        let text = self.tab().text.clone();
        let name = self
            .tab()
            .path
            .as_deref()
            .and_then(|p| p.file_stem())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled".into());
        let default = format!("{name}.pdf");
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("PDF", &["pdf"])
            .set_file_name(&default)
            .save_file()
        {
            let printed = self.edit.as_ref().map(|e| {
                e.export_pdf_print(
                    &path,
                    &text,
                    self.font_family.face(),
                    self.font_pt,
                    self.tab().rtl,
                )
            });
            match printed {
                Some(Ok(())) => self.set_notice("Exported PDF", false),
                Some(Err(_)) | None => match write_pdf_fallback(&path, &text) {
                    Ok(()) => self.set_notice("Exported PDF (ASCII fallback)", false),
                    Err(e) => self.set_notice(format!("PDF export failed: {e}"), true),
                },
            }
        }
        self.need_editor_focus = true;
    }

    fn open_find(&mut self) {
        if let Some(edit) = self.edit.as_ref() {
            let sel = edit.selected_text();
            if !sel.is_empty() && !sel.contains('\n') && !sel.contains('\r') {
                self.find_needle = sel;
            }
        }
        self.find_show = true;
        self.find_focus_req = true;
    }

    fn find_step(&mut self, forward: bool) {
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        if self.find_needle.is_empty() {
            return;
        }
        match edit.find_text(
            &self.find_needle,
            self.find_match_case,
            self.find_whole_word,
            forward,
        ) {
            Some((s, e)) => edit.set_selection(s, e),
            None => self.set_notice(format!("Not found: \"{}\"", self.find_needle), false),
        }
    }

    fn replace_one(&mut self) {
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        if self.find_needle.is_empty() {
            return;
        }
        let sel = edit.selected_text();
        let matches = if self.find_match_case {
            sel == self.find_needle
        } else {
            sel.eq_ignore_ascii_case(&self.find_needle)
        };
        if matches {
            edit.replace_selection(&self.find_replacement);
            self.sync_from_editor();
        }
        self.find_step(true);
    }

    fn replace_all(&mut self) {
        if self.find_needle.is_empty() {
            return;
        }
        self.sync_from_editor();
        let text = self.tab().text.clone();
        let replaced = if self.find_match_case {
            text.replace(&self.find_needle, &self.find_replacement)
        } else {
            replace_case_insensitive(&text, &self.find_needle, &self.find_replacement)
        };
        if replaced != text {
            if let Some(edit) = self.edit.as_ref() {
                edit.set_text(&replaced);
            }
            let tab = &mut self.tabs[self.active];
            tab.text = replaced;
            tab.dirty = true;
            self.highlight_dirty = true;
            self.set_notice("Replaced all occurrences", false);
        }
    }

    fn zoom_by(&mut self, delta: i32) {
        let next = (self.font_pt + delta).clamp(8, 72);
        if next != self.font_pt {
            self.font_pt = next;
            self.auto_scale = false;
            self.save_current_prefs();
        }
    }

    /// Syntax highlighting for the active tab, applied in one undo-free batch.
    fn highlight(&mut self) -> bool {
        if self.syntaxes.is_none() {
            if let Some(rx) = self.syntax_rx.as_ref() {
                if let Ok(msg) = rx.try_recv() {
                    self.syntaxes = Some(msg);
                }
            }
        }
        let (ps, ts) = match self.syntaxes.as_ref() {
            Some(s) => s,
            None => return false,
        };
        let (_, theme_fg, _, _) = self.theme.win32_colors();
        let default_fg = self.editor_fg().unwrap_or(theme_fg);
        let syntax: &SyntaxReference = match self.tab().path.as_deref() {
            Some(p) => ps
                .find_syntax_by_extension(p.extension().and_then(|e| e.to_str()).unwrap_or(""))
                .or_else(|| {
                    ps.find_syntax_by_first_line(self.tab().text.lines().next().unwrap_or(""))
                })
                .unwrap_or_else(|| ps.find_syntax_plain_text()),
            None => ps.find_syntax_plain_text(),
        };
        if syntax.name == "Plain Text" {
            if let Some(edit) = self.edit.as_ref() {
                edit.apply_highlights(default_fg, &[]);
            }
            return true;
        }

        let syn_theme = ts
            .themes
            .get(self.theme.syntect_theme())
            .unwrap_or_else(|| &ts.themes["base16-ocean.dark"]);
        let text = self.tab().text.clone();
        let mut hl = HighlightLines::new(syntax, syn_theme);
        let mut ranges: Vec<(i32, i32, u32)> = Vec::new();
        let mut base = 0usize; // UTF-16 offset matching RichEdit's single-\r newlines
        for line in LinesWithEndings::from(&text) {
            let ranges_here = match hl.highlight_line(line, ps) {
                Ok(r) => r,
                Err(_) => break,
            };
            let mut off = base;
            for (style, piece) in ranges_here {
                let len = piece.encode_utf16().count();
                if len > 0 {
                    let color = style.foreground;
                    if color.a > 0 {
                        ranges.push((off as i32, (off + len) as i32, colorref(color)));
                    }
                }
                off += len;
            }
            base += line.encode_utf16().count();
        }

        if let Some(edit) = self.edit.as_ref() {
            edit.apply_highlights(default_fg, &ranges);
        }
        true
    }
}

fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

fn looks_persian(s: &str) -> bool {
    let mut rtl_count = 0usize;
    let mut ltr_count = 0usize;
    for c in s.chars().take(512) {
        if ('\u{0600}'..='\u{06FF}').contains(&c) || ('\u{FB50}'..='\u{FDFF}').contains(&c) {
            rtl_count += 1;
        } else if c.is_ascii_alphabetic() {
            ltr_count += 1;
        }
    }
    rtl_count >= 3 && rtl_count >= ltr_count
}

fn replace_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    let h_low = haystack.to_lowercase();
    let n_low = needle.to_lowercase();
    if n_low.is_empty() || h_low.len() != haystack.len() {
        return haystack.replace(needle, replacement);
    }
    let mut out = String::with_capacity(haystack.len());
    let mut last = 0;
    for (idx, _) in h_low.match_indices(&n_low) {
        out.push_str(&haystack[last..idx]);
        out.push_str(replacement);
        last = idx + needle.len();
    }
    out.push_str(&haystack[last..]);
    out
}

/// syntect colour -> Win32 COLORREF (0x00BBGGRR).
fn colorref(c: Color) -> u32 {
    ((c.b as u32) << 16) | ((c.g as u32) << 8) | c.r as u32
}

/// Fallback PDF writer (fixes xref offsets + UTF-8 chunking) if Print to PDF is unavailable.
fn write_pdf_fallback(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        if raw.is_empty() {
            lines.push(String::new());
        } else {
            let mut cur = String::new();
            for ch in raw.chars() {
                cur.push(ch);
                if cur.chars().count() >= 90 {
                    lines.push(std::mem::take(&mut cur));
                }
            }
            if !cur.is_empty() {
                lines.push(cur);
            }
        }
    }

    let page_h: f64 = 842.0;
    let margin: f64 = 50.0;
    let line_h: f64 = 16.8;
    let lines_per_page = ((page_h - 2.0 * margin) / line_h).floor().max(1.0) as usize;

    let mut pages: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    for line in lines {
        cur.push(line);
        if cur.len() >= lines_per_page {
            pages.push(std::mem::take(&mut cur));
        }
    }
    if pages.is_empty() || !cur.is_empty() {
        pages.push(cur);
    }

    let mut out: Vec<u8> = b"%PDF-1.4\n".to_vec();
    let mut offsets: Vec<u64> = Vec::new();
    let mut obj = 1u64;

    macro_rules! emit {
        ($content:expr) => {{
            offsets.push(out.len() as u64);
            out.extend_from_slice(format!("{} 0 obj\n", obj).as_bytes());
            out.extend_from_slice($content);
            out.extend_from_slice(b"\nendobj\n");
            obj += 1;
        }};
    }

    let catalog = obj;
    emit!(format!("<< /Type /Catalog /Pages {} 0 R >>", obj + 1).as_bytes());

    let pages_obj = obj;
    let mut kids = format!("<< /Type /Pages /Count {} /Kids [", pages.len());
    for i in 0..pages.len() {
        kids.push_str(&format!("{} 0 R ", 4 + i * 2));
    }
    kids.push_str("] >>");
    emit!(kids.as_bytes());

    let font_obj = obj;
    emit!(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>");

    for page_lines in &pages {
        emit!(
            format!(
                "<< /Type /Page /Parent {} 0 R /MediaBox [0 0 595 842] /Contents {} 0 R /Resources << /Font << /F1 {} 0 R >> >> >>",
                pages_obj, obj + 2, font_obj
            )
            .as_bytes()
        );

        let mut stream = String::from("BT /F1 12 Tf 50 760 Td\n");
        for line in page_lines {
            stream.push('(');
            for c in line.chars() {
                match c {
                    '(' | ')' | '\\' => {
                        stream.push('\\');
                        stream.push(c);
                    }
                    c if (c as u32) < 0x20 || (c as u32) > 0x7E => stream.push('?'),
                    c => stream.push(c),
                }
            }
            stream.push_str(") Tj\n0 -16.8 Td\n");
        }
        stream.push_str("ET\n");
        let sb = stream.into_bytes();
        let content_obj = format!(
            "<< /Length {} >>\nstream\n{}endstream",
            sb.len(),
            String::from_utf8_lossy(&sb)
        );
        emit!(content_obj.as_bytes());
    }

    let xref_offset = out.len() as u64;
    out.extend_from_slice(b"xref\n");
    out.extend_from_slice(format!("0 {}\n", obj).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets {
        out.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root {} 0 R >>\nstartxref\n{}\n%%EOF\n",
            obj, catalog, xref_offset
        )
        .as_bytes(),
    );

    std::fs::write(path, out)
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Ok(data) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe-ui".into(), egui::FontData::from_owned(data).into());
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("segoe-ui".into());
        }
    }
    // Arabic-capable fallback: the shaped (presentation-form) Persian labels
    // produced by `shape::label` need glyphs from U+FB50..U+FEFF.
    if let Ok(data) = std::fs::read("C:\\Windows\\Fonts\\tahoma.ttf") {
        fonts
            .font_data
            .insert("tahoma".into(), egui::FontData::from_owned(data).into());
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("tahoma".into());
        }
    }
    if let Ok(data) = std::fs::read("C:\\Windows\\Fonts\\CascadiaMono.ttf") {
        fonts.font_data.insert(
            "cascadia-mono".into(),
            egui::FontData::from_owned(data).into(),
        );
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "cascadia-mono".into());
    }
    ctx.set_fonts(fonts);
}

fn shortcut(ctx: &egui::Context, mods: egui::Modifiers, key: egui::Key) -> bool {
    ctx.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(mods, key)))
}

fn count_matches(haystack: &str, needle: &str, match_case: bool) -> usize {
    if needle.is_empty() {
        return 0;
    }
    if match_case {
        haystack.matches(needle).count()
    } else {
        let hl = haystack.to_lowercase();
        let nl = needle.to_lowercase();
        if nl.is_empty() {
            0
        } else {
            hl.matches(&nl).count()
        }
    }
}

impl eframe::App for IronPad {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Expire transient status notices after 3.5s.
        if let Some((_, is_err)) = &self.notice {
            if !*is_err && self.notice_at.elapsed() > Duration::from_secs(3) {
                self.notice = None;
            }
        }

        // Apply egui visuals whenever theme changes (including Light/Sepia widgets!).
        if self.applied_visuals_theme != Some(self.theme) {
            self.theme.apply_egui_visuals(ctx);
            self.applied_visuals_theme = Some(self.theme);
        }

        if self.parent_hwnd.is_none() {
            let hwnd = win_edit::find_main_window();
            if !hwnd.is_null() {
                self.parent_hwnd = Some(hwnd);
            }
        }
        let parent = self.parent_hwnd.unwrap_or(std::ptr::null_mut());

        let window_w = ctx.screen_rect().width();
        if std::env::var("IRONPAD_DEBUG").is_ok() {
            eprintln!(
                "DBG screen_rect={:?} auto={} font_pt={} eff={}",
                ctx.screen_rect(),
                self.auto_scale,
                self.font_pt,
                self.effective_pt(window_w)
            );
        }
        if self.auto_scale {
            let eff = self.effective_pt(window_w);
            if eff != self.scale_applied_pt {
                self.scale_applied_pt = eff;
            }
        }
        let eff_pt = self.effective_pt(window_w);

        if self.edit.is_none() && !parent.is_null() {
            let (bg, fg, _, _) = self.theme.win32_colors();
            let fg = self.editor_fg().unwrap_or(fg);
            if let Some(edit) = Edit::new(parent, self.font_family.face(), eff_pt, bg, fg) {
                self.edit = Some(edit);
                self.applied_font = Some((self.font_family, eff_pt));
            }
        }

        // Open any drag-dropped files.
        for p in win_edit::take_dropped_files() {
            self.open_path(p);
        }

        // Sync editor colors / wrap / font when prefs change.
        if let Some(edit) = self.edit.as_ref() {
            if self.applied_editor_theme != Some(self.theme) || self.applied_ink != Some(self.ink) {
                let (bg, fg, cap_bg, cap_fg) = self.theme.win32_colors();
                let fg = self.editor_fg().unwrap_or(fg);
                edit.set_colors(bg, fg, self.theme.is_dark(), cap_bg, cap_fg);
                self.applied_editor_theme = Some(self.theme);
                self.applied_ink = Some(self.ink);
                self.highlight_dirty = true;
            }
            if self.applied_wrap != Some(self.wrap) {
                edit.set_wrap(self.wrap);
                self.applied_wrap = Some(self.wrap);
            }
            if self.applied_font != Some((self.font_family, eff_pt)) {
                edit.set_font(self.font_family.face(), eff_pt);
                self.applied_font = Some((self.font_family, eff_pt));
                self.highlight_dirty = true;
            }
        }

        // Push pending tab text after colors/font are up to date.
        if let Some((text, rtl)) = self.pending_editor.take() {
            if let Some(edit) = self.edit.as_ref() {
                if rtl && !self.wrap {
                    // Right-aligned RTL text is positioned against the wrap width, so
                    // NoWrap would push it off-screen; Persian documents always wrap.
                    self.wrap = true;
                    edit.set_wrap(true);
                    self.applied_wrap = Some(true);
                    self.save_current_prefs();
                }
                // Paragraph direction is set on the empty control first: WM_SETTEXT
                // makes the inserted paragraphs inherit it, which avoids a slow
                // whole-document EM_SETPARAFORMAT pass (seconds on long documents).
                edit.set_rtl_paragraph(rtl);
                edit.set_text(&text);
                let (cs, ce) = self.tabs[self.active].cursor;
                edit.set_selection(cs, ce);
                self.highlight_dirty = true;
            } else {
                self.pending_editor = Some((text, rtl));
            }
        }

        // Shortcuts pressed inside the native editor arrive through the subclass.
        let mut quit = false;
        match win_edit::ACTION.swap(0, Ordering::Relaxed) {
            win_edit::ACT_NEW => self.new_tab(),
            win_edit::ACT_OPEN => self.open_file(),
            win_edit::ACT_SAVE => {
                self.save_tab(self.active, false);
            }
            win_edit::ACT_SAVE_AS => {
                self.save_tab(self.active, true);
            }
            win_edit::ACT_SAVE_ALL => {
                if self.save_all_dirty() {
                    self.set_notice("Saved all", false);
                }
            }
            win_edit::ACT_QUIT => quit = true,
            win_edit::ACT_FIND => self.open_find(),
            win_edit::ACT_CLOSE_TAB => {
                let idx = self.active;
                self.close_tab(idx, parent);
            }
            win_edit::ACT_NEXT_TAB => {
                if self.tabs.len() > 1 {
                    let next = (self.active + 1) % self.tabs.len();
                    self.switch_to(next);
                }
            }
            win_edit::ACT_PREV_TAB => {
                if self.tabs.len() > 1 {
                    let prev = if self.active == 0 {
                        self.tabs.len() - 1
                    } else {
                        self.active - 1
                    };
                    self.switch_to(prev);
                }
            }
            win_edit::ACT_ZOOM_IN => self.zoom_by(1),
            win_edit::ACT_ZOOM_OUT => self.zoom_by(-1),
            win_edit::ACT_ZOOM_RESET => {
                self.font_pt = DEFAULT_FONT_PT;
                self.save_current_prefs();
            }
            win_edit::ACT_GOTO_LINE => {
                self.goto_show = true;
                self.goto_focus_req = true;
                self.goto_input.clear();
            }
            win_edit::ACT_ESCAPE => {
                self.find_show = false;
                self.goto_show = false;
                self.need_editor_focus = true;
            }
            _ => {}
        }

        // Same shortcuts when the egui chrome owns focus (e.g., Find / Go-To bar).
        let ctrl = egui::Modifiers::COMMAND;
        if shortcut(ctx, ctrl, egui::Key::N) {
            self.new_tab();
        }
        if shortcut(ctx, ctrl, egui::Key::O) {
            self.open_file();
        }
        if shortcut(ctx, ctrl | egui::Modifiers::SHIFT, egui::Key::S) {
            self.save_tab(self.active, true);
        } else if shortcut(ctx, ctrl, egui::Key::S) {
            self.save_tab(self.active, false);
        }
        if shortcut(ctx, ctrl, egui::Key::F) {
            self.open_find();
        }
        if shortcut(ctx, ctrl, egui::Key::G) {
            self.goto_show = true;
            self.goto_focus_req = true;
            self.goto_input.clear();
        }
        if shortcut(ctx, ctrl, egui::Key::W) {
            let idx = self.active;
            self.close_tab(idx, parent);
        }
        if shortcut(ctx, ctrl, egui::Key::Plus) || shortcut(ctx, ctrl, egui::Key::Equals) {
            self.zoom_by(1);
        }
        if shortcut(ctx, ctrl, egui::Key::Minus) {
            self.zoom_by(-1);
        }
        if shortcut(ctx, ctrl, egui::Key::Num0) {
            self.font_pt = DEFAULT_FONT_PT;
            self.save_current_prefs();
        }
        if shortcut(ctx, egui::Modifiers::NONE, egui::Key::Escape) {
            if self.find_show || self.goto_show {
                self.find_show = false;
                self.goto_show = false;
                self.need_editor_focus = true;
            }
        }

        let mut tab_action: Option<TabAction> = None;
        let theme = self.theme;
        let chrome_bg = theme.chrome_bg();
        let border = theme.border_color();
        let text_primary = theme.text_primary();
        let text_muted = theme.text_muted();
        let accent = theme.accent();
        let accent_fg = theme.accent_fg();

        // Top toolbar: [New Open Save SaveAs] | [Find Line PDF] | [Theme] | [Wrap RTL] | [Aa] ......... [Quit]
        egui::TopBottomPanel::top("toolbar")
            .frame(
                egui::Frame::new()
                    .fill(chrome_bg)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .stroke(egui::Stroke::new(1.0_f32, border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.spacing_mut().button_padding = egui::vec2(8.0, 4.0);
                    let pill = |ui: &mut egui::Ui, label: &str, on: bool, tip: &str| -> bool {
                        let b = if on {
                            egui::Button::new(egui::RichText::new(label).color(accent_fg).strong())
                                .fill(accent)
                        } else {
                            egui::Button::new(egui::RichText::new(label).color(text_primary))
                                .fill(theme.surface_bg())
                        };
                        ui.add(b).on_hover_text(tip).clicked()
                    };

                    // --- File ---
                    if ui.button("New").on_hover_text("Ctrl+N").clicked() {
                        tab_action = Some(TabAction::New);
                    }
                    if ui.button("Open").on_hover_text("Ctrl+O").clicked() {
                        self.open_file();
                    }
                    if ui.button("Save").on_hover_text("Ctrl+S").clicked() {
                        self.save_tab(self.active, false);
                    }
                    if ui.button("Save As").on_hover_text("Ctrl+Shift+S").clicked() {
                        self.save_tab(self.active, true);
                    }
                    ui.separator();

                    // --- Find / Go to line / PDF ---
                    if pill(ui, "Find", self.find_show, "Find (Ctrl+F)") {
                        if self.find_show {
                            self.find_show = false;
                            self.need_editor_focus = true;
                        } else {
                            self.open_find();
                        }
                    }
                    if pill(ui, "Line", self.goto_show, "Go to line (Ctrl+G)") {
                        self.goto_show = !self.goto_show;
                        if self.goto_show {
                            self.goto_focus_req = true;
                        } else {
                            self.need_editor_focus = true;
                        }
                    }
                    if ui
                        .button("PDF")
                        .on_hover_text("Export to PDF (RTL-safe)")
                        .clicked()
                    {
                        self.export_pdf();
                    }
                    ui.separator();

                    // --- Theme (segmented) ---
                    for t in [Theme::Dark, Theme::Light, Theme::Sepia] {
                        let on = self.theme == t;
                        let b = if on {
                            egui::Button::new(
                                egui::RichText::new(t.name()).color(accent_fg).strong(),
                            )
                            .fill(accent)
                        } else {
                            egui::Button::new(egui::RichText::new(t.name()).color(text_primary))
                                .fill(theme.surface_bg())
                        };
                        if ui
                            .add(b)
                            .on_hover_text(format!("{} theme", t.name()))
                            .clicked()
                            && !on
                        {
                            self.theme = t;
                            self.save_current_prefs();
                            self.need_editor_focus = true;
                        }
                    }
                    ui.separator();

                    // --- Writing direction / wrap ---
                    if pill(ui, "Wrap", self.wrap, "Toggle word wrap") {
                        self.wrap = !self.wrap;
                        self.save_current_prefs();
                        self.need_editor_focus = true;
                    }
                    let rtl_now = self.tabs[self.active].rtl;
                    if pill(ui, "RTL", rtl_now, "Toggle paragraph RTL/LTR direction") {
                        let next_rtl = !rtl_now;
                        self.tabs[self.active].rtl = next_rtl;
                        if next_rtl && !self.wrap {
                            self.wrap = true;
                            self.save_current_prefs();
                        }
                        if let Some(edit) = self.edit.as_ref() {
                            edit.set_rtl_paragraph(next_rtl);
                        }
                        self.need_editor_focus = true;
                    }
                    ui.separator();

                    // --- Single "Aa" dropdown: font, size, colour, auto-scale ---
                    let eff_pt = self.effective_pt(ctx.screen_rect().width());
                    let aa_label = format!("Aa  {} · {}pt", self.font_family.label(), eff_pt);
                    let aa = egui::RichText::new(aa_label)
                        .color(if self.aa_open {
                            accent_fg
                        } else {
                            text_primary
                        })
                        .strong();
                    let aa_btn = egui::Button::new(aa).fill(if self.aa_open {
                        accent
                    } else {
                        theme.surface_bg()
                    });
                    let btn_resp = ui.add(aa_btn).on_hover_text("Font, size and text colour");
                    if btn_resp.clicked() {
                        self.aa_open = !self.aa_open;
                        self.aa_anchor = btn_resp.rect.left_bottom() + egui::vec2(0.0, 4.0);
                    }
                    if self.aa_open {
                        let area = egui::Area::new(egui::Id::new("aa_menu"))
                            .order(egui::Order::Foreground)
                            .fixed_pos(self.aa_anchor)
                            .constrain_to(ctx.screen_rect())
                            .show(ctx, |ui| {
                                egui::Frame::popup(ui.style())
                                    .inner_margin(egui::Margin::same(10))
                                    .show(ui, |ui| {
                                        ui.set_min_width(264.0);
                                        ui.set_max_width(264.0);
                                        ui.spacing_mut().item_spacing.y = 6.0;

                                        ui.label(
                                            egui::RichText::new("FONT")
                                                .color(text_muted)
                                                .size(10.0)
                                                .strong(),
                                        );
                                        for f in FontFamilyPref::ALL {
                                            let on = self.font_family == f;
                                            let b = if on {
                                                egui::Button::new(
                                                    egui::RichText::new(format!(
                                                        "✓  {}",
                                                        f.label()
                                                    ))
                                                    .color(accent_fg)
                                                    .strong(),
                                                )
                                                .fill(accent)
                                            } else {
                                                egui::Button::new(
                                                    egui::RichText::new(format!(
                                                        "    {}",
                                                        f.label()
                                                    ))
                                                    .color(text_primary),
                                                )
                                                .fill(theme.surface_bg())
                                            };
                                            if ui.add_sized([264.0, 24.0], b).clicked() && !on {
                                                self.font_family = f;
                                                self.save_current_prefs();
                                                self.need_editor_focus = true;
                                            }
                                        }

                                        ui.separator();
                                        ui.label(
                                            egui::RichText::new("SIZE")
                                                .color(text_muted)
                                                .size(10.0)
                                                .strong(),
                                        );
                                        ui.horizontal(|ui| {
                                            if ui.button("A-").on_hover_text("Ctrl+-").clicked() {
                                                self.zoom_by(-1);
                                                self.need_editor_focus = true;
                                            }
                                            ui.label(
                                                egui::RichText::new(format!("{}pt", eff_pt))
                                                    .color(text_primary)
                                                    .strong(),
                                            );
                                            if ui.button("A+").on_hover_text("Ctrl++").clicked() {
                                                self.zoom_by(1);
                                                self.need_editor_focus = true;
                                            }
                                            if ui
                                                .button("Reset")
                                                .on_hover_text("Default size (Ctrl+0)")
                                                .clicked()
                                            {
                                                self.font_pt = DEFAULT_FONT_PT;
                                                self.scale_applied_pt = self.font_pt;
                                                self.save_current_prefs();
                                                self.need_editor_focus = true;
                                            }
                                        });
                                        let mut auto = self.auto_scale;
                                        if ui
                                            .checkbox(&mut auto, "Scale with window")
                                            .on_hover_text(
                                                "Font grows and shrinks with the window width",
                                            )
                                            .changed()
                                        {
                                            self.auto_scale = auto;
                                            self.save_current_prefs();
                                            self.need_editor_focus = true;
                                        }

                                        ui.separator();
                                        ui.label(
                                            egui::RichText::new("TEXT COLOR")
                                                .color(text_muted)
                                                .size(10.0)
                                                .strong(),
                                        );
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                                            for ink in TextInk::ALL {
                                                let on = self.ink == ink;
                                                match ink.egui_color() {
                                                    Some(c) => {
                                                        let (rect, resp) = ui.allocate_exact_size(
                                                            egui::vec2(20.0, 20.0),
                                                            egui::Sense::click(),
                                                        );
                                                        ui.painter().circle_filled(
                                                            rect.center(),
                                                            9.0,
                                                            c,
                                                        );
                                                        if on {
                                                            ui.painter().circle_stroke(
                                                                rect.center(),
                                                                10.0,
                                                                egui::Stroke::new(2.0_f32, accent),
                                                            );
                                                        } else if resp.hovered() {
                                                            ui.painter().circle_stroke(
                                                                rect.center(),
                                                                10.0,
                                                                egui::Stroke::new(1.0_f32, border),
                                                            );
                                                        }
                                                        if resp.on_hover_text(ink.label()).clicked()
                                                            && !on
                                                        {
                                                            self.ink = ink;
                                                            self.save_current_prefs();
                                                            self.need_editor_focus = true;
                                                        }
                                                    }
                                                    None => {
                                                        let b = if on {
                                                            egui::Button::new(
                                                                egui::RichText::new("Default")
                                                                    .color(accent_fg)
                                                                    .strong(),
                                                            )
                                                            .fill(accent)
                                                        } else {
                                                            egui::Button::new(
                                                                egui::RichText::new("Default")
                                                                    .color(text_primary),
                                                            )
                                                            .fill(theme.surface_bg())
                                                        };
                                                        if ui.add(b).clicked() && !on {
                                                            self.ink = TextInk::Default;
                                                            self.save_current_prefs();
                                                            self.need_editor_focus = true;
                                                        }
                                                    }
                                                }
                                            }
                                        });
                                    });
                            });
                        // close on click outside the panel or Escape
                        let clicked_out = ctx.input(|i| {
                            i.pointer.any_pressed()
                                && i.pointer
                                    .interact_pos()
                                    .map(|p| {
                                        !area.response.rect.contains(p)
                                            && !btn_resp.rect.contains(p)
                                    })
                                    .unwrap_or(false)
                        });
                        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                        if clicked_out || esc {
                            self.aa_open = false;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Quit").on_hover_text("Close IronPad").clicked() {
                            quit = true;
                        }
                    });
                });
            });

        // Tab bar
        // egui 0.31 has no bidi: Persian file names are shaped and reordered to visual form here.
        let labels: Vec<String> = self.tabs.iter().map(|t| shape::label(&t.label())).collect();
        let active = self.active;
        egui::TopBottomPanel::top("tabs")
            .frame(
                egui::Frame::new()
                    .fill(chrome_bg)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .stroke(egui::Stroke::new(1.0_f32, border)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("tab_scroll")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let (tab_active, tab_inactive, txt_active, txt_inactive, close_col) =
                                theme.tab_colors();
                            for (i, label) in labels.iter().enumerate() {
                                let is_cur = i == active;
                                let font_id = egui::TextStyle::Body.resolve(ui.style());
                                let galley = ui.painter().layout_no_wrap(
                                    label.clone(),
                                    font_id.clone(),
                                    if is_cur { txt_active } else { txt_inactive },
                                );
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2((galley.size().x + 36.0).max(80.0), 26.0),
                                    egui::Sense::click(),
                                );
                                let fill = if is_cur {
                                    tab_active
                                } else if resp.hovered() {
                                    theme.hover_bg()
                                } else {
                                    tab_inactive
                                };
                                ui.painter().rect_filled(rect, 5.0, fill);
                                if is_cur {
                                    let bar = egui::Rect::from_min_max(
                                        egui::pos2(rect.left() + 6.0, rect.top()),
                                        egui::pos2(rect.right() - 6.0, rect.top() + 2.0),
                                    );
                                    ui.painter().rect_filled(bar, 1.0, accent);
                                }
                                ui.painter().rect_stroke(
                                    rect,
                                    5.0,
                                    egui::Stroke::new(1.0_f32, border),
                                    egui::StrokeKind::Inside,
                                );
                                ui.painter().galley(
                                    egui::pos2(
                                        rect.left() + 10.0,
                                        rect.center().y - galley.size().y / 2.0,
                                    ),
                                    galley,
                                    if is_cur { txt_active } else { txt_inactive },
                                );
                                let xpos = rect.right_center() - egui::vec2(13.0, 0.0);
                                let close_hit = resp
                                    .hover_pos()
                                    .map(|p| p.x > xpos.x - 9.0)
                                    .unwrap_or(false);
                                ui.painter().text(
                                    xpos,
                                    egui::Align2::CENTER_CENTER,
                                    "×",
                                    font_id,
                                    if close_hit { accent } else { close_col },
                                );
                                if resp.clicked() {
                                    if resp
                                        .interact_pointer_pos()
                                        .map(|p| p.x > xpos.x - 9.0)
                                        .unwrap_or(false)
                                    {
                                        tab_action = Some(TabAction::Close(i));
                                    } else {
                                        tab_action = Some(TabAction::Switch(i));
                                    }
                                }
                                if resp.middle_clicked() {
                                    tab_action = Some(TabAction::Close(i));
                                }
                            }
                            if ui
                                .add_sized([26.0, 26.0], egui::Button::new("+"))
                                .on_hover_text("New tab (Ctrl+N)")
                                .clicked()
                            {
                                tab_action = Some(TabAction::New);
                            }
                        });
                    });
            });

        match tab_action {
            Some(TabAction::Switch(i)) => self.switch_to(i),
            Some(TabAction::Close(i)) => self.close_tab(i, parent),
            Some(TabAction::New) => self.new_tab(),
            None => {}
        }

        // Docked Find / Replace bar (TopBottomPanel so it NEVER draws behind RICHEDIT50W!)
        if self.find_show {
            let mut do_next = false;
            let mut do_prev = false;
            let mut do_replace = false;
            let mut do_replace_all = false;
            let mut close_find = false;
            let match_total =
                count_matches(&self.tab().text, &self.find_needle, self.find_match_case);

            egui::TopBottomPanel::top("find_bar")
                .frame(
                    egui::Frame::new()
                        .fill(theme.surface_bg())
                        .inner_margin(egui::Margin::symmetric(10, 5))
                        .stroke(egui::Stroke::new(1.0_f32, border)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(egui::RichText::new("Find:").color(text_primary));
                        let f_resp = ui.add(
                            egui::TextEdit::singleline(&mut self.find_needle)
                                .desired_width(180.0)
                                .hint_text("Search..."),
                        );
                        if self.find_focus_req {
                            f_resp.request_focus();
                            self.find_focus_req = false;
                        }
                        if f_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            do_next = true;
                        }
                        if ui.button("Prev").clicked() {
                            do_prev = true;
                        }
                        if ui.button("Next").clicked() {
                            do_next = true;
                        }
                        if !self.find_needle.is_empty() {
                            ui.label(
                                egui::RichText::new(format!("{match_total} matches"))
                                    .color(text_muted)
                                    .size(12.0),
                            );
                        }
                        ui.separator();
                        ui.label(egui::RichText::new("Replace:").color(text_primary));
                        let r_resp = ui.add(
                            egui::TextEdit::singleline(&mut self.find_replacement)
                                .desired_width(150.0)
                                .hint_text("Replace..."),
                        );
                        if r_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            do_replace = true;
                        }
                        if ui.button("Replace").clicked() {
                            do_replace = true;
                        }
                        if ui.button("All").clicked() {
                            do_replace_all = true;
                        }
                        ui.checkbox(&mut self.find_match_case, "Aa")
                            .on_hover_text("Match case");
                        ui.checkbox(&mut self.find_whole_word, "W")
                            .on_hover_text("Whole word");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("×").on_hover_text("Close (Esc)").clicked() {
                                close_find = true;
                            }
                        });
                    });
                });

            if do_next {
                self.find_step(true);
            }
            if do_prev {
                self.find_step(false);
            }
            if do_replace {
                self.replace_one();
            }
            if do_replace_all {
                self.replace_all();
            }
            if close_find {
                self.find_show = false;
                self.need_editor_focus = true;
            }
        }

        // Docked Go to Line bar
        if self.goto_show {
            let mut jump_to: Option<usize> = None;
            let mut close_goto = false;
            egui::TopBottomPanel::top("goto_bar")
                .frame(
                    egui::Frame::new()
                        .fill(theme.surface_bg())
                        .inner_margin(egui::Margin::symmetric(10, 5))
                        .stroke(egui::Stroke::new(1.0_f32, border)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Go to line:").color(text_primary));
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.goto_input)
                                .desired_width(90.0)
                                .hint_text("Line #"),
                        );
                        if self.goto_focus_req {
                            resp.request_focus();
                            self.goto_focus_req = false;
                        }
                        if ui.button("Go").clicked()
                            || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            if let Ok(n) = self.goto_input.trim().parse::<usize>() {
                                jump_to = Some(n);
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("×").clicked() {
                                close_goto = true;
                            }
                        });
                    });
                });
            if let Some(ln) = jump_to {
                if let Some(edit) = self.edit.as_ref() {
                    edit.goto_line(ln);
                }
                self.goto_show = false;
                self.need_editor_focus = true;
            }
            if close_goto {
                self.goto_show = false;
                self.need_editor_focus = true;
            }
        }

        // Bottom status bar
        let caret = self
            .edit
            .as_ref()
            .map(|e| e.caret_line_col())
            .unwrap_or((1, 1));
        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(chrome_bg)
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .stroke(egui::Stroke::new(1.0_f32, border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some((msg, is_err)) = &self.notice {
                        let col = if *is_err {
                            egui::Color32::from_rgb(239, 68, 68)
                        } else {
                            accent
                        };
                        ui.colored_label(col, msg);
                        ui.separator();
                    }
                    let text = &self.tab().text;
                    let lines = if text.is_empty() {
                        1
                    } else {
                        text.split('\n').count()
                    };
                    let words = text.split_whitespace().count();
                    let chars = text.chars().count();
                    let n_tabs = self.tabs.len();
                    let tab_word = if n_tabs == 1 { "open tab" } else { "open tabs" };
                    let wrap_lbl = if self.wrap { "Wrap" } else { "NoWrap" };
                    let dir_lbl = if self.tab().rtl { "RTL" } else { "LTR" };
                    ui.label(
                        egui::RichText::new(format!(
                            "Ln {}, Col {}  |  {} lines · {} words · {} chars  |  {} {}",
                            caret.0, caret.1, lines, words, chars, n_tabs, tab_word
                        ))
                        .color(text_muted)
                        .size(12.0),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{}  |  {}  |  {}  |  UTF-8",
                                self.tab().syntax_label(),
                                dir_lbl,
                                wrap_lbl
                            ))
                            .color(text_muted)
                            .size(12.0),
                        );
                    });
                });
            });

        // Central area: line-number gutter + native RichEdit positioned flush to the right of gutter.
        let ppp = ctx.pixels_per_point();
        let mut gutter_w = 0.0f32;
        let rect = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let area = ui.max_rect();
                ui.painter().rect_filled(area, 0.0, theme.editor_bg_egui());

                if let Some(edit) = self.edit.as_ref() {
                    let vis_total = edit.line_count().max(1);
                    let logical_total = self.tab().text.split('\n').count().max(1);
                    let (gutter_bg, gutter_fg) = theme.gutter_colors();
                    let gutter_pt = self.effective_pt(ctx.screen_rect().width()) as f32;
                    let font = egui::FontId::monospace((gutter_pt * 0.85).max(10.0));
                    let digits = logical_total.to_string().len().max(2);
                    let sample =
                        ui.painter()
                            .layout_no_wrap("8".repeat(digits), font.clone(), gutter_fg);
                    gutter_w = (sample.size().x + 24.0).max(42.0);
                    let gutter_rect =
                        egui::Rect::from_min_size(area.min, egui::vec2(gutter_w, area.height()));
                    ui.painter().rect_filled(gutter_rect, 0.0, gutter_bg);
                    ui.painter().line_segment(
                        [gutter_rect.right_top(), gutter_rect.right_bottom()],
                        egui::Stroke::new(1.0_f32, border),
                    );

                    let first = edit.first_visible_line();
                    let mut logical_num = edit.logical_line_number_at(first);
                    let client_h = edit.client_height_px();
                    let mut started = false;
                    let cur_line = caret.0;

                    for vis_line in first..vis_total {
                        let (_, ly) = edit.line_pos(vis_line);
                        if ly < -16 {
                            if vis_line > first
                                && edit.is_logical_line_start(edit.line_start_index(vis_line))
                            {
                                logical_num += 1;
                            }
                            continue;
                        }
                        if client_h > 0 && ly > client_h {
                            break;
                        }
                        let is_start = if !started {
                            started = true;
                            edit.is_logical_line_start(edit.line_start_index(vis_line))
                        } else {
                            let st = edit.is_logical_line_start(edit.line_start_index(vis_line));
                            if st {
                                logical_num += 1;
                            }
                            st
                        };
                        if !is_start {
                            continue;
                        }
                        let y = area.min.y + ly as f32 / ppp + 2.0;
                        if y > area.bottom() {
                            break;
                        }
                        let col = if logical_num == cur_line {
                            text_primary
                        } else {
                            gutter_fg
                        };
                        ui.painter().text(
                            egui::pos2(area.min.x + gutter_w - 10.0, y),
                            egui::Align2::RIGHT_TOP,
                            logical_num.to_string(),
                            font.clone(),
                            col,
                        );
                    }
                }
            })
            .response
            .rect;

        if let Some(edit) = self.edit.as_ref() {
            if self.aa_open {
                // The native RichEdit child covers the egui layer; collapse it while
                // the Aa popup is open so the menu is actually visible.
                edit.set_rect(0, 0, 0, 0);
            } else {
                edit.set_rect(
                    ((rect.min.x + gutter_w) * ppp).round() as i32,
                    (rect.min.y * ppp).round() as i32,
                    ((rect.width() - gutter_w) * ppp).round() as i32,
                    (rect.height() * ppp).round() as i32,
                );
            }
        }

        self.sync_from_editor();

        // Only restore focus to RichEdit when an explicit toolbar/tab action asked
        // for it — NEVER while Find or Go-To bars are open (fixes focus-stealing!).
        if self.need_editor_focus && !self.find_show && !self.goto_show {
            if let Some(edit) = self.edit.as_ref() {
                edit.focus();
            }
            self.need_editor_focus = false;
        }

        if self.edit.is_none() {
            ctx.request_repaint();
        }

        if self.highlight_dirty {
            if self.last_edit.elapsed() > HIGHLIGHT_DELAY {
                if self.highlight() {
                    self.highlight_dirty = false;
                } else {
                    ctx.request_repaint_after(Duration::from_millis(180));
                }
            } else {
                ctx.request_repaint_after(HIGHLIGHT_DELAY);
            }
        } else {
            ctx.request_repaint_after(Duration::from_millis(350));
        }

        // Close handling.
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.any_dirty() {
                match Edit::confirm_discard(parent, &self.tab().label()) {
                    win_edit::Confirm::Save => {
                        if self.save_all_dirty() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                        }
                    }
                    win_edit::Confirm::Discard => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    win_edit::Confirm::Cancel => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    }
                }
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        } else if quit {
            if self.any_dirty() {
                match Edit::confirm_discard(parent, &self.tab().label()) {
                    win_edit::Confirm::Save => {
                        if self.save_all_dirty() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    win_edit::Confirm::Discard => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    win_edit::Confirm::Cancel => {}
                }
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }

        let title = format!("{} - IronPad", self.tab().label());
        if title != self.last_title {
            self.last_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }
}

/// Config file next to the exe: stores theme, word-wrap, font size, font family.
fn config_path() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    Ok(exe.with_file_name("config.json"))
}

fn load_prefs() -> (Theme, bool, i32, FontFamilyPref, TextInk, bool) {
    let mut theme = Theme::Dark;
    let mut wrap = false;
    let mut font_pt = DEFAULT_FONT_PT;
    let mut font_family = FontFamilyPref::CascadiaMono;
    let mut ink = TextInk::Default;
    let mut auto_scale = true;
    if let Ok(p) = config_path() {
        if let Ok(s) = std::fs::read_to_string(&p) {
            let mut lines = s.lines();
            theme = match lines.next().map(|l| l.trim()) {
                Some("Light") => Theme::Light,
                Some("Sepia") => Theme::Sepia,
                _ => Theme::Dark,
            };
            wrap = lines.next().map(|l| l.trim() == "1").unwrap_or(false);
            font_pt = lines
                .next()
                .and_then(|l| l.trim().parse::<i32>().ok())
                .filter(|v| (8..=72).contains(v))
                .unwrap_or(DEFAULT_FONT_PT);
            font_family = FontFamilyPref::from_face(lines.next().unwrap_or(""));
            ink = TextInk::from_name(lines.next().unwrap_or(""));
            auto_scale = lines.next().map(|l| l.trim() != "0").unwrap_or(true);
        }
    }
    (theme, wrap, font_pt, font_family, ink, auto_scale)
}

fn save_prefs(
    theme: Theme,
    wrap: bool,
    font_pt: i32,
    font_family: FontFamilyPref,
    ink: TextInk,
    auto_scale: bool,
) {
    if let Ok(p) = config_path() {
        let _ = std::fs::write(
            &p,
            format!(
                "{}\n{}\n{}\n{}\n{}\n{}\n",
                theme.name(),
                wrap as u8,
                font_pt,
                font_family.face(),
                ink.label(),
                auto_scale as u8
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_crlf_prevents_spurious_dirty_and_offset_drift() {
        assert_eq!(normalize_newlines("a\r\nb\r\nc"), "a\nb\nc");
        assert_eq!(normalize_newlines("a\rb\nc"), "a\nb\nc");
    }

    #[test]
    fn detects_persian_rtl_content() {
        assert!(looks_persian("سلام دنیا — این یک متن فارسی است."));
        assert!(!looks_persian("fn main() { println!(\"سلام\"); }"));
        assert!(!looks_persian("fn main() { println!(\"hello\"); }"));
    }

    #[test]
    fn case_insensitive_replace_handles_ascii() {
        assert_eq!(
            replace_case_insensitive("Foo foo FOO", "foo", "bar"),
            "bar bar bar"
        );
    }

    #[test]
    fn colorref_orders_bgr() {
        assert_eq!(
            colorref(Color {
                r: 0x11,
                g: 0x22,
                b: 0x33,
                a: 0xFF
            }),
            0x0033_2211
        );
    }

    #[test]
    fn pdf_fallback_has_valid_xref_for_every_object() {
        let dir = std::env::temp_dir();
        let path = dir.join("ironpad_unit_pdf_test.pdf");
        write_pdf_fallback(&path, "Line 1\nLine 2 (paren)").unwrap();
        let data = std::fs::read(&path).unwrap();
        let text = String::from_utf8_lossy(&data);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("0 6\n")); // catalog, pages, font, page, content -> 5 objs => Size 6
        assert!(text.contains("00000 n \n"));
        // Verify exactly 5 "n " entries in xref
        assert_eq!(text.matches("00000 n \n").count(), 5);
        let _ = std::fs::remove_file(path);
    }
}

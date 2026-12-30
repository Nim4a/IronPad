//! Native Win32 RichEdit control hosted inside the egui window.
//!
//! Why native: egui cannot shape or order RTL text (Persian/Arabic), and it
//! cannot colour parts of a text either. The Win32 RichEdit control (Uniscribe)
//! gives us shaping, bidi, RTL paragraphs, IME, word wrap, undo/redo — and
//! `EM_FORMATRANGE` / `EM_SETCHARFORMAT` lets us paint syntax-highlighted
//! ranges and export crisp, RTL-accurate PDFs via Windows Print to PDF.

#![cfg(windows)]

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicPtr, AtomicU8, AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, POINTL, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateDCW, CreateSolidBrush, DEFAULT_CHARSET, DeleteDC, DeleteObject, FillRect, GetDeviceCaps,
    HDC, InvalidateRect, LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALWIDTH, RedrawWindow,
    SetBkColor, SetTextColor, UpdateWindow,
};
use windows_sys::Win32::Storage::Xps::{DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows_sys::Win32::System::WindowsProgramming::MulDiv;
use windows_sys::Win32::UI::Controls::SetWindowTheme;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, SetFocus, VK_0, VK_ADD, VK_CONTROL, VK_ESCAPE, VK_F, VK_G, VK_N, VK_O,
    VK_OEM_MINUS, VK_OEM_PLUS, VK_S, VK_SHIFT, VK_SUBTRACT, VK_TAB, VK_W, VK_Y, VK_Z,
};
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DestroyWindow, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE,
    ES_NOHIDESEL, ES_WANTRETURN, EnumWindows, GWLP_WNDPROC, GetClientRect, GetWindowTextLengthW,
    GetWindowThreadProcessId, HWND_TOP, IsWindowVisible, MB_ICONWARNING, MB_YESNOCANCEL,
    MessageBoxW, SWP_NOACTIVATE, SendMessageW, SetClassLongPtrW, SetWindowLongPtrW, SetWindowPos,
    WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN, WM_MOUSEWHEEL, WM_SETREDRAW, WM_SETTEXT, WS_CHILD, WS_HSCROLL,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

/// Actions the native editor asks the app to perform.
pub const ACT_NEW: u8 = 1;
pub const ACT_OPEN: u8 = 2;
pub const ACT_SAVE: u8 = 3;
pub const ACT_SAVE_AS: u8 = 4;
pub const ACT_QUIT: u8 = 5;
pub const ACT_FIND: u8 = 6;
pub const ACT_CLOSE_TAB: u8 = 7;
pub const ACT_NEXT_TAB: u8 = 8;
pub const ACT_PREV_TAB: u8 = 9;
pub const ACT_ZOOM_IN: u8 = 10;
pub const ACT_ZOOM_OUT: u8 = 11;
pub const ACT_ZOOM_RESET: u8 = 12;
pub const ACT_GOTO_LINE: u8 = 13;
pub const ACT_ESCAPE: u8 = 14;
pub const ACT_SAVE_ALL: u8 = 15;

pub static ACTION: AtomicU8 = AtomicU8::new(0);
static DROPPED_FILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

static ORIG_PROC: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static ORIG_PARENT_PROC: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static BG_BRUSH: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static MSFTEDIT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

const WM_CTLCOLOREDIT: u32 = 0x0133;
const EDIT_BG: u32 = 0x0018_1818; // COLORREF (BGR)
const EDIT_FG: u32 = 0x00E0_E0E0;

static CURRENT_BG: AtomicU32 = AtomicU32::new(EDIT_BG);
static CURRENT_FG: AtomicU32 = AtomicU32::new(EDIT_FG);

// Plain edit control messages (winuser.h).
const EM_SETSEL: u32 = 0x00B1;
const EM_SETRECTNP: u32 = 0x00B4;
const EM_SCROLLCARET: u32 = 0x00B7;
const EM_GETLINECOUNT: u32 = 0x00BA;
const EM_LINEINDEX: u32 = 0x00BB;
const EM_REPLACESEL: u32 = 0x00C2;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const EM_GETFIRSTVISIBLELINE: u32 = 0x00CE;
const EM_EMPTYUNDOBUFFER: u32 = 0x00CD;
const EM_SETMARGINS: u32 = 0x00D3;
const EM_POSFROMCHAR: u32 = 0x00D6; // RichEdit form: wParam=&POINTL, lParam=charIndex

// Rich edit messages (richedit.h).
const EM_SETWORDBREAK: u32 = 0x040B;
const EM_EXGETSEL: u32 = 0x0434;
const EM_EXLINEFROMCHAR: u32 = 0x0436;
const EM_EXSETSEL: u32 = 0x0437;
const EM_GETOLEINTERFACE: u32 = 0x043C;
const EM_HIDESELECTION: u32 = 0x043F;
const EM_SETBKGNDCOLOR: u32 = 0x0443;
const EM_SETCHARFORMAT: u32 = 0x0444;
const EM_SETPARAFORMAT: u32 = 0x0447;
const EM_GETPARAFORMAT: u32 = 0x043D;
const EM_SETTARGETDEVICE: u32 = 0x0448;
const EM_GETTEXTRANGE: u32 = 0x044B;
const EM_GETTEXTLENGTHEX: u32 = 0x045F;
const EM_FINDTEXTEXW: u32 = 0x047C;
const EM_FORMATRANGE: u32 = 0x0439;
const EM_SETEDITSTYLE: u32 = 0x04CC;
const EM_GETSCROLLPOS: u32 = 0x04DD;
const EM_SETSCROLLPOS: u32 = 0x04DE;

const EC_LEFTMARGIN: usize = 0x0001;
const EC_RIGHTMARGIN: usize = 0x0002;
const SES_EXTENDBACKCOLOR: usize = 0x0004;

const CFM_COLOR: u32 = 0x4000_0000;
const CFM_BACKCOLOR: u32 = 0x0400_0000;
const CFM_FACE: u32 = 0x2000_0000;
const CFM_CHARSET: u32 = 0x0800_0000;
const CFM_SIZE: u32 = 0x8000_0000;

const SCF_DEFAULT: usize = 0x0000;
const SCF_SELECTION: usize = 0x0001;
const SCF_ALL: usize = 0x0004;
const WB_WRAP: usize = 0;

const GTL_NUMCHARS: u32 = 0x0008;
const FR_DOWN: usize = 0x0001;
const FR_WHOLEWORD: usize = 0x0002;
const FR_MATCHCASE: usize = 0x0004;

const PFM_RTLPARA: u32 = 0x0001_0000;
const PFM_ALIGNMENT: u32 = 0x0000_0008;
const PFA_LEFT: u16 = 1;
const PFA_RIGHT: u16 = 2;
const PFE_RTLPARA: u16 = 0x0001;

const TOM_SUSPEND: i32 = -9_999_995;
const TOM_RESUME: i32 = -9_999_994;

const PAD_X: i32 = 14;
const PAD_Y: i32 = 10;

const IID_ITEXT_DOCUMENT: [u8; 16] = [
    0xC0, 0x97, 0xC4, 0x8C, 0xDF, 0xA1, 0xCE, 0x11, 0x80, 0x98, 0x00, 0xAA, 0x00, 0x47, 0xBE, 0x5D,
];

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CharRange {
    pub cp_min: i32,
    pub cp_max: i32,
}

/// CHARFORMAT2W as defined by the Windows SDK (116 bytes).
#[repr(C)]
struct CharFormat {
    cb_size: u32,
    dw_mask: u32,
    dw_effects: u32,
    y_height: i32,
    y_offset: i32,
    cr_text_color: u32,
    b_char_set: u8,
    b_pitch_and_family: u8,
    sz_face_name: [u16; 32],
    w_weight: u16,
    s_spacing: i16,
    cr_back_color: u32,
    lcid: u32,
    dw_reserved: u32,
    s_style: i16,
    w_kerning: u16,
    b_underline_type: u8,
    b_animation: u8,
    b_rev_author: u8,
    b_underline_color: u8,
}

impl Default for CharFormat {
    fn default() -> Self {
        Self {
            cb_size: std::mem::size_of::<CharFormat>() as u32,
            dw_mask: 0,
            dw_effects: 0,
            y_height: 0,
            y_offset: 0,
            cr_text_color: 0,
            b_char_set: 0,
            b_pitch_and_family: 0,
            sz_face_name: [0; 32],
            w_weight: 400,
            s_spacing: 0,
            cr_back_color: 0,
            lcid: 0,
            dw_reserved: 0,
            s_style: 0,
            w_kerning: 0,
            b_underline_type: 0,
            b_animation: 0,
            b_rev_author: 0,
            b_underline_color: 0,
        }
    }
}

#[repr(C)]
struct ParaFormat2 {
    cb_size: u32,
    dw_mask: u32,
    w_number_ing: u16,
    w_effects: u16,
    dx_start_indent: i32,
    dx_right_indent: i32,
    dx_offset: i32,
    w_alignment: u16,
    c_tab_count: i16,
    rgx_tabs: [i32; 32],
    dy_space_before: i32,
    dy_space_after: i32,
    dy_line_spacing: i32,
    s_style: i16,
    b_line_spacing_rule: u8,
    b_outline_level: u8,
    w_shading_weight: u16,
    w_shading_style: u16,
    w_numbering_start: u16,
    w_numbering_style: u16,
    w_numbering_tab: u16,
    w_border_space: u16,
    w_border_width: u16,
    w_borders: u16,
}

impl Default for ParaFormat2 {
    fn default() -> Self {
        Self {
            cb_size: std::mem::size_of::<ParaFormat2>() as u32,
            dw_mask: 0,
            w_number_ing: 0,
            w_effects: 0,
            dx_start_indent: 0,
            dx_right_indent: 0,
            dx_offset: 0,
            w_alignment: 0,
            c_tab_count: 0,
            rgx_tabs: [0; 32],
            dy_space_before: 0,
            dy_space_after: 0,
            dy_line_spacing: 0,
            s_style: 0,
            b_line_spacing_rule: 0,
            b_outline_level: 0,
            w_shading_weight: 0,
            w_shading_style: 0,
            w_numbering_start: 0,
            w_numbering_style: 0,
            w_numbering_tab: 0,
            w_border_space: 0,
            w_border_width: 0,
            w_borders: 0,
        }
    }
}

#[repr(C)]
struct TextRange {
    chrg: CharRange,
    lpstr_text: *mut u16,
}

#[repr(C)]
struct GetTextLengthEx {
    flags: u32,
    codepage: u32,
}

#[repr(C)]
struct FindTextExW {
    chrg: CharRange,
    lpstr_text: *const u16,
    chrg_text: CharRange,
}

#[repr(C)]
struct FormatRange {
    hdc: HDC,
    hdc_target: HDC,
    rc: RECT,
    rc_page: RECT,
    chrg: CharRange,
}

fn utf16_z(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

fn fill_face_name(dst: &mut [u16; 32], face: &str) {
    dst.fill(0);
    for (i, u) in face.encode_utf16().take(31).enumerate() {
        dst[i] = u;
    }
}

/// Find our own top-level window (eframe does not expose the HWND in 0.31).
pub fn find_main_window() -> HWND {
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let vis = IsWindowVisible(hwnd);
            let len = GetWindowTextLengthW(hwnd);
            if pid == std::process::id() && vis != 0 && len > 0 {
                *(lparam as *mut HWND) = hwnd;
                return 0;
            }
            1
        }
    }
    let mut hwnd: HWND = std::ptr::null_mut();
    unsafe {
        EnumWindows(Some(cb), &mut hwnd as *mut HWND as LPARAM);
    }
    hwnd
}

pub fn take_dropped_files() -> Vec<PathBuf> {
    if let Ok(mut guard) = DROPPED_FILES.lock() {
        std::mem::take(&mut *guard)
    } else {
        Vec::new()
    }
}

pub struct Edit {
    hwnd: HWND,
    parent: HWND,
}

impl Edit {
    pub fn new(parent: HWND, font_face: &str, font_pt: i32, bg: u32, fg: u32) -> Option<Edit> {
        unsafe {
            if MSFTEDIT.load(Ordering::Relaxed).is_null() {
                let dll = utf16_z("Msftedit.dll");
                let h = LoadLibraryW(dll.as_ptr());
                MSFTEDIT.store(h as *mut c_void, Ordering::Relaxed);
            }

            let hinst = GetModuleHandleW(std::ptr::null());
            let class = utf16_z("RICHEDIT50W");
            let style = (WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | WS_HSCROLL)
                | ES_MULTILINE as u32
                | ES_AUTOVSCROLL as u32
                | ES_AUTOHSCROLL as u32
                | ES_WANTRETURN as u32
                | ES_NOHIDESEL as u32;
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                style,
                0,
                0,
                100,
                100,
                parent,
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return None;
            }

            SendMessageW(hwnd, EM_SETLIMITTEXT, 0x7FFF_FFFF, 0);
            SendMessageW(hwnd, EM_SETWORDBREAK, WB_WRAP, 0);
            SendMessageW(
                hwnd,
                EM_SETEDITSTYLE,
                SES_EXTENDBACKCOLOR,
                SES_EXTENDBACKCOLOR as LPARAM,
            );
            SendMessageW(
                hwnd,
                EM_SETMARGINS,
                EC_LEFTMARGIN | EC_RIGHTMARGIN,
                ((PAD_X << 16) | PAD_X) as LPARAM,
            );

            // Subclass so keyboard shortcuts and background erase work cleanly.
            let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, edit_proc as *const c_void as isize);
            ORIG_PROC.store(prev as *mut c_void, Ordering::Relaxed);

            let brush = CreateSolidBrush(bg);
            let old_b = BG_BRUSH.swap(brush as *mut c_void, Ordering::Relaxed);
            if !old_b.is_null() {
                DeleteObject(old_b);
            }
            let prev_parent =
                SetWindowLongPtrW(parent, GWLP_WNDPROC, parent_proc as *const c_void as isize);
            ORIG_PARENT_PROC.store(prev_parent as *mut c_void, Ordering::Relaxed);
            DragAcceptFiles(parent, 1);

            let edit = Edit { hwnd, parent };
            edit.set_font(font_face, font_pt);
            edit.set_colors(bg, fg, true, 0x002C_2623, 0x00E0_E0E0);
            SetFocus(hwnd);
            Some(edit)
        }
    }

    pub fn set_rect(&self, x: i32, y: i32, w: i32, h: i32) {
        let w = w.max(40);
        let h = h.max(40);
        unsafe {
            SetWindowPos(self.hwnd, HWND_TOP, x, y, w, h, SWP_NOACTIVATE);
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetClientRect(self.hwnd, &mut rc);
            rc.left = (rc.left + PAD_X).min(rc.right);
            rc.top = (rc.top + PAD_Y).min(rc.bottom);
            rc.right = (rc.right - PAD_X).max(rc.left + 8);
            rc.bottom = (rc.bottom - PAD_Y).max(rc.top + 8);
            SendMessageW(self.hwnd, EM_SETRECTNP, 0, &rc as *const RECT as LPARAM);
        }
    }

    pub fn set_text(&self, text: &str) {
        let fg = CURRENT_FG.load(Ordering::Relaxed);
        let bg = CURRENT_BG.load(Ordering::Relaxed);
        unsafe {
            let _undo = UndoGuard::suspend(self.hwnd);
            SendMessageW(self.hwnd, WM_SETREDRAW, 0, 0);
            // RichEdit uses CR internally for paragraphs.
            let wide = utf16_z(&text.replace("\r\n", "\n").replace('\n', "\r"));
            SendMessageW(self.hwnd, EM_SETSEL, 0, -1);
            let fmt = CharFormat {
                dw_mask: CFM_COLOR | CFM_BACKCOLOR,
                dw_effects: 0,
                cr_text_color: fg,
                cr_back_color: bg,
                ..Default::default()
            };
            // Set the default format BEFORE inserting: inserted text inherits it, so no
            // whole-document SCF_ALL pass is needed (that pass took ~9s on 28k chars).
            SendMessageW(
                self.hwnd,
                EM_SETCHARFORMAT,
                SCF_DEFAULT,
                &fmt as *const CharFormat as LPARAM,
            );
            // WM_SETTEXT (not EM_REPLACESEL): replacing the whole text through the
            // window message is ~30x faster on large documents.
            SendMessageW(self.hwnd, WM_SETTEXT, 0, wide.as_ptr() as LPARAM);
            SendMessageW(self.hwnd, EM_SETSEL, 0, 0);
            SendMessageW(self.hwnd, EM_EMPTYUNDOBUFFER, 0, 0);
            SendMessageW(self.hwnd, WM_SETREDRAW, 1, 0);
            InvalidateRect(self.hwnd, std::ptr::null(), 1);
            UpdateWindow(self.hwnd);
        }
    }

    pub fn get_text(&self) -> String {
        unsafe {
            let gtl = GetTextLengthEx {
                flags: GTL_NUMCHARS,
                codepage: 1200,
            };
            let len = SendMessageW(
                self.hwnd,
                EM_GETTEXTLENGTHEX,
                &gtl as *const GetTextLengthEx as WPARAM,
                0,
            );
            if len <= 0 {
                return String::new();
            }
            let cap = (len as usize) + 2;
            let mut buf = vec![0u16; cap];
            let mut tr = TextRange {
                chrg: CharRange {
                    cp_min: 0,
                    cp_max: -1,
                },
                lpstr_text: buf.as_mut_ptr(),
            };
            let n = SendMessageW(
                self.hwnd,
                EM_GETTEXTRANGE,
                0,
                &mut tr as *mut TextRange as LPARAM,
            );
            if n <= 0 {
                return String::new();
            }
            let n = (n as usize).min(buf.len());
            String::from_utf16_lossy(&buf[..n])
                .replace("\r\n", "\n")
                .replace('\r', "\n")
        }
    }

    /// Paint syntax-highlighted ranges in one flicker-free, undo-free batch.
    pub fn apply_highlights(&self, default_fg: u32, ranges: &[(i32, i32, u32)]) {
        let bg = CURRENT_BG.load(Ordering::Relaxed);
        unsafe {
            let _undo = UndoGuard::suspend(self.hwnd);
            let mut sel = CharRange {
                cp_min: 0,
                cp_max: 0,
            };
            SendMessageW(
                self.hwnd,
                EM_EXGETSEL,
                0,
                &mut sel as *mut CharRange as LPARAM,
            );
            let mut scroll = POINT { x: 0, y: 0 };
            SendMessageW(
                self.hwnd,
                EM_GETSCROLLPOS,
                0,
                &mut scroll as *mut POINT as LPARAM,
            );

            SendMessageW(self.hwnd, WM_SETREDRAW, 0, 0);
            SendMessageW(self.hwnd, EM_HIDESELECTION, 1, 0);

            // Reset whole document to current theme's default fg/bg first so
            // edited/deleted tokens never keep stale highlight colors.
            let base = CharFormat {
                dw_mask: CFM_COLOR | CFM_BACKCOLOR,
                dw_effects: 0,
                cr_text_color: default_fg,
                cr_back_color: bg,
                ..Default::default()
            };
            SendMessageW(
                self.hwnd,
                EM_SETCHARFORMAT,
                SCF_DEFAULT,
                &base as *const CharFormat as LPARAM,
            );
            SendMessageW(
                self.hwnd,
                EM_SETCHARFORMAT,
                SCF_ALL,
                &base as *const CharFormat as LPARAM,
            );

            for &(start, end, color) in ranges {
                if end <= start || color == default_fg {
                    continue;
                }
                let r = CharRange {
                    cp_min: start,
                    cp_max: end,
                };
                SendMessageW(self.hwnd, EM_EXSETSEL, 0, &r as *const CharRange as LPARAM);
                let fmt = CharFormat {
                    dw_mask: CFM_COLOR | CFM_BACKCOLOR,
                    dw_effects: 0,
                    cr_text_color: color,
                    cr_back_color: bg,
                    ..Default::default()
                };
                SendMessageW(
                    self.hwnd,
                    EM_SETCHARFORMAT,
                    SCF_SELECTION,
                    &fmt as *const CharFormat as LPARAM,
                );
            }

            SendMessageW(
                self.hwnd,
                EM_EXSETSEL,
                0,
                &sel as *const CharRange as LPARAM,
            );
            SendMessageW(
                self.hwnd,
                EM_SETSCROLLPOS,
                0,
                &scroll as *const POINT as LPARAM,
            );
            SendMessageW(self.hwnd, EM_HIDESELECTION, 0, 0);
            SendMessageW(self.hwnd, WM_SETREDRAW, 1, 0);
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
            UpdateWindow(self.hwnd);
        }
    }

    pub fn get_selection(&self) -> (i32, i32) {
        unsafe {
            let mut cr = CharRange {
                cp_min: 0,
                cp_max: 0,
            };
            SendMessageW(
                self.hwnd,
                EM_EXGETSEL,
                0,
                &mut cr as *mut CharRange as LPARAM,
            );
            (cr.cp_min, cr.cp_max)
        }
    }

    pub fn set_selection(&self, start: i32, end: i32) {
        unsafe {
            let range = CharRange {
                cp_min: start,
                cp_max: end,
            };
            SendMessageW(
                self.hwnd,
                EM_EXSETSEL,
                0,
                &range as *const CharRange as LPARAM,
            );
            SendMessageW(self.hwnd, EM_SCROLLCARET, 0, 0);
        }
    }

    /// Caret (1-based line, 1-based column) in UTF-16 code units.
    pub fn caret_line_col(&self) -> (usize, usize) {
        unsafe {
            let mut cr = CharRange {
                cp_min: 0,
                cp_max: 0,
            };
            SendMessageW(
                self.hwnd,
                EM_EXGETSEL,
                0,
                &mut cr as *mut CharRange as LPARAM,
            );
            let line = SendMessageW(self.hwnd, EM_EXLINEFROMCHAR, 0, cr.cp_min as LPARAM).max(0);
            let line_start = SendMessageW(self.hwnd, EM_LINEINDEX, line as WPARAM, 0).max(0);
            let col = (cr.cp_min as isize - line_start).max(0);
            (line as usize + 1, col as usize + 1)
        }
    }

    /// Scroll caret to 1-based line number.
    pub fn goto_line(&self, line_1: usize) {
        unsafe {
            let total = self.line_count().max(1);
            let target = line_1.saturating_sub(1).min(total - 1);
            let idx = SendMessageW(self.hwnd, EM_LINEINDEX, target, 0).max(0) as i32;
            self.set_selection(idx, idx);
            self.focus();
        }
    }

    pub fn set_rtl_paragraph(&self, rtl: bool) {
        unsafe {
            let _undo = UndoGuard::suspend(self.hwnd);
            let mut sel = CharRange {
                cp_min: 0,
                cp_max: 0,
            };
            SendMessageW(
                self.hwnd,
                EM_EXGETSEL,
                0,
                &mut sel as *mut CharRange as LPARAM,
            );
            SendMessageW(self.hwnd, WM_SETREDRAW, 0, 0);
            SendMessageW(self.hwnd, EM_HIDESELECTION, 1, 0);
            SendMessageW(self.hwnd, EM_SETSEL, 0, -1);
            let pf = ParaFormat2 {
                dw_mask: PFM_RTLPARA | PFM_ALIGNMENT,
                w_effects: if rtl { PFE_RTLPARA } else { 0 },
                w_alignment: if rtl { PFA_RIGHT } else { PFA_LEFT },
                ..Default::default()
            };
            SendMessageW(
                self.hwnd,
                EM_SETPARAFORMAT,
                0,
                &pf as *const ParaFormat2 as LPARAM,
            );
            SendMessageW(
                self.hwnd,
                EM_EXSETSEL,
                0,
                &sel as *const CharRange as LPARAM,
            );
            SendMessageW(self.hwnd, EM_HIDESELECTION, 0, 0);
            SendMessageW(self.hwnd, WM_SETREDRAW, 1, 0);
            InvalidateRect(self.hwnd, std::ptr::null(), 1);
            UpdateWindow(self.hwnd);
        }
    }

    /// Native UTF-16 search using RichEdit's `EM_FINDTEXTEXW`.
    pub fn find_text(
        &self,
        needle: &str,
        match_case: bool,
        whole_word: bool,
        forward: bool,
    ) -> Option<(i32, i32)> {
        if needle.is_empty() {
            return None;
        }
        let w = utf16_z(needle);
        let mut flags = if forward { FR_DOWN } else { 0 };
        if match_case {
            flags |= FR_MATCHCASE;
        }
        if whole_word {
            flags |= FR_WHOLEWORD;
        }
        unsafe {
            let mut cur = CharRange {
                cp_min: 0,
                cp_max: 0,
            };
            SendMessageW(
                self.hwnd,
                EM_EXGETSEL,
                0,
                &mut cur as *mut CharRange as LPARAM,
            );

            let mut ft = FindTextExW {
                chrg: if forward {
                    CharRange {
                        cp_min: cur.cp_max,
                        cp_max: -1,
                    }
                } else {
                    CharRange {
                        cp_min: cur.cp_min,
                        cp_max: 0,
                    }
                },
                lpstr_text: w.as_ptr(),
                chrg_text: CharRange {
                    cp_min: 0,
                    cp_max: 0,
                },
            };
            let pos = SendMessageW(
                self.hwnd,
                EM_FINDTEXTEXW,
                flags,
                &mut ft as *mut FindTextExW as LPARAM,
            );
            if pos >= 0 {
                return Some((ft.chrg_text.cp_min, ft.chrg_text.cp_max));
            }
            // Wrap around.
            let gtl = GetTextLengthEx {
                flags: GTL_NUMCHARS,
                codepage: 1200,
            };
            let total = SendMessageW(
                self.hwnd,
                EM_GETTEXTLENGTHEX,
                &gtl as *const GetTextLengthEx as WPARAM,
                0,
            ) as i32;
            ft.chrg = if forward {
                CharRange {
                    cp_min: 0,
                    cp_max: -1,
                }
            } else {
                CharRange {
                    cp_min: total,
                    cp_max: 0,
                }
            };
            let pos2 = SendMessageW(
                self.hwnd,
                EM_FINDTEXTEXW,
                flags,
                &mut ft as *mut FindTextExW as LPARAM,
            );
            if pos2 >= 0 {
                Some((ft.chrg_text.cp_min, ft.chrg_text.cp_max))
            } else {
                None
            }
        }
    }

    pub fn selected_text(&self) -> String {
        let (s, e) = self.get_selection();
        if e <= s {
            return String::new();
        }
        unsafe {
            let cap = (e - s) as usize + 2;
            let mut buf = vec![0u16; cap];
            let mut tr = TextRange {
                chrg: CharRange {
                    cp_min: s,
                    cp_max: e,
                },
                lpstr_text: buf.as_mut_ptr(),
            };
            let n = SendMessageW(
                self.hwnd,
                EM_GETTEXTRANGE,
                0,
                &mut tr as *mut TextRange as LPARAM,
            );
            if n <= 0 {
                String::new()
            } else {
                String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())])
            }
        }
    }

    pub fn replace_selection(&self, replacement: &str) {
        let w = utf16_z(replacement);
        unsafe {
            SendMessageW(self.hwnd, EM_REPLACESEL, 1, w.as_ptr() as LPARAM);
        }
    }

    /// Change editor + window-caption colours at runtime (never mutates system SetSysColors!).
    pub fn set_colors(&self, bg: u32, fg: u32, is_dark: bool, caption_bg: u32, caption_fg: u32) {
        CURRENT_BG.store(bg, Ordering::Relaxed);
        CURRENT_FG.store(fg, Ordering::Relaxed);
        unsafe {
            let _undo = UndoGuard::suspend(self.hwnd);
            SendMessageW(self.hwnd, EM_SETBKGNDCOLOR, 0, bg as LPARAM);
            let dflt = CharFormat {
                dw_mask: CFM_COLOR | CFM_BACKCOLOR,
                dw_effects: 0, // MUST clear CFE_AUTOCOLOR / CFE_AUTOBACKCOLOR
                cr_text_color: fg,
                cr_back_color: bg,
                ..Default::default()
            };
            SendMessageW(
                self.hwnd,
                EM_SETCHARFORMAT,
                SCF_DEFAULT,
                &dflt as *const CharFormat as LPARAM,
            );
            SendMessageW(
                self.hwnd,
                EM_SETCHARFORMAT,
                SCF_ALL,
                &dflt as *const CharFormat as LPARAM,
            );

            let brush = CreateSolidBrush(bg);
            let old = BG_BRUSH.swap(brush as *mut c_void, Ordering::Relaxed);
            if !old.is_null() {
                DeleteObject(old);
            }
            SetClassLongPtrW(self.hwnd, -10, brush as isize); // GCLP_HBRBACKGROUND

            let dark_val: i32 = if is_dark { 1 } else { 0 };
            let theme_name = utf16_z(if is_dark {
                "DarkMode_Explorer"
            } else {
                "Explorer"
            });
            SetWindowTheme(self.hwnd, theme_name.as_ptr(), std::ptr::null());
            DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                &dark_val as *const i32 as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
            DwmSetWindowAttribute(
                self.parent,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                &dark_val as *const i32 as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
            DwmSetWindowAttribute(
                self.parent,
                DWMWA_CAPTION_COLOR as u32,
                &caption_bg as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
            DwmSetWindowAttribute(
                self.parent,
                DWMWA_TEXT_COLOR as u32,
                &caption_fg as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
            DwmSetWindowAttribute(
                self.parent,
                DWMWA_BORDER_COLOR as u32,
                &caption_bg as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );

            InvalidateRect(self.hwnd, std::ptr::null(), 1);
            RedrawWindow(
                self.hwnd,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0x0001 | 0x0004 | 0x0400,
            );
            UpdateWindow(self.hwnd);
        }
    }

    pub fn set_wrap(&self, wrap: bool) {
        unsafe {
            SendMessageW(
                self.hwnd,
                EM_SETTARGETDEVICE,
                0,
                if wrap { 0 } else { 1_000_000 },
            );
            InvalidateRect(self.hwnd, std::ptr::null(), 1);
            UpdateWindow(self.hwnd);
        }
    }

    /// Set editor font face and size via CHARFORMAT2W (never WM_SETFONT, which resets CFE_AUTOCOLOR!).
    pub fn set_font(&self, face: &str, pt: i32) {
        unsafe {
            let _undo = UndoGuard::suspend(self.hwnd);
            let mut fmt = CharFormat {
                dw_mask: CFM_FACE | CFM_SIZE | CFM_CHARSET,
                y_height: pt * 20, // twips
                b_char_set: DEFAULT_CHARSET as u8,
                ..Default::default()
            };
            fill_face_name(&mut fmt.sz_face_name, face);
            SendMessageW(
                self.hwnd,
                EM_SETCHARFORMAT,
                SCF_DEFAULT,
                &fmt as *const CharFormat as LPARAM,
            );
            SendMessageW(
                self.hwnd,
                EM_SETCHARFORMAT,
                SCF_ALL,
                &fmt as *const CharFormat as LPARAM,
            );
            InvalidateRect(self.hwnd, std::ptr::null(), 1);
            UpdateWindow(self.hwnd);
        }
    }

    pub fn first_visible_line(&self) -> usize {
        unsafe { SendMessageW(self.hwnd, EM_GETFIRSTVISIBLELINE, 0, 0) as usize }
    }

    pub fn line_count(&self) -> usize {
        unsafe { SendMessageW(self.hwnd, EM_GETLINECOUNT, 0, 0) as usize }
    }

    pub fn line_start_index(&self, line: usize) -> isize {
        unsafe { SendMessageW(self.hwnd, EM_LINEINDEX, line, 0) }
    }

    pub fn is_logical_line_start(&self, char_idx: isize) -> bool {
        if char_idx <= 0 {
            return true;
        }
        unsafe {
            let mut buf = [0u16; 2];
            let mut tr = TextRange {
                chrg: CharRange {
                    cp_min: (char_idx - 1) as i32,
                    cp_max: char_idx as i32,
                },
                lpstr_text: buf.as_mut_ptr(),
            };
            let n = SendMessageW(
                self.hwnd,
                EM_GETTEXTRANGE,
                0,
                &mut tr as *mut TextRange as LPARAM,
            );
            n > 0 && buf[0] == ('\r' as u16)
        }
    }

    /// Logical 1-based line number corresponding to visual line `vis_line`.
    pub fn logical_line_number_at(&self, vis_line: usize) -> usize {
        if vis_line == 0 {
            return 1;
        }
        let idx = self.line_start_index(vis_line).max(0) as i32;
        if idx == 0 {
            return 1;
        }
        unsafe {
            let cap = idx as usize + 2;
            let mut buf = vec![0u16; cap];
            let mut tr = TextRange {
                chrg: CharRange {
                    cp_min: 0,
                    cp_max: idx,
                },
                lpstr_text: buf.as_mut_ptr(),
            };
            let n = SendMessageW(
                self.hwnd,
                EM_GETTEXTRANGE,
                0,
                &mut tr as *mut TextRange as LPARAM,
            );
            if n <= 0 {
                return 1;
            }
            let n = (n as usize).min(buf.len());
            1 + buf[..n].iter().filter(|&&c| c == '\r' as u16).count()
        }
    }

    /// Client-area pixel position of the start of `line` (0-based).
    /// Note: in RichEdit, EM_POSFROMCHAR (0x00D6) takes wParam=&mut POINTL, lParam=char_idx!
    pub fn line_pos(&self, line: usize) -> (i32, i32) {
        unsafe {
            let idx = SendMessageW(self.hwnd, EM_LINEINDEX, line, 0);
            if idx < 0 {
                return (0, 0);
            }
            let mut pt = POINTL { x: 0, y: 0 };
            SendMessageW(
                self.hwnd,
                EM_POSFROMCHAR,
                &mut pt as *mut POINTL as WPARAM,
                idx as LPARAM,
            );
            (pt.x, pt.y)
        }
    }

    pub fn client_height_px(&self) -> i32 {
        unsafe {
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetClientRect(self.hwnd, &mut rc);
            rc.bottom - rc.top
        }
    }

    pub fn has_focus(&self) -> bool {
        unsafe { GetFocus() == self.hwnd }
    }

    pub fn focus(&self) {
        unsafe {
            SetFocus(self.hwnd);
        }
    }

    /// Export full document (with RTL/Persian shaping via Uniscribe!) using Windows Print to PDF.
    pub fn export_pdf_print(
        &self,
        out_path: &Path,
        text: &str,
        font_face: &str,
        font_pt: i32,
        rtl: bool,
    ) -> Result<(), String> {
        unsafe {
            let driver = utf16_z("WINSPOOL");
            let printer = utf16_z("Microsoft Print to PDF");
            let hdc = CreateDCW(
                driver.as_ptr(),
                printer.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
            );
            if hdc.is_null() {
                return Err("Microsoft Print to PDF printer not available".into());
            }

            let hinst = GetModuleHandleW(std::ptr::null());
            let class = utf16_z("RICHEDIT50W");
            let tmp = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_CHILD | ES_MULTILINE as u32 | ES_WANTRETURN as u32,
                0,
                0,
                800,
                1000,
                self.parent,
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            if tmp.is_null() {
                DeleteDC(hdc);
                return Err("Failed to create print formatter".into());
            }

            let mut cf = CharFormat {
                dw_mask: CFM_FACE | CFM_SIZE | CFM_CHARSET | CFM_COLOR | CFM_BACKCOLOR,
                dw_effects: 0,
                y_height: font_pt.clamp(9, 18) * 20,
                b_char_set: DEFAULT_CHARSET as u8,
                cr_text_color: 0x0018_1818,
                cr_back_color: 0x00FF_FFFF,
                ..Default::default()
            };
            fill_face_name(&mut cf.sz_face_name, font_face);
            SendMessageW(
                tmp,
                EM_SETCHARFORMAT,
                SCF_DEFAULT,
                &cf as *const CharFormat as LPARAM,
            );
            SendMessageW(tmp, EM_SETBKGNDCOLOR, 0, 0x00FF_FFFF as LPARAM);

            let wide = utf16_z(&text.replace("\r\n", "\n").replace('\n', "\r"));
            SendMessageW(tmp, EM_SETSEL, 0, -1);
            SendMessageW(tmp, EM_REPLACESEL, 0, wide.as_ptr() as LPARAM);
            if rtl {
                SendMessageW(tmp, EM_SETSEL, 0, -1);
                let pf = ParaFormat2 {
                    dw_mask: PFM_RTLPARA,
                    w_effects: PFE_RTLPARA,
                    ..Default::default()
                };
                SendMessageW(
                    tmp,
                    EM_SETPARAFORMAT,
                    0,
                    &pf as *const ParaFormat2 as LPARAM,
                );
            }

            let gtl = GetTextLengthEx {
                flags: GTL_NUMCHARS,
                codepage: 1200,
            };
            let total = SendMessageW(
                tmp,
                EM_GETTEXTLENGTHEX,
                &gtl as *const GetTextLengthEx as WPARAM,
                0,
            ) as i32;

            let doc_name = utf16_z("IronPad");
            let out_w = utf16_z(&out_path.to_string_lossy());
            let di = DOCINFOW {
                cbSize: std::mem::size_of::<DOCINFOW>() as i32,
                lpszDocName: doc_name.as_ptr(),
                lpszOutput: out_w.as_ptr(),
                lpszDatatype: std::ptr::null(),
                fwType: 0,
            };
            let job = StartDocW(hdc, &di);
            if job <= 0 {
                DestroyWindow(tmp);
                DeleteDC(hdc);
                return Err("StartDocW failed".into());
            }

            let dpi_x = GetDeviceCaps(hdc, LOGPIXELSX as i32).max(72);
            let dpi_y = GetDeviceCaps(hdc, LOGPIXELSY as i32).max(72);
            let phys_w = GetDeviceCaps(hdc, PHYSICALWIDTH as i32).max(4800);
            let phys_h = GetDeviceCaps(hdc, PHYSICALHEIGHT as i32).max(6400);
            let w_tw = MulDiv(phys_w, 1440, dpi_x);
            let h_tw = MulDiv(phys_h, 1440, dpi_y);
            let margin = 900; // 0.625 inch

            SendMessageW(tmp, EM_FORMATRANGE, 0, 0);
            let mut pos = 0i32;
            loop {
                let mut fr = FormatRange {
                    hdc,
                    hdc_target: hdc,
                    rc: RECT {
                        left: margin,
                        top: margin,
                        right: w_tw - margin,
                        bottom: h_tw - margin,
                    },
                    rc_page: RECT {
                        left: 0,
                        top: 0,
                        right: w_tw,
                        bottom: h_tw,
                    },
                    chrg: CharRange {
                        cp_min: pos,
                        cp_max: total.max(1),
                    },
                };
                if StartPage(hdc) <= 0 {
                    break;
                }
                let next = SendMessageW(
                    tmp,
                    EM_FORMATRANGE,
                    1,
                    &mut fr as *mut FormatRange as LPARAM,
                ) as i32;
                EndPage(hdc);
                if total == 0 || next <= pos || next >= total {
                    break;
                }
                pos = next;
            }
            SendMessageW(tmp, EM_FORMATRANGE, 0, 0);
            EndDoc(hdc);
            DestroyWindow(tmp);
            DeleteDC(hdc);
            Ok(())
        }
    }

    /// Native "you have unsaved changes" prompt: Save / Don't save / Cancel.
    pub fn confirm_discard(parent: HWND, label: &str) -> Confirm {
        unsafe {
            let text = utf16_z(&format!("Save changes to \"{label}\" before closing?"));
            let caption = utf16_z("IronPad");
            match MessageBoxW(
                parent,
                text.as_ptr(),
                caption.as_ptr(),
                MB_YESNOCANCEL | MB_ICONWARNING,
            ) {
                6 => Confirm::Save,
                7 => Confirm::Discard,
                _ => Confirm::Cancel,
            }
        }
    }
}

/// Suspends RichEdit undo recording during programmatic formatting/coloring so
/// Ctrl+Z only undoes actual user edits.
struct UndoGuard {
    doc: *mut *const usize,
}

impl UndoGuard {
    unsafe fn suspend(hwnd: HWND) -> Option<Self> {
        unsafe {
            let mut ole: *mut *const usize = std::ptr::null_mut();
            SendMessageW(
                hwnd,
                EM_GETOLEINTERFACE,
                0,
                &mut ole as *mut *mut *const usize as LPARAM,
            );
            if ole.is_null() {
                return None;
            }
            type QiFn = unsafe extern "system" fn(
                *mut *const usize,
                *const [u8; 16],
                *mut *mut *const usize,
            ) -> i32;
            type RelFn = unsafe extern "system" fn(*mut *const usize) -> u32;
            type UndoFn = unsafe extern "system" fn(*mut *const usize, i32, *mut i32) -> i32;

            let vtbl = *ole;
            let qi: QiFn = std::mem::transmute(*vtbl.add(0));
            let rel: RelFn = std::mem::transmute(*vtbl.add(2));
            let mut doc: *mut *const usize = std::ptr::null_mut();
            let hr = qi(ole, &IID_ITEXT_DOCUMENT, &mut doc);
            rel(ole);
            if hr < 0 || doc.is_null() {
                return None;
            }
            let dvtbl = *doc;
            let undo_fn: UndoFn = std::mem::transmute(*dvtbl.add(22));
            let mut out = 0i32;
            let _ = undo_fn(doc, TOM_SUSPEND, &mut out);
            Some(Self { doc })
        }
    }
}

impl Drop for UndoGuard {
    fn drop(&mut self) {
        unsafe {
            type RelFn = unsafe extern "system" fn(*mut *const usize) -> u32;
            type UndoFn = unsafe extern "system" fn(*mut *const usize, i32, *mut i32) -> i32;
            let dvtbl = *self.doc;
            let undo_fn: UndoFn = std::mem::transmute(*dvtbl.add(22));
            let rel: RelFn = std::mem::transmute(*dvtbl.add(2));
            let mut out = 0i32;
            let _ = undo_fn(self.doc, TOM_RESUME, &mut out);
            rel(self.doc);
        }
    }
}

pub enum Confirm {
    Save,
    Discard,
    Cancel,
}

unsafe extern "system" fn parent_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CTLCOLOREDIT {
        unsafe {
            let hdc = wparam as HDC;
            SetTextColor(hdc, CURRENT_FG.load(Ordering::Relaxed));
            SetBkColor(hdc, CURRENT_BG.load(Ordering::Relaxed));
            return BG_BRUSH.load(Ordering::Relaxed) as LRESULT;
        }
    }
    if msg == WM_DROPFILES {
        unsafe {
            let hdrop = wparam as HDROP;
            let count = DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0);
            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0);
                if len > 0 {
                    let mut buf = vec![0u16; len as usize + 1];
                    DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32);
                    paths.push(PathBuf::from(String::from_utf16_lossy(
                        &buf[..len as usize],
                    )));
                }
            }
            DragFinish(hdrop);
            if let Ok(mut guard) = DROPPED_FILES.lock() {
                guard.extend(paths);
            }
            return 0;
        }
    }
    let orig = ORIG_PARENT_PROC.load(Ordering::Relaxed);
    unsafe {
        CallWindowProcW(
            Some(std::mem::transmute::<
                *mut c_void,
                unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
            >(orig)),
            hwnd,
            msg,
            wparam,
            lparam,
        )
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        let brush = BG_BRUSH.load(Ordering::Relaxed);
        if !brush.is_null() {
            unsafe {
                let mut rect = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if lparam != 0 {
                    rect = *(lparam as *const RECT);
                } else {
                    GetClientRect(hwnd, &mut rect);
                }
                FillRect(wparam as HDC, &rect, brush);
            }
            return 1;
        }
    }
    if msg == WM_MOUSEWHEEL {
        let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) < 0 };
        if ctrl {
            let delta = ((wparam >> 16) as u16) as i16;
            ACTION.store(
                if delta > 0 { ACT_ZOOM_IN } else { ACT_ZOOM_OUT },
                Ordering::Relaxed,
            );
            return 0;
        }
    }
    if msg == WM_KEYDOWN {
        let (ctrl, shift) = unsafe {
            (
                GetKeyState(VK_CONTROL as i32) < 0,
                GetKeyState(VK_SHIFT as i32) < 0,
            )
        };
        if !ctrl && wparam as u16 == VK_ESCAPE {
            ACTION.store(ACT_ESCAPE, Ordering::Relaxed);
        }
        if ctrl {
            let action = match wparam as u16 {
                x if x == VK_F => ACT_FIND,
                x if x == VK_G => ACT_GOTO_LINE,
                x if x == VK_W => ACT_CLOSE_TAB,
                x if x == VK_TAB => {
                    if shift {
                        ACT_PREV_TAB
                    } else {
                        ACT_NEXT_TAB
                    }
                }
                x if x == VK_OEM_PLUS || x == VK_ADD => ACT_ZOOM_IN,
                x if x == VK_OEM_MINUS || x == VK_SUBTRACT => ACT_ZOOM_OUT,
                x if x == VK_0 => ACT_ZOOM_RESET,
                x if x == VK_S => {
                    if shift {
                        ACT_SAVE_ALL
                    } else {
                        ACT_SAVE
                    }
                }
                x if x == VK_O => ACT_OPEN,
                x if x == VK_N => ACT_NEW,
                // RichEdit intercepts Ctrl+Z/Ctrl+Y natively; pass through!
                x if x == VK_Z || x == VK_Y => 0,
                _ => 0,
            };
            if action != 0 {
                ACTION.store(action, Ordering::Relaxed);
                return 0;
            }
        }
    }
    let orig = ORIG_PROC.load(Ordering::Relaxed);
    unsafe {
        CallWindowProcW(
            Some(std::mem::transmute::<
                *mut c_void,
                unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
            >(orig)),
            hwnd,
            msg,
            wparam,
            lparam,
        )
    }
}

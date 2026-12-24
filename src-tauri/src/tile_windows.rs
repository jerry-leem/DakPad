use std::sync::atomic::{AtomicU8, Ordering};

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetStockObject, Polygon,
    SelectObject, NULL_PEN, PAINTSTRUCT,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PostMessageW, HTCAPTION, WM_CLOSE, WM_KEYDOWN, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK,
    WM_PAINT,
};

static FOLD_KEY: AtomicU8 = AtomicU8::new(b'e');

const SUBCLASS_ID: usize = 1;

pub fn set_fold_key(key: u8) {
    FOLD_KEY.store(key, Ordering::Relaxed);
}

fn colorref(rgb: u32) -> COLORREF {
    ((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff)
}

fn shaded(rgb: u32) -> u32 {
    let dim = |c: u32| (c * 87 + 50) / 100;
    (dim((rgb >> 16) & 0xff) << 16) | (dim((rgb >> 8) & 0xff) << 8) | dim(rgb & 0xff)
}

unsafe extern "system" fn tile_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    rgb: usize,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let fold = ((rc.right - rc.left) as f64 * 0.28).round() as i32;
            let bg = CreateSolidBrush(colorref(rgb as u32));
            let dark = CreateSolidBrush(colorref(shaded(rgb as u32)));
            FillRect(hdc, &rc, bg);
            let pts = [
                POINT {
                    x: rc.right - fold,
                    y: rc.top,
                },
                POINT {
                    x: rc.right - fold,
                    y: rc.top + fold,
                },
                POINT {
                    x: rc.right,
                    y: rc.top + fold,
                },
            ];
            let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
            let old_brush = SelectObject(hdc, dark);
            Polygon(hdc, pts.as_ptr(), pts.len() as i32);
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            DeleteObject(bg);
            DeleteObject(dark);
            EndPaint(hwnd, &ps);
            0
        }
        // The whole tile is a caption: the system drags it and reports double clicks.
        WM_NCHITTEST => HTCAPTION as LRESULT,
        WM_NCLBUTTONDBLCLK => {
            // Handled here so DefWindowProcW cannot maximize the tile.
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
            0
        }
        WM_KEYDOWN => {
            let fold = FOLD_KEY.load(Ordering::Relaxed);
            let ctrl = GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000 != 0;
            let alt = GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000 != 0;
            let shift = GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000 != 0;
            if ctrl && !alt && !shift && wparam as u32 == u32::from(fold.to_ascii_uppercase()) {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                0
            } else {
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(tile_proc), SUBCLASS_ID);
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

pub unsafe fn install(hwnd: *mut core::ffi::c_void, rgb: u32) {
    SetWindowSubclass(hwnd, Some(tile_proc), SUBCLASS_ID, rgb as usize);
}

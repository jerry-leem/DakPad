use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};

use gtk::prelude::*;
use gtk::{gdk, glib};

static FOLD_KEY: AtomicU8 = AtomicU8::new(b'e');

pub fn set_fold_key(key: u8) {
    FOLD_KEY.store(key, Ordering::Relaxed);
}

fn base(rgb: u32) -> (f64, f64, f64) {
    let channel = |c: u32| c as f64 / 255.0;
    (
        channel((rgb >> 16) & 0xff),
        channel((rgb >> 8) & 0xff),
        channel(rgb & 0xff),
    )
}

fn shaded(rgb: u32) -> (f64, f64, f64) {
    let dim = |c: u32| (c * 87 + 50) / 100;
    let channel = |c: u32| dim(c) as f64 / 255.0;
    (
        channel((rgb >> 16) & 0xff),
        channel((rgb >> 8) & 0xff),
        channel(rgb & 0xff),
    )
}

/// Fills the tile window with `rgb` and a darker corner triangle, then wires drag,
/// double-click and Ctrl+fold-key to closing the window, which the app turns into
/// `expand()` (same flow as the mac/windows tiles).
pub fn install(win: &gtk::ApplicationWindow, vbox: &gtk::Box, side: i32, rgb: u32) {
    let area = gtk::DrawingArea::new();
    // A non-resizable GTK window takes its size from its content, not from the builder.
    area.set_size_request(side, side);
    area.add_events(
        gdk::EventMask::BUTTON_PRESS_MASK
            | gdk::EventMask::BUTTON_RELEASE_MASK
            | gdk::EventMask::BUTTON1_MOTION_MASK,
    );
    area.connect_draw(move |area, ctx| {
        let w = area.allocated_width() as f64;
        let h = area.allocated_height() as f64;
        let (r, g, b) = base(rgb);
        ctx.set_source_rgb(r, g, b);
        ctx.rectangle(0.0, 0.0, w, h);
        let _ = ctx.fill();
        let fold = (w * 0.28).round();
        let (r, g, b) = shaded(rgb);
        ctx.set_source_rgb(r, g, b);
        ctx.move_to(w - fold, 0.0);
        ctx.line_to(w - fold, fold);
        ctx.line_to(w, fold);
        ctx.close_path();
        let _ = ctx.fill();
        glib::Propagation::Stop
    });
    // The drag starts only once the pointer moves, so that a double click still arrives.
    let press: Rc<Cell<Option<(f64, f64)>>> = Rc::new(Cell::new(None));
    {
        let (press, win) = (Rc::clone(&press), win.clone());
        area.connect_button_press_event(move |_, event| {
            if event.button() == 1 {
                if event.event_type() == gdk::EventType::DoubleButtonPress {
                    press.set(None);
                    win.close();
                } else {
                    press.set(Some(event.root()));
                }
            }
            glib::Propagation::Stop
        });
    }
    {
        let (press, win) = (Rc::clone(&press), win.clone());
        area.connect_motion_notify_event(move |area, event| {
            if let Some((x, y)) = press.get() {
                let (to_x, to_y) = event.root();
                if area.drag_check_threshold(x as i32, y as i32, to_x as i32, to_y as i32) {
                    press.set(None);
                    win.begin_move_drag(1, x as i32, y as i32, event.time());
                }
            }
            glib::Propagation::Stop
        });
    }
    area.connect_button_release_event(move |_, _| {
        press.set(None);
        glib::Propagation::Stop
    });
    // The drawing area is not focusable, so keys reach the toplevel window.
    {
        let win = win.clone();
        win.connect_key_press_event(move |win, event| {
            let mods = event.state();
            if !mods.contains(gdk::ModifierType::CONTROL_MASK)
                || mods.contains(gdk::ModifierType::MOD1_MASK)
                || mods.contains(gdk::ModifierType::SHIFT_MASK)
            {
                return glib::Propagation::Proceed;
            }
            let fold = FOLD_KEY.load(Ordering::Relaxed) as char;
            if event
                .keyval()
                .to_unicode()
                .is_some_and(|c| c.eq_ignore_ascii_case(&fold))
            {
                win.close();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    vbox.pack_start(&area, true, true, 0);
    area.show();
}

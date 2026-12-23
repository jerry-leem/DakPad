use std::{
    sync::mpsc::{channel, Sender},
    time::Duration,
};
use tauri::{AppHandle, Manager, PhysicalPosition, Window};

pub fn tile_side(height: u32, scale: f64) -> f64 {
    (height as f64 / scale / 27.).round().clamp(32., 48.) / 2.
}

pub fn side_at(app: &AppHandle, position: Option<(i32, i32)>) -> tauri::Result<f64> {
    let monitor = match position {
        Some((x, y)) => app.monitor_from_point(x as f64, y as f64)?,
        None => None,
    }
    .or(app.primary_monitor()?);
    Ok(monitor.map_or(20., |m| tile_side(m.size().height, m.scale_factor())))
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn read(win: &Window) -> tauri::Result<Self> {
        let p = win.outer_position()?;
        let size = win.outer_size()?;
        Ok(Self {
            x: p.x,
            y: p.y,
            w: size.width as i32,
            h: size.height as i32,
        })
    }

    fn snap(self, others: &[Self], margin: i32) -> Option<(i32, i32)> {
        let Self { x, y, w, h } = self;
        let mut best = None;
        let mut distance = i32::MAX;
        let mut candidate = |a: i32, b: i32| {
            let dx = (a - x).abs();
            let dy = (b - y).abs();
            if dx <= margin
                && dy <= margin
                && dx + dy < distance
                && !others
                    .iter()
                    .any(|r| a < r.x + r.w && a + w > r.x && b < r.y + r.h && b + h > r.y)
            {
                best = Some((a, b));
                distance = dx + dy;
            }
        };
        let align = |v: i32, start: i32, end: i32| {
            if (v - start).abs() <= margin {
                start
            } else if (v - end).abs() <= margin {
                end
            } else {
                v
            }
        };
        for r in others {
            if y + h > r.y && y < r.y + r.h {
                let b = align(y, r.y, r.y + r.h - h);
                candidate(r.x - w, b);
                candidate(r.x + r.w, b);
            }
            if x + w > r.x && x < r.x + r.w {
                let a = align(x, r.x, r.x + r.w - w);
                candidate(a, r.y - h);
                candidate(a, r.y + r.h);
            }
        }
        best.filter(|p| *p != (x, y))
    }
}

fn settle(win: &Window) -> tauri::Result<()> {
    if !win.is_visible()? {
        return Ok(());
    }
    let mut rect = Rect::read(win)?;
    let scale = win.scale_factor()?;
    let id = win.label().strip_prefix("tile-").unwrap_or(win.label());
    let folded = win
        .state::<crate::notes::Desktop>()
        .notes
        .lock()
        .unwrap()
        .get(id)
        .is_some_and(|n| n.folded);
    if folded {
        let side = side_at(win.app_handle(), Some((rect.x, rect.y)))?;
        if rect.w != (side * scale).round() as i32 {
            let size = tauri::LogicalSize::new(side, side);
            win.set_min_size(Some(size))?;
            win.set_size(size)?;
            rect = Rect::read(win)?;
        }
    }
    let peers = win
        .windows()
        .into_values()
        .filter(|w| {
            w.label() != win.label()
                && w.is_visible().unwrap_or(false)
                && !w.is_minimized().unwrap_or(true)
        })
        .filter_map(|w| Rect::read(&w).ok())
        .collect::<Vec<_>>();
    if let Some((x, y)) = rect.snap(&peers, (10. * scale).round() as i32) {
        win.set_position(PhysicalPosition::new(x, y))?;
    }
    Ok(())
}

pub fn movement_queue() -> Sender<Window> {
    let (tx, rx) = channel::<Window>();
    std::thread::spawn(move || {
        while let Ok(mut window) = rx.recv() {
            while let Ok(next) = rx.recv_timeout(Duration::from_millis(110)) {
                window = next;
            }
            if let Err(err) = settle(&window) {
                eprintln!("{err}");
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(x: i32, y: i32) -> Rect {
        Rect { x, y, w: 40, h: 40 }
    }

    #[test]
    fn scales_logical_size() {
        assert_eq!(tile_side(720, 1.), 16.);
        assert_eq!(tile_side(2160, 2.), 20.);
        assert_eq!(tile_side(4320, 2.), 24.);
    }

    #[test]
    fn diagonal_gap_does_not_pull_a_tile_sideways() {
        let fixed = Rect {
            x: 100,
            y: 100,
            w: 24,
            h: 24,
        };
        let diagonal = Rect {
            x: 126,
            y: 128,
            ..fixed
        };
        assert_eq!(diagonal.snap(&[fixed], 10), None);
    }

    #[test]
    fn magnetic_edges() {
        let small = Rect {
            x: 100,
            y: 110,
            w: 24,
            h: 24,
        };
        assert_eq!(
            Rect {
                x: 128,
                y: 106,
                ..small
            }
            .snap(&[small], 10),
            Some((124, 110))
        );
        let neighbors = [tile(100, 100)];
        for (x, y, expected) in [
            (57, 103, (60, 100)),
            (141, 96, (140, 100)),
            (106, 58, (100, 60)),
            (103, 147, (100, 140)),
        ] {
            assert_eq!(tile(x, y).snap(&neighbors, 10), Some(expected));
        }
        assert_eq!(tile(152, 100).snap(&neighbors, 10), None);
        assert_eq!(tile(140, 100).snap(&neighbors, 10), None);
        assert_eq!(
            tile(142, 100).snap(&[tile(100, 100), tile(140, 100)], 10),
            None
        );
        assert_eq!(
            tile(94, 180).snap(
                &[Rect {
                    x: 140,
                    y: 100,
                    w: 340,
                    h: 280
                }],
                10
            ),
            Some((100, 180))
        );
    }
}

//! Avatar pictures and their placement: one embedded PNG per worktree dir
//! name, decoded once at start-up with rounded corners, and placed on the
//! cells the view reserves. See `internal/tui/avatars/README.md` for the
//! artwork and its generation.

use std::io::Cursor;

use png::{ColorType, Transformations};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

/// Picture sizes in cells. An agent's card shows the large picture; chat
/// bubbles and kanban cards show the same pictures at the small size.
pub const AVATAR_COLS: i32 = 4;
pub const AVATAR_ROWS: i32 = 2;
pub const MINI_AVATAR_COLS: i32 = 2;
pub const MINI_AVATAR_ROWS: i32 = 1;

/// Embedded PNGs, one per worktree dir name (base of cwd), in the same order
/// and with the same seeds as the Go avatars.
const SOURCES: [(&str, &[u8]); 4] = [
    ("david", include_bytes!("avatars/david.png")),
    ("jon", include_bytes!("avatars/jon.png")),
    ("lili", include_bytes!("avatars/lili.png")),
    ("mveek", include_bytes!("avatars/mveek.png")),
];

/// A decoded picture with rounded corners, RGBA8.
#[derive(Debug, Clone)]
pub struct Avatar {
    pub name: &'static str,
    /// Kitty image ID; unique per process.
    pub id: u32,
    pub width: u32,
    pub height: u32,
    /// RGBA, row-major, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

impl Avatar {
    /// The RGBA pixel at (x, y); clamped to the picture's bounds.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        let i = ((y * self.width + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
    }
}

/// Decodes and rounds every embedded picture. Panics on a corrupt embedded
/// PNG, as Go's `init` does.
pub fn load() -> Vec<Avatar> {
    let base = kitty_id_base();
    SOURCES
        .iter()
        .enumerate()
        .map(|(i, &(name, data))| {
            let (width, height, mut rgba) =
                decode_png(data).unwrap_or_else(|e| panic!("avatar {name}: {e}"));
            round_corners(&mut rgba, width, height);
            Avatar {
                name,
                id: (base << 24) | (i as u32 + 1),
                width,
                height,
                rgba,
            }
        })
        .collect()
}

/// A random non-zero high byte for this process's Kitty image IDs, so two
/// programs on screen don't replace each other's pictures.
fn kitty_id_base() -> u32 {
    use std::io::Read;
    let mut b = [0u8; 1];
    let random = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_ok();
    let v = if random {
        b[0]
    } else {
        (std::process::id() & 0xFF) as u8
    };
    u32::from(v.max(1))
}

/// Decodes a PNG into RGBA8. Colour types other than `Rgba` and `Rgb` are
/// expanded by the decoder (`Transformations::normalize_to_color8`), or
/// rejected when they still don't yield RGB(A).
fn decode_png(data: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut dec = png::Decoder::new(Cursor::new(data));
    dec.set_transformations(Transformations::normalize_to_color8());
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let size = reader.output_buffer_size().ok_or("image too large")?;
    let mut buf = vec![0u8; size];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let n = info.buffer_size();
    let rgba = match info.color_type {
        ColorType::Rgba => buf[..n].to_vec(),
        ColorType::Rgb => {
            let mut v = Vec::with_capacity(info.width as usize * info.height as usize * 4);
            for p in buf[..n].chunks_exact(3) {
                v.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
            v
        }
        other => return Err(format!("unsupported colour type {other:?}")),
    };
    Ok((info.width, info.height, rgba))
}

/// Makes the corners of a RGBA picture transparent, so each picture reads as
/// a rounded tile. The radius is a quarter of the shorter side.
pub fn round_corners(rgba: &mut [u8], w: u32, h: u32) {
    let r = f64::from(w.min(h)) / 4.0;
    for y in 0..h {
        for x in 0..w {
            if !inside_rounded(f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(w), f64::from(h), r) {
                let i = ((y * w + x) * 4) as usize + 3;
                rgba[i] = 0;
            }
        }
    }
}

/// Reports whether (x, y) lies inside a w x h rectangle with corners of
/// radius r.
pub fn inside_rounded(x: f64, y: f64, w: f64, h: f64, r: f64) -> bool {
    let cx = r.max(x.min(w - r));
    let cy = r.max(y.min(h - r));
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= r * r
}

/// Where an agent's picture goes in a pane's content: x, y in cells from the
/// content's top left, cols x rows cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub cols: i32,
    pub rows: i32,
}

/// An avatar picture's absolute cell position on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    /// Worktree dir name of the picture.
    pub name: String,
    /// Cell column of the picture's left edge, from the screen's left.
    pub col: u16,
    /// Cell row of the picture's top edge, from the screen's top.
    pub row: u16,
    pub cols: u16,
    pub rows: u16,
}

/// Turns a pane's slots into absolute placements for a pane whose outer box is
/// w x h cells at (x0, y0). A picture with no image, or one that does not fit
/// inside the pane's border, is dropped.
pub fn place(
    slots: &[Slot],
    x0: i32,
    y0: i32,
    w: i32,
    h: i32,
    pics: &[Avatar],
) -> Vec<Placement> {
    let mut out = Vec::with_capacity(slots.len());
    for s in slots {
        if !pics.iter().any(|p| p.name == s.name) {
            continue;
        }
        if s.x < 0 || s.y < 0 || s.x + s.cols > w - 2 || s.y + s.rows > h - 2 {
            continue;
        }
        out.push(Placement {
            name: s.name.clone(),
            col: (x0 + 1 + s.x).max(0) as u16,
            row: (y0 + 1 + s.y).max(0) as u16,
            cols: s.cols.max(0) as u16,
            rows: s.rows.max(0) as u16,
        });
    }
    out
}

/// Draws the pictures as half blocks, for hosts without the Kitty graphics
/// protocol: each cell shows two vertically stacked pixels as `▀`, the top
/// pixel as the foreground and the bottom pixel as the background.
pub struct HalfBlocks<'a> {
    pub placements: &'a [Placement],
    pub pics: &'a [Avatar],
}

impl Widget for HalfBlocks<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        for p in self.placements {
            let Some(pic) = self.pics.iter().find(|a| a.name == p.name) else {
                continue;
            };
            if p.cols == 0 || p.rows == 0 {
                continue;
            }
            let cols = u32::from(p.cols);
            let rows = u32::from(p.rows);
            for dy in 0..rows {
                for dx in 0..cols {
                    let x = p.col + dx as u16;
                    let y = p.row + dy as u16;
                    if x < area.x || x >= area.right() || y < area.y || y >= area.bottom() {
                        continue;
                    }
                    let sx = (dx * pic.width) / cols;
                    let top_y = ((2 * dy) * pic.height) / (2 * rows);
                    let bottom_y = ((2 * dy + 1) * pic.height) / (2 * rows);
                    let top = pic.pixel(sx, top_y);
                    let bottom = pic.pixel(sx, bottom_y);
                    if let Some(cell) = buf.cell_mut((x, y)) {
                        cell.set_symbol("▀");
                        cell.set_style(
                            Style::default()
                                .fg(Color::Rgb(top[0], top[1], top[2]))
                                .bg(Color::Rgb(bottom[0], bottom[1], bottom[2])),
                        );
                    }
                }
            }
        }
    }
}

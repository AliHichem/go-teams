//! Avatar pictures, generated procedurally: a seeded critter per worktree
//! dir name (base of cwd), drawn pixel by pixel and cached by the app. No
//! image files: the same name always yields the same picture, on every run
//! and machine, because the seed is an FNV-1a hash of the name fed to a
//! small integer PRNG. The five known worktrees have hand-tuned specs
//! matching the DiceBear critters this replaced; any other name gets a
//! seeded combination of the same traits (body shape, topper, eyes,
//! mouth). Pictures are placed on the cells the view reserves, with
//! rounded corners.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

/// Picture sizes in cells. An agent's card shows the large picture; chat
/// bubbles show the same pictures at the small size.
pub const AVATAR_COLS: i32 = 4;
pub const AVATAR_ROWS: i32 = 2;
pub const MINI_AVATAR_COLS: i32 = 2;
pub const MINI_AVATAR_ROWS: i32 = 1;

/// Generated picture size in pixels.
pub const SIZE: u32 = 128;

/// A generated picture with rounded corners, RGBA8.
#[derive(Debug, Clone)]
pub struct Avatar {
    pub name: String,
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
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

/// A random non-zero high byte for Kitty image IDs, so two programs on
/// screen don't replace each other's pictures.
pub fn id_base() -> u32 {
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

/// SplitMix64: a tiny deterministic PRNG. Integer-only, so the sequence is
/// identical on every platform.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// FNV-1a 64 of the name: the generator seed.
fn seed_of(name: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[derive(Clone, Copy)]
enum Shape {
    /// Tall capsule from near the top to the bottom edge.
    Tall,
    /// Wide rounded square.
    Square,
    /// Dome: rounded top, straight lower sides.
    Dome,
    /// Round head on a wider base.
    Round,
}

#[derive(Clone, Copy)]
enum Topper {
    None,
    RoundEars([u8; 3]),
    PointyEars([u8; 3]),
    Horns([u8; 3]),
    Antenna([u8; 3]),
}

#[derive(Clone, Copy)]
enum Eyes {
    Closed,
    BigWhite,
    Chevrons,
    Dots,
    OneBig,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mouth {
    Cat,
    Teeth,
    Smile,
    Frown,
    Zigzag,
}

/// Everything the painter needs for one critter.
#[derive(Clone, Copy)]
struct Spec {
    bg: [u8; 3],
    body: [u8; 3],
    /// Light accent: cheeks, spots, belly patch, square bump.
    light: [u8; 3],
    shape: Shape,
    topper: Topper,
    eyes: Eyes,
    mouth: Mouth,
    cheeks: bool,
    spots: bool,
    belly: bool,
    /// A light zigzag line low on the body (lili).
    zigzag: bool,
    /// A lighter rounded bump behind the top of a square body.
    bump: bool,
    hair: Option<[u8; 3]>,
}

/// (background, body, light accent) triples for seeded specs.
const PALETTES: [([u8; 3], [u8; 3], [u8; 3]); 12] = [
    ([242, 227, 198], [176, 125, 79], [234, 217, 190]),
    ([221, 232, 208], [122, 155, 118], [230, 239, 217]),
    ([246, 217, 223], [201, 123, 138], [249, 227, 231]),
    ([214, 228, 240], [110, 143, 178], [226, 237, 247]),
    ([231, 223, 242], [155, 131, 184], [239, 233, 248]),
    ([253, 235, 200], [217, 164, 65], [252, 239, 210]),
    ([223, 240, 238], [95, 163, 154], [231, 244, 242]),
    ([232, 227, 218], [138, 127, 114], [240, 235, 227]),
    ([198, 32, 120], [183, 189, 233], [214, 218, 245]),
    ([111, 31, 216], [245, 178, 107], [250, 205, 150]),
    ([8, 102, 90], [127, 230, 214], [170, 242, 228]),
    ([13, 103, 150], [183, 189, 233], [214, 218, 245]),
];

const DARK: [u8; 3] = [43, 36, 45];
const WHITE: [u8; 3] = [250, 250, 250];

/// Hand-tuned specs for the known worktrees, matching the DiceBear
/// critters they had as PNGs. `None` falls back to a seeded spec.
fn known_spec(name: &str) -> Option<Spec> {
    let base = Spec {
        bg: [0, 0, 0],
        body: [0, 0, 0],
        light: [0, 0, 0],
        shape: Shape::Dome,
        topper: Topper::None,
        eyes: Eyes::Dots,
        mouth: Mouth::Smile,
        cheeks: false,
        spots: false,
        belly: false,
        zigzag: false,
        bump: false,
        hair: None,
    };
    let s = match name {
        "mveek" => Spec {
            bg: [198, 32, 120],
            body: [183, 189, 233],
            light: [214, 218, 245],
            shape: Shape::Tall,
            topper: Topper::Horns([127, 227, 245]),
            eyes: Eyes::Closed,
            mouth: Mouth::Cat,
            spots: true,
            ..base
        },
        "david" => Spec {
            bg: [198, 58, 18],
            body: [243, 158, 205],
            light: [250, 180, 216],
            shape: Shape::Square,
            eyes: Eyes::BigWhite,
            mouth: Mouth::Teeth,
            bump: true,
            ..base
        },
        "lili" => Spec {
            bg: [13, 103, 150],
            body: [183, 189, 233],
            light: [214, 218, 245],
            shape: Shape::Dome,
            eyes: Eyes::BigWhite,
            mouth: Mouth::Smile,
            cheeks: true,
            zigzag: true,
            ..base
        },
        "jon" => Spec {
            bg: [111, 31, 216],
            body: [245, 178, 107],
            light: [250, 205, 150],
            shape: Shape::Dome,
            topper: Topper::Antenna([245, 200, 60]),
            eyes: Eyes::Chevrons,
            mouth: Mouth::Frown,
            cheeks: true,
            spots: true,
            ..base
        },
        "go-teams" => Spec {
            bg: [8, 102, 90],
            body: [127, 230, 214],
            light: [170, 242, 228],
            shape: Shape::Square,
            topper: Topper::Horns([245, 166, 75]),
            eyes: Eyes::OneBig,
            mouth: Mouth::Smile,
            cheeks: true,
            belly: true,
            ..base
        },
        _ => return None,
    };
    Some(s)
}

fn seeded_spec(rng: &mut Rng) -> Spec {
    let (bg, body, light) = PALETTES[rng.below(PALETTES.len() as u64) as usize];
    let shape = [Shape::Tall, Shape::Square, Shape::Dome, Shape::Round][rng.below(4) as usize];
    let accent = light;
    let topper = match rng.below(5) {
        0 => Topper::RoundEars(body),
        1 => Topper::PointyEars(body),
        2 => Topper::Horns(accent),
        3 => Topper::Antenna(accent),
        _ => Topper::None,
    };
    let eyes = [Eyes::Closed, Eyes::BigWhite, Eyes::Chevrons, Eyes::Dots][rng.below(4) as usize];
    let mouth = [
        Mouth::Cat,
        Mouth::Teeth,
        Mouth::Smile,
        Mouth::Frown,
        Mouth::Zigzag,
    ][rng.below(5) as usize];
    Spec {
        bg,
        body,
        light,
        shape,
        topper,
        eyes,
        mouth,
        cheeks: rng.below(2) == 1,
        spots: rng.below(2) == 1,
        belly: rng.below(2) == 1,
        zigzag: rng.below(3) == 0,
        bump: matches!(shape, Shape::Square) && rng.below(2) == 1,
        hair: if rng.below(3) == 0 { Some(DARK) } else { None },
    }
}

fn in_ellipse(px: f64, py: f64, cx: f64, cy: f64, rx: f64, ry: f64) -> bool {
    let dx = (px - cx) / rx;
    let dy = (py - cy) / ry;
    dx * dx + dy * dy <= 1.0
}

fn in_rrect(px: f64, py: f64, x: f64, y: f64, w: f64, h: f64, r: f64) -> bool {
    inside_rounded(px - x, py - y, w, h, r)
}

fn seg_dist(px: f64, py: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        ((px - a.0) * dx + (py - a.1) * dy) / len2
    }
    .clamp(0.0, 1.0);
    let (qx, qy) = (a.0 + t * dx, a.1 + t * dy);
    ((px - qx) * (px - qx) + (py - qy) * (py - qy)).sqrt()
}

fn on_polyline(px: f64, py: f64, pts: &[(f64, f64)], half_width: f64) -> bool {
    pts.windows(2)
        .any(|w| seg_dist(px, py, w[0], w[1]) <= half_width)
}

/// Points along an elliptical arc from `a0` to `a1` degrees (y grows down).
fn arc(cx: f64, cy: f64, rx: f64, ry: f64, a0: f64, a1: f64) -> Vec<(f64, f64)> {
    let n = 16;
    (0..=n)
        .map(|i| {
            let a = (a0 + (a1 - a0) * i as f64 / n as f64).to_radians();
            (cx + rx * a.cos(), cy + ry * a.sin())
        })
        .collect()
}

/// Generates the avatar for `name` at `id`.
pub fn generate(name: &str, id: u32) -> Avatar {
    let mut rng = Rng(seed_of(name));
    let spec = known_spec(name).unwrap_or_else(|| seeded_spec(&mut rng));
    let cx = 64.0;
    let (eye_y, mouth_y) = match spec.shape {
        Shape::Tall => (60.0, 86.0),
        Shape::Square => (74.0, 100.0),
        Shape::Dome => (74.0, 100.0),
        Shape::Round => (66.0, 90.0),
    };
    // Stroke paths for eyes and mouth, built once and tested per pixel.
    let mut dark_strokes: Vec<(Vec<(f64, f64)>, f64)> = Vec::new();
    let mut light_strokes: Vec<(Vec<(f64, f64)>, f64)> = Vec::new();
    match spec.eyes {
        Eyes::Closed => {
            for ex in [cx - 20.0, cx + 20.0] {
                dark_strokes.push((arc(ex, eye_y - 3.0, 11.0, 6.0, 15.0, 165.0), 3.0));
            }
        }
        Eyes::Chevrons => {
            dark_strokes.push((
                vec![
                    (cx - 30.0, eye_y - 8.0),
                    (cx - 12.0, eye_y),
                    (cx - 30.0, eye_y + 8.0),
                ],
                3.5,
            ));
            dark_strokes.push((
                vec![
                    (cx + 30.0, eye_y - 8.0),
                    (cx + 12.0, eye_y),
                    (cx + 30.0, eye_y + 8.0),
                ],
                3.5,
            ));
        }
        _ => {}
    }
    match spec.mouth {
        Mouth::Cat => {
            dark_strokes.push((arc(cx - 7.0, mouth_y - 3.0, 7.0, 5.0, 15.0, 165.0), 2.5));
            dark_strokes.push((arc(cx + 7.0, mouth_y - 3.0, 7.0, 5.0, 15.0, 165.0), 2.5));
        }
        Mouth::Smile => {
            dark_strokes.push((arc(cx, mouth_y - 8.0, 14.0, 8.0, 20.0, 160.0), 3.0));
        }
        Mouth::Frown => {
            dark_strokes.push((arc(cx, mouth_y + 8.0, 13.0, 7.0, 200.0, 340.0), 3.0));
        }
        Mouth::Zigzag => {
            let pts = (0..=6)
                .map(|i| {
                    (
                        cx - 18.0 + 6.0 * i as f64,
                        mouth_y + if i % 2 == 0 { 0.0 } else { 5.0 },
                    )
                })
                .collect();
            light_strokes.push((pts, 2.5));
        }
        Mouth::Teeth => {}
    }

    if spec.zigzag && spec.mouth != Mouth::Zigzag {
        let zy = mouth_y + 16.0;
        let pts = (0..=6)
            .map(|i| {
                (
                    cx - 18.0 + 6.0 * i as f64,
                    zy + if i % 2 == 0 { 0.0 } else { 5.0 },
                )
            })
            .collect();
        light_strokes.push((pts, 2.5));
    }

    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let mut c = spec.bg;
            // Topper behind the body: ears and horns.
            match spec.topper {
                Topper::RoundEars(col) => {
                    if in_ellipse(px, py, 30.0, 34.0, 16.0, 16.0)
                        || in_ellipse(px, py, 98.0, 34.0, 16.0, 16.0)
                    {
                        c = col;
                    }
                }
                Topper::PointyEars(col) | Topper::Horns(col) => {
                    // Tapered triangles, apex up.
                    let horn = |hcx: f64| {
                        py >= 2.0 && py <= 42.0 && (px - hcx).abs() <= 3.0 + (py - 2.0) * 0.30
                    };
                    if horn(30.0) || horn(98.0) {
                        c = col;
                    }
                }
                _ => {}
            }
            // Body shape.
            let in_body = match spec.shape {
                Shape::Tall => in_rrect(px, py, 23.0, 16.0, 82.0, 116.0, 41.0),
                Shape::Square => in_rrect(px, py, 16.0, 36.0, 96.0, 96.0, 12.0),
                Shape::Dome => in_rrect(px, py, 10.0, 36.0, 108.0, 96.0, 52.0),
                Shape::Round => {
                    in_ellipse(px, py, cx, 62.0, 44.0, 42.0)
                        || in_rrect(px, py, 26.0, 84.0, 76.0, 48.0, 18.0)
                }
            };
            if spec.bump && in_rrect(px, py, 42.0, 8.0, 44.0, 42.0, 10.0) {
                c = spec.light;
            }
            if in_body {
                c = spec.body;
            }
            // Hair cap over the body's top front.
            if let Some(hair) = spec.hair {
                let wave = ((x / 9) % 2) as f64 * 5.0;
                let top = match spec.shape {
                    Shape::Tall => 22.0,
                    Shape::Square => 42.0,
                    Shape::Dome => 48.0,
                    Shape::Round => 30.0,
                };
                if in_body && py < top + wave {
                    c = hair;
                }
            }
            // Antenna over the top.
            if let Topper::Antenna(col) = spec.topper {
                if (px - cx).abs() <= 3.0 && py >= 14.0 && py <= 46.0 {
                    c = col;
                }
                if in_ellipse(px, py, cx, 12.0, 10.0, 10.0) {
                    c = col;
                }
            }
            // Cheeks, belly, spots (in light accent).
            if in_body && spec.cheeks {
                if in_ellipse(px, py, 34.0, eye_y + 20.0, 9.0, 6.0)
                    || in_ellipse(px, py, 94.0, eye_y + 20.0, 9.0, 6.0)
                {
                    c = spec.light;
                }
            }
            if in_body && spec.belly && in_rrect(px, py, 46.0, 112.0, 36.0, 10.0, 5.0) {
                c = spec.light;
            }
            if in_body && spec.spots {
                for (sx, sy) in [(48.0, 108.0), (64.0, 102.0), (80.0, 112.0)] {
                    if in_ellipse(px, py, sx, sy, 4.5, 4.5) {
                        c = spec.light;
                    }
                }
            }
            // Eyes.
            match spec.eyes {
                Eyes::BigWhite => {
                    for ex in [cx - 21.0, cx + 21.0] {
                        if in_ellipse(px, py, ex, eye_y, 12.0, 12.0) {
                            c = WHITE;
                        }
                        if in_ellipse(px, py, ex + 1.5, eye_y + 1.5, 6.0, 6.0) {
                            c = DARK;
                        }
                    }
                }
                Eyes::OneBig => {
                    if in_ellipse(px, py, cx, eye_y - 4.0, 17.0, 17.0) {
                        c = WHITE;
                    }
                    if in_ellipse(px, py, cx + 2.0, eye_y - 2.0, 8.0, 8.0) {
                        c = DARK;
                    }
                }
                Eyes::Dots => {
                    if in_ellipse(px, py, cx - 18.0, eye_y, 5.0, 5.0)
                        || in_ellipse(px, py, cx + 18.0, eye_y, 5.0, 5.0)
                    {
                        c = DARK;
                    }
                }
                Eyes::Closed | Eyes::Chevrons => {}
            }
            // Mouth: teeth are shapes, the rest are strokes.
            if spec.mouth == Mouth::Teeth
                && in_rrect(px, py, cx - 14.0, mouth_y - 8.0, 28.0, 17.0, 7.0)
            {
                c = DARK;
                for tx in [cx - 8.0, cx + 2.0] {
                    if px >= tx && px <= tx + 6.0 && py >= mouth_y - 8.0 && py <= mouth_y - 1.0 {
                        c = WHITE;
                    }
                }
            }
            for (pts, hw) in &dark_strokes {
                if on_polyline(px, py, pts, *hw) {
                    c = DARK;
                }
            }
            for (pts, hw) in &light_strokes {
                if in_body && on_polyline(px, py, pts, *hw) {
                    c = spec.light;
                }
            }
            let i = ((y * SIZE + x) * 4) as usize;
            rgba[i..i + 3].copy_from_slice(&c);
            rgba[i + 3] = 255;
        }
    }
    round_corners(&mut rgba, SIZE, SIZE);
    Avatar {
        name: name.to_string(),
        id,
        width: SIZE,
        height: SIZE,
        rgba,
    }
}

/// Makes the corners of a RGBA picture transparent, so each picture reads as
/// a rounded tile. The radius is a quarter of the shorter side.
pub fn round_corners(rgba: &mut [u8], w: u32, h: u32) {
    let r = f64::from(w.min(h)) / 4.0;
    for y in 0..h {
        for x in 0..w {
            if !inside_rounded(
                f64::from(x) + 0.5,
                f64::from(y) + 0.5,
                f64::from(w),
                f64::from(h),
                r,
            ) {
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
/// w x h cells at (x0, y0). A picture that does not fit inside the pane's
/// border is dropped.
pub fn place(slots: &[Slot], x0: i32, y0: i32, w: i32, h: i32, pics: &[Avatar]) -> Vec<Placement> {
    place_in(slots, x0 + 1, y0 + 1, w - 2, h - 2, pics)
}

/// Like [place], for slots in a content rect at (x0, y0), w x h, with no
/// border around it.
pub fn place_in(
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
        if s.x < 0 || s.y < 0 || s.x + s.cols > w || s.y + s.rows > h {
            continue;
        }
        out.push(Placement {
            name: s.name.clone(),
            col: (x0 + s.x).max(0) as u16,
            row: (y0 + s.y).max(0) as u16,
            cols: s.cols.max(0) as u16,
            rows: s.rows.max(0) as u16,
        });
    }
    out
}

/// Average colour of the picture region [x0,x1)×[y0,y1) when its average
/// alpha reaches a third of opaque; alpha-weighted, 3×3 samples. None
/// below that coverage.
fn quadrant(pic: &Avatar, x0: u32, x1: u32, y0: u32, y1: u32) -> Option<[u8; 3]> {
    let (mut r, mut g, mut b, mut a) = (0u64, 0u64, 0u64, 0u64);
    for sy in 0..3 {
        for sx in 0..3 {
            let x = x0 + (2 * sx + 1) * (x1 - x0) / 6;
            let y = y0 + (2 * sy + 1) * (y1 - y0) / 6;
            let p = pic.pixel(x, y);
            let w = u64::from(p[3]);
            r += u64::from(p[0]) * w;
            g += u64::from(p[1]) * w;
            b += u64::from(p[2]) * w;
            a += w;
        }
    }
    if a < 3 * 85 {
        return None;
    }
    Some([(r / a) as u8, (g / a) as u8, (b / a) as u8])
}

/// Draws the pictures as half blocks, for hosts without the Kitty graphics
/// protocol: each cell shows two vertically stacked pixels as `▀`/`▄`, a
/// half filled by its coverage (see `quadrant`), empty halves left as the
/// terminal background.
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
                    // Each cell shows two half-pixels; a half is filled by
                    // its coverage, not a single sample point — a frame
                    // icon sampled at points reads as four corner pixels
                    // (a hollow square), by coverage it reads solid.
                    let x0 = (dx * pic.width) / cols;
                    let x1 = (((dx + 1) * pic.width) / cols).max(x0 + 1);
                    let ty0 = ((2 * dy) * pic.height) / (2 * rows);
                    let ty1 = (((2 * dy + 1) * pic.height) / (2 * rows)).max(ty0 + 1);
                    let by0 = ty1;
                    let by1 = (((2 * dy + 2) * pic.height) / (2 * rows)).max(by0 + 1);
                    let top = quadrant(pic, x0, x1, ty0, ty1);
                    let bottom = quadrant(pic, x0, x1, by0, by1);
                    let rgb = |c: [u8; 3]| Color::Rgb(c[0], c[1], c[2]);
                    if let Some(cell) = buf.cell_mut((x, y)) {
                        match (top, bottom) {
                            (Some(t), Some(b)) => {
                                cell.set_symbol("▀");
                                cell.set_style(Style::default().fg(rgb(t)).bg(rgb(b)));
                            }
                            (Some(t), None) => {
                                cell.set_symbol("▀");
                                cell.set_style(Style::default().fg(rgb(t)).bg(Color::Reset));
                            }
                            (None, Some(b)) => {
                                cell.set_symbol("▄");
                                cell.set_style(Style::default().fg(rgb(b)).bg(Color::Reset));
                            }
                            (None, None) => {}
                        }
                    }
                }
            }
        }
    }
}

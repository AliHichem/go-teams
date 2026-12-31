//! Vendor icons shown before each agent's name: the actual Claude, omp,
//! Gemini, Codex, Cursor and OpenCode marks, rasterized from their SVG path data into
//! small RGBA pictures ([`super::avatar::Avatar`]) placed 2×1 cells — a
//! square-pixel block at terminal cell aspect — between the avatar and the
//! name. With Kitty they're placed as images; without, the half-block
//! fallback samples them like avatars. Marks: Claude's starburst from Simple
//! Icons (CC0, fill #D97757), omp's "M" from omp.sh's favicon
//! (can1357/oh-my-pi, MIT; pink→purple→cyan gradient on a dark rounded
//! square), Gemini's sparkle from Simple Icons (CC0; blue→purple→pink
//! gradient), Codex's knot (white on transparent; the `>_` prompt is its
//! cut-out), Cursor's cube (white on transparent), and OpenCode's frame
//! (Simple Icons, CC0; near-white, hollow centre).

use crate::source::Kind;
use crate::tui::avatar::{inside_rounded, Avatar};

/// Icon slot size in cells: 2×1 cells ≈ square pixels at terminal aspect.
pub const ICON_COLS: i32 = 2;
pub const ICON_ROWS: i32 = 1;

/// Raster size in pixels.
const SIZE: u32 = 48;

/// Picture name identifying a kind's icon in the app's picture cache.
pub fn name(kind: Kind) -> String {
    format!("icon:{}", kind.as_str())
}

/// Rasterizes `kind`'s mark into a picture under [`name`] with Kitty `id`.
pub fn generate(kind: Kind, id: u32) -> Avatar {
    let rgba = match kind {
        Kind::Claude => claude_rgba(),
        Kind::Gemini => gemini_rgba(),
        Kind::Omp => omp_rgba(),
        Kind::Codex => codex_rgba(),
        Kind::Cursor => cursor_rgba(),
        Kind::OpenCode => opencode_rgba(),
    };
    Avatar {
        name: name(kind),
        id,
        width: SIZE,
        height: SIZE,
        rgba,
    }
}

const CLAUDE_BRAND: [u8; 3] = [0xD9, 0x77, 0x57];

/// Claude's starburst path (viewBox 0 0 24 24), from Simple Icons.
const CLAUDE_PATH: &str = concat!(
    "m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.69",
    "57.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.521",
    "4.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z",
);

/// Gemini's sparkle path (viewBox 0 0 24 24), from Simple Icons.
const GEMINI_PATH: &str = "M11.04 19.32Q12 21.51 12 24q0-2.49.93-4.68.96-2.19 2.58-3.81t3.81-2.55Q21.51 12 24 12q-2.49 0-4.68-.93a12.3 12.3 0 0 1-3.81-2.58 12.3 12.3 0 0 1-2.58-3.81Q12 2.49 12 0q0 2.49-.96 4.68-.93 2.19-2.55 3.81a12.3 12.3 0 0 1-3.81 2.58Q2.49 12 0 12q2.49 0 4.68.96 2.19.93 3.81 2.55t2.55 3.81";

/// Gemini brand gradient stops along the (1, 1) diagonal: blue, purple,
/// pink.
const GEMINI_STOPS: [(f64, [u8; 3]); 3] = [
    (0.0, [0x42, 0x85, 0xF4]),
    (0.5, [0x9B, 0x72, 0xCB]),
    (1.0, [0xD9, 0x65, 0x70]),
];

/// OpenCode's frame path (viewBox 0 0 24 24), from Simple Icons (CC0); the
/// mark is black on light themes, rendered near-white for dark terminals.
const OPENCODE_PATH: &str = "M22 24H2V0h20zM17 4.8H7v14.4h10z";
const OPENCODE_BRAND: [u8; 3] = [0xE8, 0xE8, 0xE8];

fn opencode_rgba() -> Vec<u8> {
    let edges = flatten(OPENCODE_PATH);
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for j in 0..SIZE {
        for i in 0..SIZE {
            let cov = coverage(&edges, i, j, SIZE as f64 / 24.0);
            let k = ((j * SIZE + i) * 4) as usize;
            if cov > 0.0 {
                rgba[k..k + 3].copy_from_slice(&OPENCODE_BRAND);
            }
            rgba[k + 3] = (cov * 255.0) as u8;
        }
    }
    rgba
}

/// omp's "M" path (viewBox 0 0 64 64), from omp.sh's favicon.
const OMP_PATH: &str = "M10 14h45v9h-9v33h-9V23h-9v22h-9V23h-9z";
const OMP_BG: [u8; 3] = [0x0F, 0x0A, 0x14];
const OMP_STOPS: [(f64, [u8; 3]); 3] = [
    (0.0, [0xF8, 0x4F, 0xCC]),
    (0.5, [0x93, 0x62, 0xF4]),
    (1.0, [0x00, 0xDB, 0xE4]),
];

const CODEX_BRAND: [u8; 3] = [0xFF, 0xFF, 0xFF];

/// Codex's knot mark (viewBox 0 0 24 24), arcs included.
const CODEX_PATH: &str = concat!(
    "M8.086.457a6.105 6.105 0 013.046-.415c1.333.153 2.521.72 3.564 1.7a.117.117 0 00.107.029c1.408-.346 2.762-.224 4.061.366l.063.03.154.076c1.357.703 2.33 1.77 2.918 3.198.278.679.418 1.388.421 2.126a5.655 5.655 0 01-.18 1.631.167.167 0 00.04.155 5.982 5.982 0 011.578 2.891c.385 1.901-.01 3.615-1.183 5.14l-.182.22a6.063 6.063 0 01-2.934 1.851.162.162 0 00-.108.102c-.255.736-.511 1.364-.987 1.992-1.199 1.582-2.962 2.462-4.948 2.451-1.583-.008-2.986-.587-4.21-1.736a.145.145 0 00-.14-.032c-.518.167-1.04.191-1.604.185a5.924 5.924 0 01-2.595-.622 6.058 6.058 0 01-2.146-1.781c-.203-.269-.404-.522-.551-.821a7.74 7.74 0 01-.495-1.283 6.11 6.11 0 01-.017-3.064.166.166 0 00.008-.074.115.115 0 00-.037-.064 5.958 5.958 0 01-1.38-2.202 5.196 5.196 0 01-.333-1.589 6.915 6.915 0 01.188-2.132c.45-1.484 1.309-2.648 2.577-3.493.282-.188.55-.334.802-.438.286-.12.573-.22.861-.304a.129.129 0 00.087-.087A6.016 6.016 0 015.635 2.31C6.315 1.464 7.132.846 8.086.457z",
    "m-.804 7.85a.848.848 0 00-1.473.842l1.694 2.965-1.688 2.848a.849.849 0 001.46.864l1.94-3.272a.849.849 0 00.007-.854l-1.94-3.393zm5.446 6.24a.849.849 0 000 1.695h4.848a.849.849 0 000-1.696h-4.848z",
);

fn codex_rgba() -> Vec<u8> {
    let edges = flatten(CODEX_PATH);
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for j in 0..SIZE {
        for i in 0..SIZE {
            let cov = coverage(&edges, i, j, SIZE as f64 / 24.0);
            let k = ((j * SIZE + i) * 4) as usize;
            if cov > 0.0 {
                rgba[k..k + 3].copy_from_slice(&CODEX_BRAND);
            }
            rgba[k + 3] = (cov * 255.0) as u8;
        }
    }
    rgba
}

/// Cursor's cube mark (viewBox 0 0 466.73 532.09).
const CURSOR_PATH: &str = "M457.43 125.94 244.42 2.96a22.13 22.13 0 0 0-22.12 0L9.3 125.94C3.55 129.26 0 135.4 0 142.05v247.99c0 6.65 3.55 12.79 9.3 16.11l213.01 122.98a22.13 22.13 0 0 0 22.12 0l213.01-122.98c5.75-3.32 9.3-9.46 9.3-16.11V142.05c0-6.65-3.55-12.79-9.3-16.11zm-13.38 26.05L238.42 508.15c-1.39 2.4-5.06 1.42-5.06-1.36V273.58c0-4.66-2.49-8.97-6.53-11.31L24.87 145.67c-2.4-1.39-1.42-5.06 1.36-5.06h411.26c5.84 0 9.49 6.33 6.57 11.39h-.01Z";

fn cursor_rgba() -> Vec<u8> {
    // Centre the narrower-than-tall viewBox in the square raster.
    let dx = (532.09 - 466.73) / 2.0;
    let edges: Vec<((f64, f64), (f64, f64))> = flatten(CURSOR_PATH)
        .into_iter()
        .map(|((x1, y1), (x2, y2))| ((x1 + dx, y1), (x2 + dx, y2)))
        .collect();
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for j in 0..SIZE {
        for i in 0..SIZE {
            let cov = coverage(&edges, i, j, SIZE as f64 / 532.09);
            let k = ((j * SIZE + i) * 4) as usize;
            if cov > 0.0 {
                rgba[k..k + 3].copy_from_slice(&CODEX_BRAND);
            }
            rgba[k + 3] = (cov * 255.0) as u8;
        }
    }
    rgba
}

fn claude_rgba() -> Vec<u8> {
    let edges = flatten(CLAUDE_PATH);
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for j in 0..SIZE {
        for i in 0..SIZE {
            let cov = coverage(&edges, i, j, SIZE as f64 / 24.0);
            let k = ((j * SIZE + i) * 4) as usize;
            // Zero RGB where fully transparent: the half-block fallback
            // ignores alpha, so brand-coloured corners would render solid.
            if cov > 0.0 {
                rgba[k..k + 3].copy_from_slice(&CLAUDE_BRAND);
            }
            rgba[k + 3] = (cov * 255.0) as u8;
        }
    }
    rgba
}

fn gemini_rgba() -> Vec<u8> {
    let edges = flatten(GEMINI_PATH);
    let scale = SIZE as f64 / 24.0;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for j in 0..SIZE {
        for i in 0..SIZE {
            let cov = coverage(&edges, i, j, scale);
            if cov > 0.0 {
                let x = (i as f64 + 0.5) / scale;
                let y = (j as f64 + 0.5) / scale;
                let t = ((x + y) / 48.0).clamp(0.0, 1.0);
                let (t0, c0, t1, c1) = if t < 0.5 {
                    (
                        GEMINI_STOPS[0].0,
                        GEMINI_STOPS[0].1,
                        GEMINI_STOPS[1].0,
                        GEMINI_STOPS[1].1,
                    )
                } else {
                    (
                        GEMINI_STOPS[1].0,
                        GEMINI_STOPS[1].1,
                        GEMINI_STOPS[2].0,
                        GEMINI_STOPS[2].1,
                    )
                };
                let f = ((t - t0) / (t1 - t0)) as f32;
                let k = ((j * SIZE + i) * 4) as usize;
                for c in 0..3 {
                    rgba[k + c] = (c0[c] as f32 + f * (c1[c] as f32 - c0[c] as f32)).round() as u8;
                }
                rgba[k + 3] = (cov * 255.0) as u8;
            }
        }
    }
    rgba
}

fn omp_rgba() -> Vec<u8> {
    let edges = flatten(OMP_PATH);
    let scale = SIZE as f64 / 64.0;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for j in 0..SIZE {
        for i in 0..SIZE {
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            for sy in [-0.25f64, 0.25] {
                for sx in [-0.25f64, 0.25] {
                    let x = (i as f64 + 0.5 + sx) / scale;
                    let y = (j as f64 + 0.5 + sy) / scale;
                    if !inside_rounded(x, y, 64.0, 64.0, 12.0) {
                        continue;
                    }
                    let c = if inside(&edges, x, y) {
                        gradient(x, y)
                    } else {
                        OMP_BG
                    };
                    r += c[0] as u32;
                    g += c[1] as u32;
                    b += c[2] as u32;
                    n += 1;
                }
            }
            let k = ((j * SIZE + i) * 4) as usize;
            if n > 0 {
                rgba[k] = (r / n) as u8;
                rgba[k + 1] = (g / n) as u8;
                rgba[k + 2] = (b / n) as u8;
                rgba[k + 3] = (n as f32 / 4.0 * 255.0) as u8;
            }
        }
    }
    rgba
}

/// Brand gradient at viewBox point (x, y): stops along the (1, 1) diagonal.
fn gradient(x: f64, y: f64) -> [u8; 3] {
    let t = ((x + y) / 128.0).clamp(0.0, 1.0);
    let (t0, c0, t1, c1) = if t < 0.5 {
        (
            OMP_STOPS[0].0,
            OMP_STOPS[0].1,
            OMP_STOPS[1].0,
            OMP_STOPS[1].1,
        )
    } else {
        (
            OMP_STOPS[1].0,
            OMP_STOPS[1].1,
            OMP_STOPS[2].0,
            OMP_STOPS[2].1,
        )
    };
    let f = ((t - t0) / (t1 - t0)) as f32;
    let mut out = [0u8; 3];
    for c in 0..3 {
        out[c] = (c0[c] as f32 + f * (c1[c] as f32 - c0[c] as f32)).round() as u8;
    }
    out
}

/// Fraction of pixel (i, j), rasterized at `scale` px per viewBox unit,
/// covered by the filled edges (2×2 supersampling).
fn coverage(edges: &[((f64, f64), (f64, f64))], i: u32, j: u32, scale: f64) -> f32 {
    let mut n = 0;
    for sy in [-0.25f64, 0.25] {
        for sx in [-0.25f64, 0.25] {
            let x = (i as f64 + 0.5 + sx) / scale;
            let y = (j as f64 + 0.5 + sy) / scale;
            if inside(edges, x, y) {
                n += 1;
            }
        }
    }
    n as f32 / 4.0
}

/// Even-odd point-in-fill over flattened segments (subpaths closed).
fn inside(edges: &[((f64, f64), (f64, f64))], x: f64, y: f64) -> bool {
    let mut crossings = false;
    for &((x1, y1), (x2, y2)) in edges {
        if (y1 > y) != (y2 > y) {
            let xi = x1 + (y - y1) * (x2 - x1) / (y2 - y1);
            if x < xi {
                crossings = !crossings;
            }
        }
    }
    crossings
}

/// Flattens SVG path data (`M m L l H h V v C c Q q T t A a Z z`, implicit
/// repeats included) into line segments; curves and elliptical arcs are
/// subdivided. Numbers follow SVG rules, so `.5-.5` scans as two numbers;
/// arc flags are single digits and may be packed against neighbouring
/// numbers.
fn flatten(d: &str) -> Vec<((f64, f64), (f64, f64))> {
    let b = d.as_bytes();
    let mut i = 0usize;
    let mut pos = (0.0f64, 0.0f64);
    let mut start = pos;
    let mut cmd = b' ';
    // Previous quadratic control point, for T/t reflection.
    let mut prev_q: Option<(f64, f64)> = None;
    let mut edges = Vec::new();
    let num = |b: &[u8], i: &mut usize| -> f64 {
        while *i < b.len() && matches!(b[*i], b' ' | b',' | b'\n' | b'\t' | b'\r') {
            *i += 1;
        }
        let from = *i;
        while *i < b.len() && (b[*i].is_ascii_digit() || matches!(b[*i], b'.' | b'-' | b'+')) {
            if (*i > from && matches!(b[*i], b'-' | b'+'))
                || (b[*i] == b'.' && b[from..*i].contains(&b'.'))
            {
                break;
            }
            *i += 1;
        }
        d[from..*i].parse().unwrap_or(0.0)
    };
    let has_num = |b: &[u8], i: usize| {
        i < b.len() && (b[i].is_ascii_digit() || matches!(b[i], b'.' | b'-' | b'+'))
    };
    while i < b.len() {
        if matches!(b[i], b' ' | b',' | b'\n' | b'\t' | b'\r') {
            i += 1;
            continue;
        }
        if b[i].is_ascii_alphabetic() {
            cmd = b[i];
            i += 1;
            if !matches!(cmd, b'Q' | b'q' | b'T' | b't') {
                prev_q = None;
            }
            // Z/z take no arguments; the next command (or number, invalid)
            // is handled by the loop.
            if matches!(cmd, b'Z' | b'z') {
                edges.push((pos, start));
                pos = start;
                continue;
            }
            continue;
        }
        if !has_num(b, i) {
            i += 1;
            continue;
        }
        let rel = cmd.is_ascii_lowercase();
        let p = |v: f64, base: f64| if rel { base + v } else { v };
        match cmd.to_ascii_uppercase() {
            b'M' => {
                pos = (p(num(b, &mut i), pos.0), p(num(b, &mut i), pos.1));
                start = pos;
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let next = (p(num(b, &mut i), pos.0), p(num(b, &mut i), pos.1));
                edges.push((pos, next));
                pos = next;
            }
            b'H' => {
                let next = (p(num(b, &mut i), pos.0), pos.1);
                edges.push((pos, next));
                pos = next;
            }
            b'V' => {
                let next = (pos.0, p(num(b, &mut i), pos.1));
                edges.push((pos, next));
                pos = next;
            }
            b'C' => {
                let c1 = (p(num(b, &mut i), pos.0), p(num(b, &mut i), pos.1));
                let c2 = (p(num(b, &mut i), pos.0), p(num(b, &mut i), pos.1));
                let end = (p(num(b, &mut i), pos.0), p(num(b, &mut i), pos.1));
                for s in 1..=12 {
                    let t = s as f64 / 12.0;
                    let u = 1.0 - t;
                    let pt = (
                        u * u * u * pos.0
                            + 3.0 * u * u * t * c1.0
                            + 3.0 * u * t * t * c2.0
                            + t * t * t * end.0,
                        u * u * u * pos.1
                            + 3.0 * u * u * t * c1.1
                            + 3.0 * u * t * t * c2.1
                            + t * t * t * end.1,
                    );
                    edges.push((pos, pt));
                    pos = pt;
                }
                pos = end;
            }
            b'Q' => {
                let ctrl = (p(num(b, &mut i), pos.0), p(num(b, &mut i), pos.1));
                let end = (p(num(b, &mut i), pos.0), p(num(b, &mut i), pos.1));
                prev_q = Some(ctrl);
                for s in 1..=12 {
                    let t = s as f64 / 12.0;
                    let u = 1.0 - t;
                    let pt = (
                        u * u * pos.0 + 2.0 * u * t * ctrl.0 + t * t * end.0,
                        u * u * pos.1 + 2.0 * u * t * ctrl.1 + t * t * end.1,
                    );
                    edges.push((pos, pt));
                    pos = pt;
                }
                pos = end;
            }
            b'T' => {
                let ctrl = prev_q.map_or(pos, |(cx, cy)| (2.0 * pos.0 - cx, 2.0 * pos.1 - cy));
                let end = (p(num(b, &mut i), pos.0), p(num(b, &mut i), pos.1));
                prev_q = Some(ctrl);
                for s in 1..=12 {
                    let t = s as f64 / 12.0;
                    let u = 1.0 - t;
                    let pt = (
                        u * u * pos.0 + 2.0 * u * t * ctrl.0 + t * t * end.0,
                        u * u * pos.1 + 2.0 * u * t * ctrl.1 + t * t * end.1,
                    );
                    edges.push((pos, pt));
                    pos = pt;
                }
                pos = end;
            }
            b'Z' => {
                edges.push((pos, start));
                pos = start;
            }
            b'A' => {
                let mut rx = num(b, &mut i).abs();
                let mut ry = num(b, &mut i).abs();
                let phi = num(b, &mut i).to_radians();
                // Arc flags are exactly one digit each, possibly packed.
                let flag = |i: &mut usize| {
                    while *i < b.len() && matches!(b[*i], b' ' | b',' | b'\n' | b'\t' | b'\r') {
                        *i += 1;
                    }
                    let f = *i < b.len() && b[*i] == b'1';
                    *i += 1;
                    f
                };
                let large = flag(&mut i);
                let sweep = flag(&mut i);
                let end = (p(num(b, &mut i), pos.0), p(num(b, &mut i), pos.1));
                if rx == 0.0 || ry == 0.0 || end == pos {
                    edges.push((pos, end));
                    pos = end;
                } else {
                    // Endpoint-to-centre parameterization (SVG spec F.6.5).
                    let (sin_p, cos_p) = phi.sin_cos();
                    let dx = (pos.0 - end.0) / 2.0;
                    let dy = (pos.1 - end.1) / 2.0;
                    let x1p = cos_p * dx + sin_p * dy;
                    let y1p = -sin_p * dx + cos_p * dy;
                    let lam = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry);
                    if lam > 1.0 {
                        let s = lam.sqrt();
                        rx *= s;
                        ry *= s;
                    }
                    let num_c = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
                    let den_c = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
                    let coef =
                        (num_c.max(0.0) / den_c).sqrt() * if large != sweep { 1.0 } else { -1.0 };
                    let cxp = coef * rx * y1p / ry;
                    let cyp = coef * -ry * x1p / rx;
                    let cx = cos_p * cxp - sin_p * cyp + (pos.0 + end.0) / 2.0;
                    let cy = sin_p * cxp + cos_p * cyp + (pos.1 + end.1) / 2.0;
                    let angle = |ux: f64, uy: f64, vx: f64, vy: f64| {
                        let d = ((ux * vx + uy * vy)
                            / ((ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt()))
                        .clamp(-1.0, 1.0);
                        let a = d.acos();
                        if ux * vy - uy * vx < 0.0 {
                            -a
                        } else {
                            a
                        }
                    };
                    let th1 = angle(1.0, 0.0, (x1p - cxp) / rx, (y1p - cyp) / ry);
                    let mut dth = angle(
                        (x1p - cxp) / rx,
                        (y1p - cyp) / ry,
                        (-x1p - cxp) / rx,
                        (-y1p - cyp) / ry,
                    );
                    while dth < 0.0 {
                        dth += std::f64::consts::TAU;
                    }
                    while dth >= std::f64::consts::TAU {
                        dth -= std::f64::consts::TAU;
                    }
                    if !sweep && dth > 0.0 {
                        dth -= std::f64::consts::TAU;
                    }
                    let steps =
                        ((dth.abs() / (std::f64::consts::PI / 24.0)).ceil() as usize).clamp(2, 48);
                    for s in 1..=steps {
                        let th = th1 + dth * s as f64 / steps as f64;
                        let pt = (
                            cx + cos_p * rx * th.cos() - sin_p * ry * th.sin(),
                            cy + sin_p * rx * th.cos() + cos_p * ry * th.sin(),
                        );
                        edges.push((pos, pt));
                        pos = pt;
                    }
                    pos = end;
                }
            }
            _ => {}
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_mark_is_filled_at_center_and_empty_at_corners() {
        let pic = generate(Kind::Claude, 1);
        assert_eq!(pic.name, "icon:claude");
        assert_eq!(pic.pixel(24, 24), [0xD9, 0x77, 0x57, 255]);
        assert_eq!(pic.pixel(0, 0)[3], 0);
        assert_eq!(pic.pixel(47, 0)[3], 0);
    }

    #[test]
    fn gemini_mark_is_filled_at_center_and_empty_at_corners() {
        let pic = generate(Kind::Gemini, 1);
        assert_eq!(pic.name, "icon:gemini");
        // Centre is fully filled, near the gradient's purple midpoint.
        let c = pic.pixel(24, 24);
        assert_eq!(c[3], 255);
        assert!(
            c[0].abs_diff(0x9B) <= 2 && c[1].abs_diff(0x72) <= 2 && c[2].abs_diff(0xCB) <= 2,
            "center pixel {c:?}"
        );
        assert_eq!(pic.pixel(0, 0)[3], 0);
        assert_eq!(pic.pixel(47, 0)[3], 0);
        assert_eq!(pic.pixel(0, 47)[3], 0);
        assert_eq!(pic.pixel(47, 47)[3], 0);
    }

    #[test]
    fn omp_mark_has_gradient_m_on_dark_rounded_square() {
        let pic = generate(Kind::Omp, 1);
        assert_eq!(pic.name, "icon:omp");
        // Inside the M's left stem (viewBox ~(23, 40); the top bar overhangs
        // the stems): gradient, not bg.
        let stem = pic.pixel(17, 30);
        assert_eq!(stem[3], 255);
        assert!(stem[0] > 120 && stem[2] > 200, "stem pixel {stem:?}");
        // Rounded corner is outside the square; empty interior is the bg.
        assert_eq!(pic.pixel(0, 0)[3], 0);
        assert_eq!(pic.pixel(24, 6), [0x0F, 0x0A, 0x14, 255]);
    }

    #[test]
    fn codex_mark_is_filled_at_top_and_empty_at_corners() {
        let pic = generate(Kind::Codex, 1);
        assert_eq!(pic.name, "icon:codex");
        // Top band of the knot (viewBox ~(12, 1.75)).
        assert_eq!(pic.pixel(24, 3), [0xFF, 0xFF, 0xFF, 255]);
        assert_eq!(pic.pixel(0, 0)[3], 0);
        assert_eq!(pic.pixel(47, 0)[3], 0);
        // Arcs subdivide into many in-bounds segments.
        let edges = flatten(CODEX_PATH);
        assert!(edges.len() > 200);
        for ((x1, y1), (x2, y2)) in &edges {
            assert!(x1.abs() <= 25.0 && x2.abs() <= 25.0 && y1.abs() <= 25.0 && y2.abs() <= 25.0);
        }
    }

    #[test]
    fn cursor_mark_is_filled_on_the_left_face_and_empty_at_corners() {
        let pic = generate(Kind::Cursor, 1);
        assert_eq!(pic.name, "icon:cursor");
        // Left face of the cube (viewBox ~(133, 250) after centring).
        assert_eq!(pic.pixel(12, 22), [0xFF, 0xFF, 0xFF, 255]);
        assert_eq!(pic.pixel(0, 0)[3], 0);
        assert_eq!(pic.pixel(47, 0)[3], 0);
        assert_eq!(pic.pixel(0, 47)[3], 0);
        assert_eq!(pic.pixel(47, 47)[3], 0);
    }

    #[test]
    fn half_block_fallback_fills_frame_icon_by_coverage() {
        use crate::tui::avatar::{HalfBlocks, Placement};
        use ratatui::buffer::Buffer;
        use ratatui::layout::Rect;
        use ratatui::widgets::Widget;
        let pic = generate(Kind::OpenCode, 1);
        let placement = Placement {
            name: pic.name.clone(),
            col: 0,
            row: 0,
            cols: 2,
            rows: 1,
        };
        let area = Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 2,
        };
        let mut buf = Buffer::empty(area);
        HalfBlocks {
            placements: &[placement],
            pics: &[pic],
        }
        .render(area, &mut buf);
        // Not four corner points (a hollow square): both cells are filled
        // block cells. The frame's centre is empty, so neither cell is a
        // plain space.
        for x in 0..2 {
            let cell = &buf[(x, 0)];
            assert!(
                cell.symbol() == "▀" || cell.symbol() == "▄",
                "cell {x} symbol {:?}",
                cell.symbol()
            );
        }
    }

    #[test]
    fn opencode_mark_is_a_frame_with_hollow_center() {
        let pic = generate(Kind::OpenCode, 1);
        assert_eq!(pic.name, "icon:opencode");
        assert_eq!(pic.pixel(24, 4)[3], 255);
        assert_eq!(pic.pixel(24, 24)[3], 0);
    }

    #[test]
    fn flatten_handles_relative_commands_and_cubics() {
        let edges = flatten(CLAUDE_PATH);
        assert!(edges.len() > 100);
        for ((x1, y1), (x2, y2)) in &edges {
            assert!(x1.abs() <= 25.0 && x2.abs() <= 25.0 && y1.abs() <= 25.0 && y2.abs() <= 25.0);
        }
        let omp_edges = flatten(OMP_PATH);
        assert!(omp_edges.len() >= 8);
    }
}

//! A synthetic desktop picture rendered straight into I420.

use crate::h264::{I420, rgb_to_yuv};

#[derive(Clone, Copy)]
struct Yuv(u8, u8, u8);

fn rgb(r: u8, g: u8, b: u8) -> Yuv {
    let (y, u, v) = rgb_to_yuv(r, g, b);
    Yuv(y, u, v)
}

#[derive(Clone, Copy, Debug, Default)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self {
            x: x.round() as i32,
            y: y.round() as i32,
            w: w.round().max(1.0) as i32,
            h: h.round().max(1.0) as i32,
        }
    }

    fn inset(self, d: i32) -> Self {
        Self {
            x: self.x + d,
            y: self.y + d,
            w: (self.w - 2 * d).max(1),
            h: (self.h - 2 * d).max(1),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub x: f64,
    pub y: f64,
    pub color: u8,
}

pub struct SceneInput<'a> {
    /// Seconds since the session started.
    pub t: f64,
    pub clock: (u32, u32, u32),
    pub dots: &'a [Dot],
    pub typed: usize,
}

struct Layout {
    s: f64,
    field: Rect,
    progress: Rect,
    window_b_body: Rect,
    clock: Rect,
}

pub struct Scene {
    base: I420,
    frame: I420,
    layout: Layout,
}

const DOT_COLORS: [(u8, u8, u8); 6] = [
    (239, 68, 68),
    (59, 130, 246),
    (16, 185, 129),
    (245, 158, 11),
    (168, 85, 247),
    (236, 72, 153),
];

impl Scene {
    pub fn new(width: usize, height: usize) -> Self {
        let mut base = I420::new(width, height);
        let layout = paint_base(&mut base);
        let frame = base.clone();
        Self {
            base,
            frame,
            layout,
        }
    }

    pub fn width(&self) -> usize {
        self.base.width
    }

    pub fn height(&self) -> usize {
        self.base.height
    }

    pub fn frame(&self) -> &I420 {
        &self.frame
    }

    pub fn render(&mut self, input: &SceneInput) -> &I420 {
        self.frame.y.copy_from_slice(&self.base.y);
        self.frame.u.copy_from_slice(&self.base.u);
        self.frame.v.copy_from_slice(&self.base.v);
        let l = &self.layout;
        let f = &mut self.frame;
        let s = l.s;

        let period = 4.0;
        let p = (input.t % period) / period;
        let fill = Rect {
            w: ((l.progress.w as f64) * p).round().max(1.0) as i32,
            ..l.progress
        };
        fill_rect(f, fill, rgb(59, 130, 246));

        let char_w = (11.0 * s).round().max(3.0) as i32;
        let char_h = (l.field.h as f64 * 0.5).round().max(3.0) as i32;
        let pad = (8.0 * s).round() as i32;
        let max_chars = ((l.field.w - 2 * pad) / char_w).max(1) as usize - 1;
        let visible = input.typed % max_chars.max(1);
        let cy = l.field.y + (l.field.h - char_h) / 2;
        for i in 0..visible {
            let x = l.field.x + pad + i as i32 * char_w;
            fill_rect(
                f,
                Rect {
                    x,
                    y: cy,
                    w: char_w - (3.0 * s).round().max(1.0) as i32,
                    h: char_h,
                },
                rgb(55, 65, 81),
            );
        }
        if (input.t * 2.0) as i64 % 2 == 0 {
            let x = l.field.x + pad + visible as i32 * char_w;
            fill_rect(
                f,
                Rect {
                    x,
                    y: cy - 2,
                    w: (2.0 * s).round().max(2.0) as i32,
                    h: char_h + 4,
                },
                rgb(37, 99, 235),
            );
        }

        let body = l.window_b_body;
        let size = (56.0 * s).round() as i32;
        let span_x = (body.w - size).max(1) as f64;
        let span_y = (body.h - size).max(1) as f64;
        let bx = bounce(input.t * 190.0 * s, span_x);
        let by = bounce(input.t * 130.0 * s + span_y * 0.3, span_y);
        let square = Rect {
            x: body.x + bx as i32,
            y: body.y + by as i32,
            w: size,
            h: size,
        };
        fill_rect(f, square, rgb(249, 115, 22));
        fill_rect(f, square.inset((6.0 * s).round() as i32), rgb(251, 146, 60));

        draw_clock(f, l.clock, input.clock);

        let r = (9.0 * s).max(3.0);
        for dot in input.dots {
            let (cr, cg, cb) = DOT_COLORS[dot.color as usize % DOT_COLORS.len()];
            let cx = dot.x.clamp(0.0, 1.0) * f.width as f64;
            let cy = dot.y.clamp(0.0, 1.0) * f.height as f64;
            fill_circle(f, cx, cy, r + 2.0 * s, rgb(255, 255, 255));
            fill_circle(f, cx, cy, r, rgb(cr, cg, cb));
        }
        &self.frame
    }
}

fn bounce(pos: f64, span: f64) -> f64 {
    let m = pos.rem_euclid(2.0 * span);
    if m > span { 2.0 * span - m } else { m }
}

fn paint_base(f: &mut I420) -> Layout {
    let (w, h) = (f.width as f64, f.height as f64);
    let s = (h / 1080.0).min(w / 1920.0).max(0.25);

    let top = (36.0, 58.0, 96.0);
    let bottom = (118.0, 150.0, 186.0);
    for y in 0..f.height {
        let t = y as f64 / (f.height.max(2) - 1) as f64;
        let mix = |a: f64, b: f64| (a + (b - a) * t).round() as u8;
        let c = rgb(
            mix(top.0, bottom.0),
            mix(top.1, bottom.1),
            mix(top.2, bottom.2),
        );
        fill_rect(
            f,
            Rect {
                x: 0,
                y: y as i32,
                w: f.width as i32,
                h: 1,
            },
            c,
        );
    }
    let glow = rgb(140, 170, 205);
    fill_circle(f, w * 0.78, h * 0.86, h * 0.32, rgb(104, 136, 176));
    fill_circle(f, w * 0.78, h * 0.86, h * 0.22, glow);

    let bar = Rect::new(0.0, 0.0, w, 28.0 * s);
    fill_rect(f, bar, rgb(236, 239, 244));
    let mut x = 18.0 * s;
    for len in [16.0, 44.0, 36.0, 40.0, 30.0, 52.0] {
        fill_rect(f, Rect::new(x, 9.0 * s, len * s, 10.0 * s), rgb(75, 85, 99));
        x += (len + 22.0) * s;
    }
    fill_rect(
        f,
        Rect::new(w - 150.0 * s, 9.0 * s, 132.0 * s, 10.0 * s),
        rgb(75, 85, 99),
    );

    let window_a = Rect::new(w * 0.07, h * 0.11, w * 0.47, h * 0.56);
    let body_a = draw_window(f, window_a, s, rgb(250, 250, 252));
    let mut ly = body_a.y as f64 + 26.0 * s;
    for (i, frac) in [0.62, 0.84, 0.75, 0.9, 0.48].iter().enumerate() {
        let lh = if i == 0 { 18.0 } else { 10.0 };
        let c = if i == 0 {
            rgb(31, 41, 55)
        } else {
            rgb(156, 163, 175)
        };
        fill_rect(
            f,
            Rect::new(
                body_a.x as f64 + 28.0 * s,
                ly,
                (body_a.w as f64 - 56.0 * s) * frac,
                lh * s,
            ),
            c,
        );
        ly += (lh + 16.0) * s;
    }
    let field = Rect::new(
        body_a.x as f64 + 28.0 * s,
        ly + 14.0 * s,
        body_a.w as f64 - 56.0 * s,
        44.0 * s,
    );
    fill_rect(f, field, rgb(147, 197, 253));
    let field_inner = field.inset((2.0 * s).round().max(1.0) as i32);
    fill_rect(f, field_inner, rgb(255, 255, 255));
    let progress_y = (body_a.y + body_a.h) as f64 - 48.0 * s;
    let progress = Rect::new(
        body_a.x as f64 + 28.0 * s,
        progress_y,
        body_a.w as f64 - 56.0 * s,
        12.0 * s,
    );
    fill_rect(f, progress, rgb(226, 232, 240));
    fill_rect(
        f,
        Rect::new(
            progress.x as f64,
            progress_y - 26.0 * s,
            120.0 * s,
            10.0 * s,
        ),
        rgb(107, 114, 128),
    );

    let window_b = Rect::new(w * 0.58, h * 0.31, w * 0.35, h * 0.44);
    let body_b = draw_window(f, window_b, s, rgb(24, 27, 34));
    for i in 0..4 {
        let y = body_b.y as f64 + (18.0 + i as f64 * 22.0) * s;
        let len = [0.5, 0.35, 0.62, 0.28][i];
        fill_rect(
            f,
            Rect::new(
                body_b.x as f64 + 18.0 * s,
                y,
                body_b.w as f64 * len,
                9.0 * s,
            ),
            rgb(52, 211, 153),
        );
    }
    let window_b_body = Rect {
        y: body_b.y + (110.0 * s) as i32,
        h: body_b.h - (110.0 * s) as i32,
        ..body_b
    };

    let clock = Rect::new(w * 0.6, h * 0.075, w * 0.33, h * 0.18);
    fill_rect(f, clock, rgb(17, 24, 39));
    fill_rect(
        f,
        clock.inset((3.0 * s).round().max(1.0) as i32),
        rgb(24, 32, 50),
    );

    let dock_w = 520.0 * s;
    let dock = Rect::new((w - dock_w) / 2.0, h - 84.0 * s, dock_w, 70.0 * s);
    fill_rect(f, dock, rgb(226, 232, 240));
    let icons = [
        (59, 130, 246),
        (16, 185, 129),
        (245, 158, 11),
        (239, 68, 68),
        (139, 92, 246),
        (20, 184, 166),
        (100, 116, 139),
    ];
    let gap = dock_w / icons.len() as f64;
    for (i, (r, g, b)) in icons.iter().enumerate() {
        let x = dock.x as f64 + gap * i as f64 + (gap - 50.0 * s) / 2.0;
        fill_rect(
            f,
            Rect::new(x, dock.y as f64 + 10.0 * s, 50.0 * s, 50.0 * s),
            rgb(*r, *g, *b),
        );
    }

    Layout {
        s,
        field: field_inner,
        progress,
        window_b_body,
        clock,
    }
}

fn draw_window(f: &mut I420, r: Rect, s: f64, body: Yuv) -> Rect {
    fill_rect(
        f,
        Rect {
            x: r.x + 4,
            y: r.y + 6,
            ..r
        },
        rgb(30, 41, 59),
    );
    fill_rect(f, r, rgb(203, 213, 225));
    let inner = r.inset(1);
    let title_h = (34.0 * s).round() as i32;
    fill_rect(
        f,
        Rect {
            h: title_h,
            ..inner
        },
        rgb(229, 231, 235),
    );
    let cy = inner.y as f64 + title_h as f64 / 2.0;
    for (i, c) in [rgb(239, 68, 68), rgb(245, 158, 11), rgb(34, 197, 94)]
        .into_iter()
        .enumerate()
    {
        fill_circle(
            f,
            inner.x as f64 + (18.0 + 20.0 * i as f64) * s,
            cy,
            6.0 * s,
            c,
        );
    }
    let tw = inner.w as f64 * 0.22;
    fill_rect(
        f,
        Rect::new(
            inner.x as f64 + (inner.w as f64 - tw) / 2.0,
            cy - 5.0 * s,
            tw,
            10.0 * s,
        ),
        rgb(107, 114, 128),
    );
    let body_r = Rect {
        y: inner.y + title_h,
        h: inner.h - title_h,
        ..inner
    };
    fill_rect(f, body_r, body);
    body_r
}

fn draw_clock(f: &mut I420, area: Rect, (hh, mm, ss): (u32, u32, u32)) {
    let digits = [hh / 10, hh % 10, mm / 10, mm % 10, ss / 10, ss % 10];
    let mut dh = area.h as f64 * 0.62;
    let width_of = |dh: f64| 6.0 * dh * 0.5 + 3.0 * dh * 0.16 + 2.0 * dh * 0.35;
    if width_of(dh) > area.w as f64 * 0.9 {
        dh *= area.w as f64 * 0.9 / width_of(dh);
    }
    let (dw, gap, colon) = (dh * 0.5, dh * 0.16, dh * 0.35);
    let t = (dh * 0.11).max(2.0);
    let mut x = area.x as f64 + (area.w as f64 - width_of(dh)) / 2.0;
    let y = area.y as f64 + (area.h as f64 - dh) / 2.0;
    let on = rgb(110, 231, 183);
    let off = rgb(33, 45, 66);
    for (i, d) in digits.iter().enumerate() {
        draw_digit(f, x, y, dw, dh, t, *d, on, off);
        x += dw;
        if i == 1 || i == 3 {
            let cx = x + colon / 2.0;
            let sq = t * 1.2;
            fill_rect(
                f,
                Rect::new(cx - sq / 2.0, y + dh * 0.3 - sq / 2.0, sq, sq),
                on,
            );
            fill_rect(
                f,
                Rect::new(cx - sq / 2.0, y + dh * 0.7 - sq / 2.0, sq, sq),
                on,
            );
            x += colon;
        } else {
            x += gap;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_digit(f: &mut I420, x: f64, y: f64, w: f64, h: f64, t: f64, d: u32, on: Yuv, off: Yuv) {
    const SEGS: [u8; 10] = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f];
    let mask = SEGS[(d % 10) as usize];
    let half = h / 2.0;
    let rects = [
        (x + t, y, w - 2.0 * t, t),
        (x + w - t, y + t, t, half - 1.5 * t),
        (x + w - t, y + half + 0.5 * t, t, half - 1.5 * t),
        (x + t, y + h - t, w - 2.0 * t, t),
        (x, y + half + 0.5 * t, t, half - 1.5 * t),
        (x, y + t, t, half - 1.5 * t),
        (x + t, y + half - t / 2.0, w - 2.0 * t, t),
    ];
    for (i, (rx, ry, rw, rh)) in rects.into_iter().enumerate() {
        let c = if mask & (1 << i) != 0 { on } else { off };
        fill_rect(f, Rect::new(rx, ry, rw, rh), c);
    }
}

fn fill_rect(f: &mut I420, r: Rect, c: Yuv) {
    let (w, h) = (f.width as i32, f.height as i32);
    let x0 = r.x.clamp(0, w);
    let x1 = (r.x + r.w).clamp(0, w);
    let y0 = r.y.clamp(0, h);
    let y1 = (r.y + r.h).clamp(0, h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let stride = f.width;
    for y in y0..y1 {
        let row = y as usize * stride;
        f.y[row + x0 as usize..row + x1 as usize].fill(c.0);
    }
    let cw = f.chroma_width();
    let (cx0, cx1) = ((x0 / 2) as usize, ((x1 + 1) / 2) as usize);
    for cy in (y0 / 2)..((y1 + 1) / 2) {
        let row = cy as usize * cw;
        f.u[row + cx0..row + cx1].fill(c.1);
        f.v[row + cx0..row + cx1].fill(c.2);
    }
}

fn fill_circle(f: &mut I420, cx: f64, cy: f64, r: f64, c: Yuv) {
    let (w, h) = (f.width as i64, f.height as i64);
    let x0 = ((cx - r).floor() as i64).clamp(0, w);
    let x1 = ((cx + r).ceil() as i64 + 1).clamp(0, w);
    let y0 = ((cy - r).floor() as i64).clamp(0, h);
    let y1 = ((cy + r).ceil() as i64 + 1).clamp(0, h);
    let r2 = r * r;
    for y in y0..y1 {
        let dy = y as f64 + 0.5 - cy;
        for x in x0..x1 {
            let dx = x as f64 + 0.5 - cx;
            if dx * dx + dy * dy <= r2 {
                f.y[y as usize * f.width + x as usize] = c.0;
            }
        }
    }
    let cw = f.chroma_width() as i64;
    for y in (y0 / 2)..((y1 + 1) / 2).min(f.chroma_height() as i64) {
        let dy = (y * 2) as f64 + 1.0 - cy;
        for x in (x0 / 2)..((x1 + 1) / 2).min(cw) {
            let dx = (x * 2) as f64 + 1.0 - cx;
            if dx * dx + dy * dy <= r2 {
                let i = (y * cw + x) as usize;
                f.u[i] = c.1;
                f.v[i] = c.2;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_changes_over_time() {
        let mut scene = Scene::new(640, 360);
        let a = scene
            .render(&SceneInput {
                t: 0.0,
                clock: (12, 34, 56),
                dots: &[],
                typed: 0,
            })
            .clone();
        let b = scene
            .render(&SceneInput {
                t: 0.5,
                clock: (12, 34, 57),
                dots: &[],
                typed: 3,
            })
            .clone();
        assert_ne!(a.y, b.y);
        let c = scene
            .render(&SceneInput {
                t: 0.5,
                clock: (12, 34, 57),
                dots: &[Dot {
                    x: 0.5,
                    y: 0.5,
                    color: 1,
                }],
                typed: 3,
            })
            .clone();
        assert_ne!(b.y, c.y);
        assert!(c.y.iter().all(|&v| (16..=235).contains(&v)));
    }
}

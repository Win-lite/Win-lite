use crate::d2d::{ColorF, D2dRenderer, PointF, RectF};

#[inline]
fn square_box(rect: RectF) -> (f32, f32, f32) {
    let s = rect.w.min(rect.h).max(1.0);
    let x0 = rect.x + (rect.w - s) * 0.5;
    let y0 = rect.y + (rect.h - s) * 0.5;
    (x0, y0, s)
}

#[inline]
fn pt(x0: f32, y0: f32, s: f32, nx: f32, ny: f32) -> PointF {
    PointF::new(x0 + nx * s, y0 + ny * s)
}

#[inline]
fn stroke_w(s: f32, factor: f32) -> f32 {
    (s * factor).max(1.25)
}

pub fn draw_chevron_left(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.11);
    renderer.stroke_polyline(
        &[
            pt(x0, y0, s, 0.62, 0.22),
            pt(x0, y0, s, 0.34, 0.50),
            pt(x0, y0, s, 0.62, 0.78),
        ],
        color,
        sw,
        false,
    );
}

pub fn draw_chevron_right(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.11);
    renderer.stroke_polyline(
        &[
            pt(x0, y0, s, 0.38, 0.22),
            pt(x0, y0, s, 0.66, 0.50),
            pt(x0, y0, s, 0.38, 0.78),
        ],
        color,
        sw,
        false,
    );
}

pub fn draw_arrow_up(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.105);
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.50, 0.80), pt(x0, y0, s, 0.50, 0.22)],
        color,
        sw,
        false,
    );
    renderer.stroke_polyline(
        &[
            pt(x0, y0, s, 0.27, 0.44),
            pt(x0, y0, s, 0.50, 0.21),
            pt(x0, y0, s, 0.73, 0.44),
        ],
        color,
        sw,
        false,
    );
}

pub fn draw_refresh(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.105);
    let c = pt(x0, y0, s, 0.50, 0.50);
    renderer.draw_arc(c, s * 0.30, -45.0, 275.0, color, sw);
    let tip = [
        pt(x0, y0, s, 0.68, 0.17),
        pt(x0, y0, s, 0.78, 0.36),
        pt(x0, y0, s, 0.58, 0.37),
    ];
    renderer.fill_polygon(&tip, color);
}

pub fn draw_search_glyph(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.105);
    let c = pt(x0, y0, s, 0.42, 0.42);
    renderer.stroke_ellipse(c, s * 0.25, s * 0.25, color, sw);
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.61, 0.61), pt(x0, y0, s, 0.84, 0.84)],
        color,
        sw * 1.1,
        false,
    );
}

pub fn draw_close_x(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.115);
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.26, 0.26), pt(x0, y0, s, 0.74, 0.74)],
        color,
        sw,
        false,
    );
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.74, 0.26), pt(x0, y0, s, 0.26, 0.74)],
        color,
        sw,
        false,
    );
}

pub fn draw_plus(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.115);
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.50, 0.20), pt(x0, y0, s, 0.50, 0.80)],
        color,
        sw,
        false,
    );
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.20, 0.50), pt(x0, y0, s, 0.80, 0.50)],
        color,
        sw,
        false,
    );
}

pub fn draw_view_list_icon(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.10);
    for row in [0.27, 0.50, 0.73] {
        renderer.fill_ellipse(pt(x0, y0, s, 0.20, row), s * 0.055, s * 0.055, color);
        renderer.stroke_polyline(
            &[pt(x0, y0, s, 0.34, row), pt(x0, y0, s, 0.84, row)],
            color,
            sw,
            false,
        );
    }
}

pub fn draw_view_grid_icon(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let box_sz = s * 0.27;
    let r = (s * 0.06).max(1.5);
    for (nx, ny) in [(0.18, 0.18), (0.55, 0.18), (0.18, 0.55), (0.55, 0.55)] {
        renderer.fill_rounded_rect(RectF::new(x0 + nx * s, y0 + ny * s, box_sz, box_sz), r, color);
    }
}

pub fn draw_terminal_icon(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.095);
    let frame = RectF::new(x0 + s * 0.12, y0 + s * 0.18, s * 0.76, s * 0.64);
    renderer.stroke_rounded_rect(frame, s * 0.12, color, sw);
    renderer.stroke_polyline(
        &[
            pt(x0, y0, s, 0.27, 0.37),
            pt(x0, y0, s, 0.43, 0.50),
            pt(x0, y0, s, 0.27, 0.63),
        ],
        color,
        sw,
        false,
    );
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.51, 0.64), pt(x0, y0, s, 0.71, 0.64)],
        color,
        sw,
        false,
    );
}

pub fn draw_split_pane_icon(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.09);
    let frame = RectF::new(x0 + s * 0.14, y0 + s * 0.20, s * 0.72, s * 0.60);
    renderer.stroke_rounded_rect(frame, s * 0.10, color, sw);
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.50, 0.21), pt(x0, y0, s, 0.50, 0.79)],
        color,
        sw,
        false,
    );
}

pub fn draw_trash_icon(renderer: &D2dRenderer, rect: RectF, has_items: bool, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.085);
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.18, 0.27), pt(x0, y0, s, 0.82, 0.27)],
        color,
        sw,
        false,
    );
    renderer.stroke_polyline(
        &[
            pt(x0, y0, s, 0.38, 0.27),
            pt(x0, y0, s, 0.41, 0.17),
            pt(x0, y0, s, 0.59, 0.17),
            pt(x0, y0, s, 0.62, 0.27),
        ],
        color,
        sw,
        false,
    );
    let basket = [
        pt(x0, y0, s, 0.25, 0.28),
        pt(x0, y0, s, 0.31, 0.84),
        pt(x0, y0, s, 0.69, 0.84),
        pt(x0, y0, s, 0.75, 0.28),
    ];
    if has_items {
        renderer.fill_polygon(&basket, color.with_alpha(color.a * 0.24));
    }
    renderer.stroke_polyline(&basket, color, sw, false);
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.43, 0.42), pt(x0, y0, s, 0.44, 0.72)],
        color,
        sw * 0.8,
        false,
    );
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.57, 0.42), pt(x0, y0, s, 0.56, 0.72)],
        color,
        sw * 0.8,
        false,
    );
}

pub fn draw_settings_gear(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.095);
    let cx = x0 + s * 0.5;
    let cy = y0 + s * 0.5;
    let center = PointF::new(cx, cy);
    renderer.stroke_ellipse(center, s * 0.135, s * 0.135, color, sw);
    renderer.stroke_ellipse(center, s * 0.275, s * 0.275, color, sw);
    let r_in = s * 0.28;
    let r_out = s * 0.41;
    for i in 0..8 {
        let angle = i as f32 * std::f32::consts::FRAC_PI_4;
        let (sin_a, cos_a) = angle.sin_cos();
        renderer.stroke_polyline(
            &[
                PointF::new(cx + cos_a * r_in, cy + sin_a * r_in),
                PointF::new(cx + cos_a * r_out, cy + sin_a * r_out),
            ],
            color,
            sw * 1.15,
            false,
        );
    }
}

pub fn draw_extract_icon(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.095);
    // Open archive tray/box at the bottom
    renderer.stroke_polyline(
        &[
            pt(x0, y0, s, 0.18, 0.52),
            pt(x0, y0, s, 0.18, 0.82),
            pt(x0, y0, s, 0.82, 0.82),
            pt(x0, y0, s, 0.82, 0.52),
        ],
        color,
        sw,
        false,
    );
    // Upward extraction arrow
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.50, 0.62), pt(x0, y0, s, 0.50, 0.18)],
        color,
        sw,
        false,
    );
    renderer.stroke_polyline(
        &[
            pt(x0, y0, s, 0.30, 0.36),
            pt(x0, y0, s, 0.50, 0.17),
            pt(x0, y0, s, 0.70, 0.36),
        ],
        color,
        sw,
        false,
    );
}

pub fn draw_compress_icon(renderer: &D2dRenderer, rect: RectF, color: ColorF) {
    let (x0, y0, s) = square_box(rect);
    let sw = stroke_w(s, 0.095);
    // Open archive tray/box at the bottom
    renderer.stroke_polyline(
        &[
            pt(x0, y0, s, 0.18, 0.52),
            pt(x0, y0, s, 0.18, 0.82),
            pt(x0, y0, s, 0.82, 0.82),
            pt(x0, y0, s, 0.82, 0.52),
        ],
        color,
        sw,
        false,
    );
    // Downward compression arrow into the tray
    renderer.stroke_polyline(
        &[pt(x0, y0, s, 0.50, 0.17), pt(x0, y0, s, 0.50, 0.62)],
        color,
        sw,
        false,
    );
    renderer.stroke_polyline(
        &[
            pt(x0, y0, s, 0.30, 0.44),
            pt(x0, y0, s, 0.50, 0.63),
            pt(x0, y0, s, 0.70, 0.44),
        ],
        color,
        sw,
        false,
    );
}

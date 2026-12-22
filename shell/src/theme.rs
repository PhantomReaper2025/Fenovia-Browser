//! Phantom's design tokens and painting helpers, taken value-for-value
//! from ui/index.html (`:root` / `[data-theme=light]` and the component
//! rules). Every measurement here appears in the stylesheet.

use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Painter, Pos2, Rect, Shape, Stroke,
    StrokeKind, Vec2,
};

/// `font`, Outfit at the given CSS weight.
pub fn outfit(size: f32, weight: u16) -> FontId {
    let name = match weight {
        700 => "outfit-bold",
        600 => "outfit-semibold",
        500 => "outfit-medium",
        _ => "outfit",
    };
    FontId::new(size, FontFamily::Name(name.into()))
}

pub fn font_definitions() -> egui::FontDefinitions {
    let mut defs = egui::FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        defs.font_data.insert(
            name.to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)),
        );
    };
    add("outfit", include_bytes!("../assets/Outfit-Regular.ttf"));
    add(
        "outfit-medium",
        include_bytes!("../assets/Outfit-Medium.ttf"),
    );
    add(
        "outfit-semibold",
        include_bytes!("../assets/Outfit-SemiBold.ttf"),
    );
    add("outfit-bold", include_bytes!("../assets/Outfit-Bold.ttf"));
    if let Some(list) = defs.families.get_mut(&FontFamily::Proportional) {
        list.insert(0, "outfit".to_owned());
    }
    for (family, _) in [
        ("outfit", 400u16),
        ("outfit-medium", 500),
        ("outfit-semibold", 600),
        ("outfit-bold", 700),
    ] {
        defs.families.insert(
            FontFamily::Name(family.into()),
            vec![family.to_owned(), "outfit".to_owned()],
        );
    }
    defs
}

/// The full token set. Dark values are `:root`; light values are the
/// `[data-theme=light]` overrides plus the component-specific light
/// backgrounds the stylesheet names inline.
#[derive(Clone, Copy)]
pub struct Palette {
    pub ink: Color32,
    /// `--glass`
    pub glass: Color32,
    /// `--raise`
    pub raise: Color32,
    /// `--line`
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub ice: Color32,
    pub dawn: Color32,
    pub vio: Color32,
    /// `.strip` background
    pub strip: Color32,
    /// `.omni` background
    pub omni: Color32,
    /// `.pop` background
    pub pop: Color32,
    /// `.item select` background (`--ink`)
    pub select_bg: Color32,
    /// Shadow colour for `0 16px 44px rgba(0,0,0,.35)`
    pub shadow: Color32,
    pub light: bool,
}

pub fn palette(light: bool) -> Palette {
    if light {
        Palette {
            ink: Color32::from_rgb(238, 240, 255), // #eef0ff
            glass: Color32::from_rgba_unmultiplied(255, 255, 255, 168), // rgba(255,255,255,.66)
            raise: Color32::from_rgba_unmultiplied(80, 70, 200, 23), // rgba(80,70,200,.09)
            line: Color32::from_rgba_unmultiplied(60, 60, 150, 46), // rgba(60,60,150,.18)
            text: Color32::from_rgb(20, 22, 58),   // #14163a
            dim: Color32::from_rgb(85, 91, 136),   // #555b88
            ice: Color32::from_rgb(8, 131, 166),   // #0883a6
            dawn: Color32::from_rgb(184, 43, 142), // #b82b8e
            vio: Color32::from_rgb(122, 92, 255),  // unchanged in light
            strip: Color32::from_rgba_unmultiplied(220, 224, 250, 153), // rgba(220,224,250,.6)
            omni: Color32::from_rgba_unmultiplied(255, 255, 255, 179), // rgba(255,255,255,.7)
            pop: Color32::from_rgba_unmultiplied(255, 255, 255, 240), // rgba(255,255,255,.94)
            select_bg: Color32::from_rgb(238, 240, 255),
            shadow: Color32::from_rgba_unmultiplied(0, 0, 0, 89),
            light: true,
        }
    } else {
        Palette {
            ink: Color32::from_rgb(4, 5, 11),                          // #04050b
            glass: Color32::from_rgba_unmultiplied(14, 17, 36, 140),   // rgba(14,17,36,.55)
            raise: Color32::from_rgba_unmultiplied(120, 140, 255, 31), // rgba(120,140,255,.12)
            line: Color32::from_rgba_unmultiplied(160, 180, 255, 41),  // rgba(160,180,255,.16)
            text: Color32::from_rgb(238, 241, 255),                    // #eef1ff
            dim: Color32::from_rgb(154, 163, 204),                     // #9aa3cc
            ice: Color32::from_rgb(66, 220, 255),                      // #42dcff
            dawn: Color32::from_rgb(255, 106, 213),                    // #ff6ad5
            vio: Color32::from_rgb(122, 92, 255),                      // #7a5cff
            strip: Color32::from_rgba_unmultiplied(4, 5, 12, 140),     // rgba(4,5,12,.55)
            omni: Color32::from_rgba_unmultiplied(0, 0, 0, 71),        // rgba(0,0,0,.28)
            pop: Color32::from_rgba_unmultiplied(14, 17, 38, 235),     // rgba(14,17,38,.92)
            select_bg: Color32::from_rgb(4, 5, 11),
            shadow: Color32::from_rgba_unmultiplied(0, 0, 0, 89),
            light: false,
        }
    }
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t).round() as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t).round() as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t).round() as u8,
        (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t).round() as u8,
    )
}

/// Phantom's logo gradient: #7a5cff -> #22d3ff -> #ff6ad5.
pub fn gradient_color(t: f32) -> Color32 {
    let stops = [
        Color32::from_rgb(122, 92, 255),
        Color32::from_rgb(34, 211, 255),
        Color32::from_rgb(255, 106, 213),
    ];
    if t < 0.5 {
        lerp_color(stops[0], stops[1], t * 2.0)
    } else {
        lerp_color(stops[1], stops[2], (t - 0.5) * 2.0)
    }
}

pub fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn measure(painter: &Painter, text: &str, font: FontId) -> f32 {
    painter
        .layout_no_wrap(text.to_owned(), font, Color32::TRANSPARENT)
        .size()
        .x
}

/// CSS `text-overflow:ellipsis` for a single line.
pub fn fit_text(painter: &Painter, text: &str, font: FontId, max_width: f32) -> String {
    if measure(painter, text, font.clone()) <= max_width {
        return text.to_owned();
    }
    let mut out: String = text.chars().collect();
    while !out.is_empty() && measure(painter, &format!("{out}…"), font.clone()) > max_width {
        out.pop();
    }
    format!("{out}…")
}

pub fn centred_text(painter: &Painter, centre: Pos2, text: &str, font: FontId, colour: Color32) {
    painter.text(centre, Align2::CENTER_CENTER, text, font, colour);
}

pub fn left_text(painter: &Painter, pos: Pos2, text: &str, font: FontId, colour: Color32) {
    painter.text(pos, Align2::LEFT_CENTER, text, font, colour);
}

/// The `0 16px 44px rgba(0,0,0,.35)` glass shadow, as layered soft rects.
pub fn glass_shadow(painter: &Painter, rect: Rect, radius: f32, pal: &Palette) {
    let steps = 12u32;
    for i in (1..=steps).rev() {
        let grow = i as f32 * 3.0;
        let frac = i as f32 / steps as f32;
        let alpha = (2.0 + 10.0 * (1.0 - frac)) as u8;
        painter.rect_filled(
            rect.translate(Vec2::new(0.0, 16.0)).expand(grow),
            corner_radius(radius + grow),
            with_alpha(pal.shadow, alpha.min(pal.shadow.a())),
        );
    }
}

/// `box-shadow: inset 0 1px 0 rgba(255,255,255,.28)` on the tab blob and
/// `.14` on glass surfaces.
pub fn inset_highlight(painter: &Painter, rect: Rect, radius: f32, alpha: u8) {
    let y = rect.top() + 0.5;
    let inset = radius.min(rect.width() / 2.0);
    painter.line_segment(
        [
            Pos2::new(rect.left() + inset, y),
            Pos2::new(rect.right() - inset, y),
        ],
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
        ),
    );
}

pub fn corner_radius(radius: f32) -> CornerRadius {
    CornerRadius::same(radius.round().clamp(0.0, 255.0) as u8)
}

pub fn rounded_fill(painter: &Painter, rect: Rect, radius: f32, fill: Color32) {
    painter.rect_filled(rect, corner_radius(radius), fill);
}

pub fn rounded_stroke(painter: &Painter, rect: Rect, radius: f32, stroke: Stroke) {
    painter.rect_stroke(rect, corner_radius(radius), stroke, StrokeKind::Inside);
}

/// Focus ring: `0 0 0 3px #7a5cff40, 0 0 26px #42dcff33` (omni) scaled by
/// the stylesheet's two shadow layers.
pub fn focus_glow(
    painter: &Painter,
    rect: Rect,
    radius: f32,
    pal: &Palette,
    ring: f32,
    glow: f32,
    strength: f32,
) {
    let ring_rect = rect.expand(ring);
    rounded_stroke(
        painter,
        ring_rect,
        radius + ring,
        Stroke::new(ring, with_alpha(pal.vio, (64.0 * strength) as u8)),
    );
    let steps = 16;
    for i in 1..=steps {
        let grow = ring + glow * (i as f32 / steps as f32);
        let alpha = (18.0 * (1.0 - i as f32 / (steps as f32 + 1.0)) * strength) as u8;
        rounded_stroke(
            painter,
            rect.expand(grow),
            radius + grow,
            Stroke::new(2.0_f32, with_alpha(pal.ice, alpha)),
        );
    }
}

/// The `.fav` marker: an 18px circle filled with
/// `linear-gradient(135deg, var(--ice), var(--dawn))` and a bold initial
/// in #060814.
pub fn draw_favicon(painter: &Painter, centre: Pos2, size: f32, letter: &str, pal: &Palette) {
    let r = size / 2.0;
    let steps = 24;
    for i in 0..steps {
        let x = -r + (2.0 * r) * (i as f32 + 0.5) / steps as f32;
        let half = (r * r - x * x).max(0.0).sqrt();
        let t = ((x + r) + r) / (4.0 * r); // 135deg: x+y across the box, y at centre
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(centre.x + x - r / steps as f32, centre.y - half),
                Pos2::new(centre.x + x + r / steps as f32, centre.y + half),
            ),
            CornerRadius::ZERO,
            lerp_color(pal.ice, pal.dawn, t),
        );
    }
    centred_text(
        painter,
        centre,
        letter,
        outfit(10.0, 700),
        Color32::from_rgb(6, 8, 20),
    );
}

/// Rounded-rectangle outline points with per-corner elliptical radii
/// (the CSS `border-radius:46% 54% 52% 48%/52% 46% 54% 48%` dial blob).
/// `morph` 0 = stylesheet radii, 1 = full circle.
pub fn blob_points(rect: Rect, morph: f32) -> Vec<Pos2> {
    let w = rect.width();
    let h = rect.height();
    let m = morph.clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| a + (b - a) * m;
    let tl = (lerp(0.46 * w, w / 2.0), lerp(0.52 * h, h / 2.0));
    let tr = (lerp(0.54 * w, w / 2.0), lerp(0.46 * h, h / 2.0));
    let br = (lerp(0.52 * w, w / 2.0), lerp(0.54 * h, h / 2.0));
    let bl = (lerp(0.48 * w, w / 2.0), lerp(0.48 * h, h / 2.0));
    let mut pts = Vec::new();
    let arc = |pts: &mut Vec<Pos2>, cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32| {
        for i in 0..=8 {
            let a = a0 + (a1 - a0) * (i as f32 / 8.0);
            pts.push(Pos2::new(cx + rx * a.cos(), cy + ry * a.sin()));
        }
    };
    use std::f32::consts::FRAC_PI_2;
    pts.push(Pos2::new(rect.left() + tl.0, rect.top()));
    pts.push(Pos2::new(rect.right() - tr.0, rect.top()));
    arc(
        &mut pts,
        rect.right() - tr.0,
        rect.top() + tr.1,
        tr.0,
        tr.1,
        -FRAC_PI_2,
        0.0,
    );
    pts.push(Pos2::new(rect.right(), rect.bottom() - br.1));
    arc(
        &mut pts,
        rect.right() - br.0,
        rect.bottom() - br.1,
        br.0,
        br.1,
        0.0,
        FRAC_PI_2,
    );
    pts.push(Pos2::new(rect.left() + bl.0, rect.bottom()));
    arc(
        &mut pts,
        rect.left() + bl.0,
        rect.bottom() - bl.1,
        bl.0,
        bl.1,
        FRAC_PI_2,
        std::f32::consts::PI,
    );
    pts.push(Pos2::new(rect.left(), rect.top() + tl.1));
    arc(
        &mut pts,
        rect.left() + tl.0,
        rect.top() + tl.1,
        tl.0,
        tl.1,
        std::f32::consts::PI,
        FRAC_PI_2 * 3.0,
    );
    pts
}

/// `cubic-bezier(.3,1.5,.5,1)` — the blob transition timing function.
pub fn bezier_blob(x: f32) -> f32 {
    let (x1, y1, x2, y2) = (0.3f32, 1.5f32, 0.5f32, 1.0f32);
    let bx = |t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * x1 + 3.0 * u * t * t * x2 + t * t * t
    };
    let by = |t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..32 {
        let mid = (lo + hi) / 2.0;
        if bx(mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    by((lo + hi) / 2.0)
}

/// The gradient F mark (ui/logo.svg paths). Strokes are tessellated
/// by epaint (feathered AA edges like the browser's SVG rasteriser)
/// with the gradient evaluated per vertex by projection onto the
/// SVG's userSpaceOnUse axis (10,58)->(58,6). Round caps are small
/// gradient fans so they blend into the stroke instead of showing
/// as flat discs.
pub fn draw_logo(painter: &Painter, rect: Rect) {
    let s = rect.width() / 64.0;
    let origin = rect.min;
    let steps = ((rect.width() * 1.5) as usize).clamp(24, 180);
    let cubic = |a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)| {
        (0..=steps)
            .map(|i| {
                let t = i as f32 / steps as f32;
                let u = 1.0 - t;
                (
                    u * u * u * a.0
                        + 3.0 * u * u * t * b.0
                        + 3.0 * u * t * t * c.0
                        + t * t * t * d.0,
                    u * u * u * a.1
                        + 3.0 * u * u * t * b.1
                        + 3.0 * u * t * t * c.1
                        + t * t * t * d.1,
                )
            })
            .collect::<Vec<_>>()
    };
    let mut main_u = vec![(19.0f32, 55.0f32), (19.0, 25.0)];
    main_u.extend(cubic((19.0, 25.0), (19.0, 13.0), (28.0, 8.0), (37.0, 11.0)));
    main_u.extend(cubic((37.0, 11.0), (45.0, 14.0), (50.0, 12.0), (55.0, 8.0)));
    let bar_u = cubic((19.0, 36.0), (27.0, 30.0), (33.0, 40.0), (43.0, 33.0));
    let grad = |ux: f32, uy: f32| {
        let t = (((ux - 10.0) * 48.0 + (uy - 58.0) * -52.0) / 5008.0).clamp(0.0, 1.0);
        gradient_color(t)
    };
    let to_screen = |x: f32, y: f32| Pos2::new(origin.x + x * s, origin.y + y * s);
    let screen = |pts: &[(f32, f32)]| {
        pts.iter()
            .map(|&(x, y)| to_screen(x, y))
            .collect::<Vec<_>>()
    };

    // Drop-shadow halo: wider feathered strokes in flat violet.
    let halo_col = Color32::from_rgb(122, 92, 255);
    let halo_scale = (rect.width() / 104.0).clamp(0.35, 1.0);
    for (extra, alpha) in [(5.0f32, 14u8), (2.5, 26)] {
        for (pts, w) in [(&main_u, 11.0f32), (&bar_u, 10.0f32)] {
            painter.add(Shape::line(
                screen(pts),
                egui::epaint::PathStroke::new(
                    (w + extra) * s,
                    with_alpha(halo_col, (alpha as f32 * halo_scale) as u8),
                ),
            ));
        }
    }
    for (pts_u, w) in [(&main_u, 11.0f32), (&bar_u, 10.0f32)] {
        let pts = screen(pts_u);
        let stroke = egui::epaint::PathStroke::new_uv(w * s, move |_bb, pos| {
            let ux = (pos.x - origin.x) / s;
            let uy = (pos.y - origin.y) / s;
            let t = (((ux - 10.0) * 48.0 + (uy - 58.0) * -52.0) / 5008.0).clamp(0.0, 1.0);
            gradient_color(t)
        });
        painter.add(Shape::line(pts.clone(), stroke));
        // Round cap fans (gradient per vertex, feathered outer ring).
        let n = pts.len();
        let half = w * s / 2.0;
        let feather = 0.75 * s;
        let mut verts: Vec<egui::epaint::Vertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        for end in [0usize, n - 1] {
            let tangent = {
                let a = pts[end.saturating_sub(1)];
                let b = pts[(end + 1).min(n - 1)];
                let d = b - a;
                d / d.length().max(1e-6)
            };
            let outward = if end == 0 { -tangent } else { tangent };
            let normal = Vec2::new(-tangent.y, tangent.x);
            let centre = pts[end];
            let (cu_x, cu_y) = pts_u[end];
            let centre_idx = verts.len() as u32;
            verts.push(egui::epaint::Vertex::untextured(centre, grad(cu_x, cu_y)));
            let inner_start = verts.len() as u32;
            for k in 0..=6u32 {
                let f = k as f32 / 6.0;
                let dir = normal * (std::f32::consts::PI * f).cos()
                    + outward * (std::f32::consts::PI * f).sin();
                let pos = centre + dir * half;
                let (ux, uy) = ((pos.x - origin.x) / s, (pos.y - origin.y) / s);
                verts.push(egui::epaint::Vertex::untextured(pos, grad(ux, uy)));
            }
            let outer_start = verts.len() as u32;
            for k in 0..=6u32 {
                let f = k as f32 / 6.0;
                let dir = normal * (std::f32::consts::PI * f).cos()
                    + outward * (std::f32::consts::PI * f).sin();
                let pos = centre + dir * (half + feather);
                let (ux, uy) = ((pos.x - origin.x) / s, (pos.y - origin.y) / s);
                verts.push(egui::epaint::Vertex::untextured(
                    pos,
                    with_alpha(grad(ux, uy), 0),
                ));
            }
            for k in 0..6u32 {
                indices.extend([
                    centre_idx,
                    inner_start + k,
                    inner_start + k + 1,
                    inner_start + k,
                    outer_start + k,
                    inner_start + k + 1,
                    outer_start + k,
                    outer_start + k + 1,
                    inner_start + k + 1,
                ]);
            }
        }
        painter.add(Shape::Mesh(std::sync::Arc::new(egui::Mesh {
            indices,
            vertices: verts,
            texture_id: egui::TextureId::default(),
        })));
    }
    // The dot: violet halo fan behind it (the SVG's drop-shadow),
    // then a gradient fan with a mid ring and feathered outer ring.
    {
        let centre = to_screen(52.0, 29.0);
        let ring = 24u32;
        let mut halo_verts = vec![egui::epaint::Vertex::untextured(
            centre,
            with_alpha(halo_col, (52.0 * halo_scale) as u8),
        )];
        let mut halo_indices = Vec::new();
        for &(radius, alpha) in &[(6.2f32, 30u8), (9.0f32, 0u8)] {
            for k in 0..ring {
                let a = (k as f32 / ring as f32) * std::f32::consts::TAU;
                halo_verts.push(egui::epaint::Vertex::untextured(
                    to_screen(52.0 + radius * a.cos(), 29.0 + radius * a.sin()),
                    with_alpha(halo_col, (alpha as f32 * halo_scale) as u8),
                ));
            }
        }
        for k in 0..ring {
            let i0 = 1 + k;
            let i1 = 1 + (k + 1) % ring;
            let o0 = 1 + ring + k;
            let o1 = 1 + ring + (k + 1) % ring;
            halo_indices.extend([0, i0, i1, i0, o0, i1, o0, o1, i1]);
        }
        painter.add(Shape::Mesh(std::sync::Arc::new(egui::Mesh {
            indices: halo_indices,
            vertices: halo_verts,
            texture_id: egui::TextureId::default(),
        })));
        let mut verts = vec![egui::epaint::Vertex::untextured(centre, grad(52.0, 29.0))];
        let mut indices = Vec::new();
        for &(radius, feathered) in &[(2.25f32, false), (4.5f32, false), (5.25f32, true)] {
            for k in 0..ring {
                let a = (k as f32 / ring as f32) * std::f32::consts::TAU;
                let ux = 52.0 + radius * a.cos();
                let uy = 29.0 + radius * a.sin();
                let c = grad(ux, uy);
                verts.push(egui::epaint::Vertex::untextured(
                    to_screen(ux, uy),
                    if feathered { with_alpha(c, 0) } else { c },
                ));
            }
        }
        for k in 0..ring {
            let i0 = 1 + k;
            let i1 = 1 + (k + 1) % ring;
            indices.extend([0, i0, i1]);
            for r in 0..2u32 {
                let a0 = 1 + r * ring + k;
                let a1 = 1 + r * ring + (k + 1) % ring;
                let b0 = 1 + (r + 1) * ring + k;
                let b1 = 1 + (r + 1) * ring + (k + 1) % ring;
                indices.extend([a0, b0, a1, b0, b1, a1]);
            }
        }
        painter.add(Shape::Mesh(std::sync::Arc::new(egui::Mesh {
            indices,
            vertices: verts,
            texture_id: egui::TextureId::default(),
        })));
    }
}

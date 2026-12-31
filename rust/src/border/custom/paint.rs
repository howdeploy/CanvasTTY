//! Static egui meshes. Repeating gradients use one texture strip, independent of the card area.
use super::css::{
    ATTENTION, Axis, BUTTON_FOCUS, BUTTON_HOVER, Clip, Edge, Fill, HOVER, Part, Pattern, Ramp,
    SELECTED, Shadow, Sheet, Style, Tint,
};
use super::*;
use std::f32::consts::FRAC_PI_2;

impl Tint {
    fn resolve(self, base: Color32, fg: Color32) -> Color32 {
        match self {
            Self::Fixed(c) => c,
            Self::Current => fg,
            Self::Terminal => base,
        }
    }
}

impl Ramp {
    pub(super) fn sample(&self, t: f32) -> Color32 {
        let i = self.stops.partition_point(|(at, _)| *at <= t);
        if i == 0 {
            return self.stops[0].1;
        }
        let (a, left) = self.stops[i - 1];
        let Some(&(b, right)) = self.stops.get(i) else {
            return left;
        };
        left.lerp_to_gamma(right, (t - a) / (b - a))
    }
    fn coordinates(&self, r: Rect, z: f32) -> (Pos2, Vec2, Vec2) {
        // A diagonal CSS direction runs perpendicular to the opposite corners.
        let dir = match self.axis {
            Axis::Angle(a) => vec2(a.sin(), -a.cos()),
            Axis::Side(side) => (side / r.size().max(Vec2::splat(0.001))).normalized(),
            Axis::Radial {
                at,
                circle,
                closest,
                corner,
            } => {
                let center = r.min + at * r.size();
                let a = center - r.min;
                let b = r.max - center;
                let mut radius = if closest { a.min(b) } else { a.max(b) };
                if circle {
                    radius = Vec2::splat(if corner {
                        radius.length()
                    } else if closest {
                        radius.min_elem()
                    } else {
                        radius.max_elem()
                    });
                } else if corner {
                    radius *= std::f32::consts::SQRT_2;
                }
                let scale = Vec2::splat(0.5) / radius.max(Vec2::splat(0.001));
                return (center, Vec2::X * scale.x, Vec2::Y * scale.y);
            }
        };
        let extent = (r.size().dot(dir.abs())).max(0.001);
        let period = self.period.map_or(extent, |n| (n * z).max(0.25));
        (
            r.center() + dir * ((period - extent) * 0.5),
            dir / period,
            Vec2::ZERO,
        )
    }
    fn draw(&self, p: &Painter, r: Rect, corners: CornerRadius, z: f32, alpha: f32) {
        let tex = self.texture.get_or_init(|| {
            if matches!(self.axis, Axis::Radial { .. }) {
                const N: usize = 192;
                let pixels = (0..N * N)
                    .map(|i| {
                        let p = vec2((i % N) as f32 + 0.5, (i / N) as f32 + 0.5);
                        self.sample((p * (2. / N as f32) - Vec2::splat(1.)).length())
                    })
                    .collect();
                return p.ctx().load_texture(
                    "terminal-css-radial",
                    ColorImage::new([N, N], pixels),
                    TextureOptions::LINEAR,
                );
            }
            let options = if self.period.is_some() {
                TextureOptions::NEAREST_REPEAT
            } else {
                TextureOptions::LINEAR
            };
            let pixels = (0..512)
                .map(|i| self.sample((i as f32 + 0.5) / 512.))
                .collect();
            p.ctx().load_texture(
                "terminal-css-gradient",
                ColorImage::new([512, 1], pixels),
                options,
            )
        });
        let (center, u, v) = self.coordinates(r, z);
        let color = Color32::WHITE.gamma_multiply(alpha);
        let vertex = |pos| epaint::Vertex {
            pos,
            uv: pos2((pos - center).dot(u) + 0.5, (pos - center).dot(v) + 0.5),
            color,
        };
        let mut mesh = Mesh::with_texture(tex.id());
        mesh.vertices.push(vertex(r.center()));
        let points = [
            (r.left_top(), corners.nw, vec2(1., 1.)),
            (r.right_top(), corners.ne, vec2(-1., 1.)),
            (r.right_bottom(), corners.se, vec2(-1., -1.)),
            (r.left_bottom(), corners.sw, vec2(1., -1.)),
        ];
        for (n, (pos, size, inward)) in points.into_iter().enumerate() {
            let rad = (size as f32).min(0.5 * r.size().min_elem());
            if rad < 0.5 {
                mesh.vertices.push(vertex(pos));
                continue;
            }
            let center = pos + inward * rad;
            for i in 0..=5 {
                let angle = FRAC_PI_2 * (2. + n as f32 + i as f32 / 5.);
                mesh.vertices
                    .push(vertex(center + vec2(angle.cos(), angle.sin()) * rad));
            }
        }
        let end = mesh.vertices.len() as u32 - 1;
        for i in 1..=end {
            mesh.add_triangle(0, i, if i == end { 1 } else { i + 1 });
        }
        p.add(mesh);
    }
}

#[derive(Clone, Copy)]
struct Region {
    r: Rect,
    radius: CornerRadius,
    z: f32,
    base: Color32,
    fg: Color32,
    alpha: f32,
}
impl Region {
    fn shadow(self, p: &Painter, sh: &Shadow) {
        let color = sh
            .color
            .resolve(self.base, self.fg)
            .gamma_multiply(self.alpha);
        let delta = sh.displacement * self.z;
        let spread = sh.spread * self.z;
        let blur = sh.blur * self.z;
        if sh.inner {
            let amount = [delta.y, -delta.x, -delta.y, delta.x];
            let steps = if blur < 1. { 1 } else { 8 };
            for i in 0..steps {
                let size = spread + blur * (i as f32 + 0.5) / steps as f32;
                let shade = color.gamma_multiply(1. / steps as f32);
                if amount.iter().all(|n| *n == 0.) && size > 0. {
                    p.rect_stroke(self.r, self.radius, (size, shade), StrokeKind::Inside);
                } else {
                    for (side, offset) in amount.iter().enumerate() {
                        self.line(p, side, size + offset, shade);
                    }
                }
            }
        } else {
            let shape = self.r.expand(spread).translate(delta);
            if !shape.is_positive() {
                return;
            }
            p.add(
                epaint::Shadow {
                    offset: [0, 0],
                    blur: blur.round() as u8,
                    spread: 0,
                    color,
                }
                .as_shape(shape, self.radius),
            );
        }
    }
    fn line(self, p: &Painter, n: usize, w: f32, color: Color32) {
        if w <= 0. {
            return;
        }
        let r = self.r;
        let strip = match n {
            0 => r.with_max_y(r.top() + w),
            1 => r.with_min_x(r.right() - w),
            2 => r.with_min_y(r.bottom() - w),
            _ => r.with_max_x(r.left() + w),
        };
        p.rect_filled(strip.intersect(r), 0., color);
    }
    fn stroke(self, p: &Painter, style: &Style, default: Stroke) {
        let widths = style.edges.map(|edge| edge.width(self.z, default.width));
        if let Some(source) = style
            .border_image
            .as_ref()
            .and_then(|layers| layers.first())
        {
            let [top, right, bottom, left] = widths;
            let r = self.r;
            let middle = r.with_min_y(r.top() + top).with_max_y(r.bottom() - bottom);
            for edge in [
                r.with_max_y(r.top() + top),
                middle.with_min_x(r.right() - right),
                r.with_min_y(r.bottom() - bottom),
                middle.with_max_x(r.left() + left),
            ] {
                let area = edge.intersect(r).intersect(p.clip_rect());
                if !area.is_positive() {
                    continue;
                }
                match &source.fill {
                    Fill::Solid(tint) => {
                        p.rect_filled(
                            area,
                            0.,
                            tint.resolve(self.base, self.fg).gamma_multiply(self.alpha),
                        );
                    }
                    Fill::Gradient(ramp) => ramp.draw(
                        &p.with_clip_rect(area),
                        r,
                        CornerRadius::ZERO,
                        self.z,
                        self.alpha,
                    ),
                }
            }
        } else {
            let same = style.edges.windows(2).all(|e| e[0] == e[1]);
            for (side, edge) in style
                .edges
                .iter()
                .enumerate()
                .take(if same { 1 } else { 4 })
            {
                let color = edge.color.map_or_else(
                    || {
                        if edge.width.is_some() || edge.pattern.is_some() {
                            self.fg
                        } else {
                            default.color
                        }
                    },
                    |c| c.resolve(self.base, self.fg),
                );
                let w = widths[side];
                if w <= 0. || color == Color32::TRANSPARENT {
                    continue;
                }
                let r = self.r;
                let clip = if same {
                    r
                } else {
                    match side {
                        0 => r.with_max_y(r.top() + w),
                        1 => r.with_min_x(r.right() - w),
                        2 => r.with_min_y(r.bottom() - w),
                        _ => r.with_max_x(r.left() + w),
                    }
                };
                let painter = p.with_clip_rect(clip.intersect(p.clip_rect()));
                border_line(
                    &painter,
                    r,
                    self.radius,
                    w,
                    color.gamma_multiply(self.alpha),
                    edge.pattern.unwrap_or_default(),
                );
            }
        }
        let width = style.outline.width(self.z, 0.);
        if width > 0. {
            let offset = style.offset.unwrap_or_default() * self.z;
            let r = self.r.expand(offset + width);
            let tint = style
                .outline
                .color
                .unwrap_or(Tint::Current)
                .resolve(self.base, self.fg);
            border_line(
                p,
                r,
                self.radius + small((offset + width).max(0.)),
                width,
                tint.gamma_multiply(self.alpha),
                style.outline.pattern.unwrap_or_default(),
            );
        }
    }
    fn paint(self, p: &Painter, style: &Style) {
        if !self.r.is_positive() {
            return;
        }
        let shadows = style.shadows.as_deref().unwrap_or_default();
        for sh in shadows.iter().rev().filter(|s| !s.inner) {
            self.shadow(p, sh);
        }
        if let Some(tint) = style.backdrop {
            let color = tint.resolve(self.base, self.fg).gamma_multiply(self.alpha);
            if color != Color32::TRANSPARENT {
                p.rect_filled(self.r, self.radius, color);
            }
        }
        if let Some(layers) = &style.layers {
            for layer in layers.iter().rev() {
                let (r, corners) = match layer.clip {
                    Clip::Box => (self.r, self.radius),
                    Clip::Padding => (
                        style.padding(self.r, self.z, 0.),
                        self.radius - small(style.width() * self.z),
                    ),
                    Clip::Top(n) => (
                        self.r
                            .with_max_y(self.r.top() + n * self.z)
                            .intersect(self.r),
                        CornerRadius::ZERO,
                    ),
                    Clip::Bottom(n) => (
                        self.r
                            .with_min_y(self.r.bottom() - n * self.z)
                            .intersect(self.r),
                        CornerRadius::ZERO,
                    ),
                };
                if !r.is_positive() {
                    continue;
                }
                match &layer.fill {
                    Fill::Solid(c) => {
                        p.rect_filled(
                            r,
                            corners,
                            c.resolve(self.base, self.fg).gamma_multiply(self.alpha),
                        );
                    }
                    Fill::Gradient(ramp) => ramp.draw(p, r, corners, self.z, self.alpha),
                }
            }
        } else if style.backdrop.is_none() && self.base != Color32::TRANSPARENT {
            p.rect_filled(self.r, self.radius, self.base.gamma_multiply(self.alpha));
        }
        for sh in shadows.iter().rev().filter(|s| s.inner) {
            self.shadow(p, sh);
        }
    }
}

fn border_line(
    p: &Painter,
    r: Rect,
    radius: CornerRadius,
    w: f32,
    color: Color32,
    pattern: Pattern,
) {
    if !r.is_positive() || !r.intersects(p.clip_rect()) || w <= 0. || color == Color32::TRANSPARENT
    {
        return;
    }
    match pattern {
        Pattern::Hidden => {}
        Pattern::Double if w >= 3. => {
            let part = (w / 3.).round();
            p.rect_stroke(r, radius, (part, color), StrokeKind::Inside);
            let inner = r.shrink(w - part);
            if inner.is_positive() {
                p.rect_stroke(
                    inner,
                    radius - small(w - part),
                    (part, color),
                    StrokeKind::Inside,
                );
            }
        }
        Pattern::Dotted | Pattern::Dashed => {
            let centerline = r.shrink(w / 2.);
            if !centerline.is_positive() {
                return;
            }
            let mut path = Vec::new();
            epaint::tessellator::path::rounded_rectangle(
                &mut path,
                centerline,
                (radius - small(w / 2.)).into(),
            );
            if let Some(first) = path.first().copied() {
                path.push(first);
            }
            let spacing = w.max(1.).max((r.width() + r.height()) / 2048.);
            if pattern == Pattern::Dotted {
                p.extend(Shape::dotted_line(&path, color, 2. * spacing, w / 2.));
            } else {
                p.extend(Shape::dashed_line(
                    &path,
                    (w, color),
                    3. * spacing,
                    2. * spacing,
                ));
            }
        }
        _ => {
            p.rect_stroke(r, radius, (w, color), StrokeKind::Inside);
        }
    }
}

impl Edge {
    fn width(self, z: f32, default: f32) -> f32 {
        if self.pattern == Some(Pattern::Hidden) {
            return 0.;
        }
        self.width.map_or_else(
            || {
                if self.color.is_some() || self.pattern.is_some() {
                    z
                } else {
                    default
                }
            },
            |n| n * z,
        )
    }
}

fn small(n: f32) -> u8 {
    n.round() as u8
}
impl Style {
    fn corners(&self, z: f32, base: CornerRadius) -> CornerRadius {
        self.radius.map_or(base, |values| {
            let [nw, ne, se, sw] = values.map(|n| small(n * z));
            CornerRadius { nw, ne, se, sw }
        })
    }
    fn width(&self) -> f32 {
        self.edges
            .iter()
            .map(|e| e.width(1., 0.))
            .fold(0., f32::max)
    }
    fn padding(&self, rect: Rect, z: f32, default: f32) -> Rect {
        let [t, r, b, l] = self.edges.map(|e| e.width(z, default));
        Rect::from_min_max(rect.min + vec2(l, t), rect.max - vec2(r, b))
    }
    fn foreground(&self, default: Color32) -> Color32 {
        self.color.map_or(default, |c| c.resolve(default, default))
    }
}

pub(crate) struct Frame {
    body: Style,
    header: Style,
    surface: Style,
    buttons: [Style; 4],
    z: f32,
}
impl Frame {
    pub(super) fn new(sheet: &Sheet, z: f32, selected: bool, hover: bool, attention: bool) -> Self {
        let state = if selected { SELECTED } else { 0 }
            | if hover { HOVER } else { 0 }
            | if attention { ATTENTION } else { 0 };
        let buttons = [0, BUTTON_HOVER, BUTTON_FOCUS, BUTTON_HOVER | BUTTON_FOCUS]
            .map(|extra| sheet.resolve(Part::Button, state | extra));
        Self {
            z,
            buttons,
            body: sheet.resolve(Part::Card, state),
            header: sheet.resolve(Part::Header, state),
            surface: sheet.resolve(Part::Surface, state),
        }
    }
    pub(crate) fn corners(&self) -> CornerRadius {
        self.body
            .corners(self.z, CornerRadius::same(small(17. * self.z)))
    }
    pub(crate) fn shadow(&self) -> bool {
        self.body.shadows.is_some()
    }
    pub(crate) fn outline(&self) -> bool {
        self.body.outline.width.is_some()
    }
    pub(crate) fn foreground(&self) -> Color32 {
        self.header.foreground(self.body.foreground(Color32::WHITE))
    }
    fn root(&self, r: Rect, base: Color32) -> Region {
        Region {
            r,
            radius: self.corners(),
            z: self.z,
            base,
            fg: self.body.foreground(Color32::WHITE),
            alpha: self.body.opacity.unwrap_or(1.),
        }
    }
    pub(crate) fn header_bounds(&self, r: Rect) -> Rect {
        if r.height() == 0. {
            return r;
        }
        let inner = self.body.padding(r, self.z, self.z);
        inner.with_max_y(inner.top() + r.height())
    }
    fn surface_rect(&self, r: Rect, header: Rect) -> Rect {
        if header.height() == 0. {
            return r;
        }
        let inner = self.body.padding(r, self.z, self.z);
        if !inner.is_positive() {
            return r.with_min_y(header.bottom());
        }
        inner.with_min_y(header.bottom().max(inner.top()))
    }
    pub(crate) fn content(&self, r: Rect, header: Rect) -> Rect {
        self.surface
            .padding(self.surface_rect(r, header), self.z, 0.)
    }
    pub(crate) fn background(&self, p: &Painter, r: Rect, header: Rect, base: Color32) {
        let root = self.root(r, base);
        // Fullscreen suppresses the card border, header and shadow, not the surface.
        let curve = if header.height() == 0. {
            CornerRadius::ZERO
        } else {
            root.paint(p, &self.body);
            root.radius - small(self.body.width() * self.z)
        };
        let surface = Region {
            r: self.surface_rect(r, header),
            radius: self.surface.corners(
                self.z,
                CornerRadius {
                    se: curve.se,
                    sw: curve.sw,
                    ..Default::default()
                },
            ),
            fg: self.surface.foreground(root.fg),
            alpha: root.alpha * self.surface.opacity.unwrap_or(1.),
            ..root
        };
        surface.paint(p, &self.surface);
        surface.stroke(p, &self.surface, Stroke::NONE);
    }
    pub(crate) fn edge(&self, p: &Painter, r: Rect) {
        // The final stroke stays visible when the terminal draws to the edge of the card.
        self.root(r, Color32::TRANSPARENT).stroke(
            p,
            &self.body,
            super::super::edge("classic", self.z),
        );
    }
    pub(crate) fn header(&self, p: &Painter, top: Rect, base: Color32) {
        let curve = self.corners() - small(self.body.width() * self.z);
        let region = Region {
            r: top,
            radius: self.header.corners(
                self.z,
                CornerRadius {
                    nw: curve.nw,
                    ne: curve.ne,
                    ..Default::default()
                },
            ),
            z: self.z,
            base,
            fg: self.foreground(),
            alpha: self.header.opacity.unwrap_or(1.) * self.body.opacity.unwrap_or(1.),
        };
        region.paint(p, &self.header);
        region.stroke(p, &self.header, Stroke::NONE);
    }
    pub(crate) fn heading(&self, p: &Painter, area: Rect, label: &str) {
        if !area.is_positive() {
            return;
        }
        let fg = self.foreground();
        let galley =
            crate::card_summary::line(p, label, fonts::code(12. * self.z), fg, area.width(), 0.);
        let at = area.left_center() - vec2(0., galley.size().y * 0.5);
        p.with_clip_rect(area.intersect(p.clip_rect()))
            .galley(at, galley, fg);
    }
    pub(crate) fn button(&self, p: &Painter, r: Rect, hover: bool, focus: bool) -> Color32 {
        let style = &self.buttons[usize::from(hover) + 2 * usize::from(focus)];
        let amount = if hover { 38 } else { 16 };
        let region = Region {
            r,
            radius: style.corners(self.z, CornerRadius::same(small(7. * self.z))),
            z: self.z,
            base: Color32::from_white_alpha(amount),
            fg: style.foreground(self.foreground()),
            alpha: self.body.opacity.unwrap_or(1.)
                * self.header.opacity.unwrap_or(1.)
                * style.opacity.unwrap_or(1.),
        };
        region.paint(p, style);
        region.stroke(p, style, Stroke::NONE);
        region.fg
    }
    pub(super) fn preview(&self, p: &Painter, r: Rect) {
        let head = self.header_bounds(r.with_max_y(r.top() + 17.5));
        self.background(p, r, head, rgb(0x202430));
        self.header(p, head, rgb(0x353a48));
        for i in 0..3 {
            p.circle_filled(
                head.left_center() + vec2(9. + 7.6 * i as f32, 0.),
                2.2,
                self.foreground(),
            );
            let pos = head.left_bottom() + vec2(8., 8. + i as f32 * 8.);
            p.rect_filled(
                Rect::from_min_size(pos, vec2((r.width() - 16.) * [0.68, 0.43, 0.55][i], 3.)),
                2.,
                rgb(0x9ec4b7),
            );
        }
        for i in 0..2 {
            self.button(
                p,
                Rect::from_center_size(
                    head.right_center() - vec2(9. + 10. * i as f32, 0.),
                    Vec2::splat(7.),
                ),
                false,
                false,
            );
        }
        self.edge(p, r);
    }
}

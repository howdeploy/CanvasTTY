//! Deliberately closed subset of SkinRegistry.ts. A declaration must become typed paint data
//! before the stylesheet may be activated or returned over the opt-in sharing channel.
use super::*;

const INVALID: &str = "Invalid or unsupported terminal skin CSS";
const SCOPE: &str = "Unsupported selector or selector outside the terminal";
const UNSAFE: &str = "Unsafe CSS directive, URL or escape";
const LIMITS: &str = "Too many rules, layers, stops or nested values";

pub(super) const SELECTED: u8 = 1;
pub(super) const HOVER: u8 = 2;
pub(super) const ATTENTION: u8 = 4;
pub(super) const BUTTON_HOVER: u8 = 8;
pub(super) const BUTTON_FOCUS: u8 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Part {
    Card,
    Header,
    Surface,
    Button,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Tint {
    Fixed(Color32),
    Terminal,
    Current,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Clip {
    Box,
    Padding,
    Top(f32),
    Bottom(f32),
}

#[derive(Clone, Copy)]
pub(super) enum Axis {
    Angle(f32),
    Side(Vec2),
    Radial {
        at: Vec2,
        circle: bool,
        closest: bool,
        corner: bool,
    },
}
pub(super) struct Ramp {
    pub axis: Axis,
    pub period: Option<f32>,
    pub stops: Vec<(f32, Color32)>,
    pub texture: OnceLock<TextureHandle>,
}
pub(super) enum Fill {
    Solid(Tint),
    Gradient(Ramp),
}
pub(super) struct Layer {
    pub fill: Fill,
    pub clip: Clip,
}
pub(super) struct Shadow {
    pub inner: bool,
    pub displacement: Vec2,
    pub blur: f32,
    pub spread: f32,
    pub color: Tint,
}
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) enum Pattern {
    #[default]
    Solid,
    Hidden,
    Double,
    Dotted,
    Dashed,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Edge {
    pub pattern: Option<Pattern>,
    pub width: Option<f32>,
    pub color: Option<Tint>,
}
impl Edge {
    fn merge(&mut self, other: Self) {
        self.pattern = other.pattern.or(self.pattern);
        self.width = other.width.or(self.width);
        self.color = other.color.or(self.color);
    }
}
#[derive(Default, Clone)]
pub(super) struct Style {
    pub edges: [Edge; 4],
    pub backdrop: Option<Tint>,
    pub border_image: Option<Arc<[Layer]>>,
    pub layers: Option<Arc<[Layer]>>,
    pub shadows: Option<Arc<[Shadow]>>,
    pub outline: Edge,
    pub offset: Option<f32>,
    pub radius: Option<[f32; 4]>,
    pub color: Option<Tint>,
    pub opacity: Option<f32>,
}
impl Style {
    fn merge(&mut self, style: &Style) {
        for (side, e) in self.edges.iter_mut().zip(style.edges) {
            side.merge(e);
        }
        self.outline.merge(style.outline);
        self.backdrop = style.backdrop.or(self.backdrop);
        if style.border_image.is_some() {
            self.border_image.clone_from(&style.border_image);
        }
        self.radius = style.radius.or(self.radius);
        self.offset = style.offset.or(self.offset);
        self.color = style.color.or(self.color);
        self.opacity = style.opacity.or(self.opacity);
        if style.layers.is_some() {
            self.layers.clone_from(&style.layers);
        }
        if style.shadows.is_some() {
            self.shadows.clone_from(&style.shadows);
        }
    }
}
#[path = "calc.rs"]
mod calc;
#[path = "cascade.rs"]
mod cascade;
pub(super) use cascade::Sheet;

fn parts(s: &str, delimiter: char) -> Checked<Vec<&str>> {
    let mut depth = 0u8;
    let mut start = 0;
    let mut pieces = Vec::new();
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => {
                depth += 1;
                if depth > 6 {
                    return Err(LIMITS);
                }
            }
            ')' => depth = depth.checked_sub(1).ok_or(INVALID)?,
            c if depth == 0 && (c == delimiter || delimiter == ' ' && c.is_whitespace()) => {
                let part = s[start..i].trim();
                if !part.is_empty() || delimiter != ' ' {
                    pieces.push(part);
                }
                start = i + c.len_utf8();
                if pieces.len() > 128 {
                    return Err(LIMITS);
                }
            }
            _ => (),
        }
    }
    if depth != 0 {
        return Err(INVALID);
    }
    let end = s[start..].trim();
    if !end.is_empty() || delimiter != ' ' {
        pieces.push(end);
    }
    Ok(pieces)
}

fn condition(s: &str, slug: &str) -> Checked<(Part, u8, u8)> {
    let s = s.strip_prefix(".terminal-card").ok_or(SCOPE)?;
    let mut s = s.trim_end();
    let mut flags = 0;
    let mut priority = 0;
    let mut predicates = 0;
    while !s.is_empty() && !s.starts_with(char::is_whitespace) && !s.starts_with('>') {
        let (next, flag) = if let Some(r) = s
            .strip_prefix(".terminal-card--selected")
            .or_else(|| s.strip_prefix(":focus-within"))
            .or_else(|| s.strip_prefix(":focus-visible"))
        {
            (r, SELECTED)
        } else if let Some(r) = s.strip_prefix(".terminal-card--attention") {
            (r, ATTENTION)
        } else if let Some(r) = s.strip_prefix(":hover") {
            (r, HOVER)
        } else if let Some(r) = s.strip_prefix(":is(").or_else(|| s.strip_prefix(":where(")) {
            let (test, r) = r.split_once(')').ok_or(SCOPE)?;
            if !test.split(',').all(|t| {
                matches!(
                    t.trim(),
                    ":focus-within" | ".terminal-card--selected" | ":focus-visible"
                )
            }) {
                return Err(SCOPE);
            }
            (r, SELECTED)
        } else if let Some(attr) = s.strip_prefix('[') {
            let (value, r) = attr.split_once(']').ok_or(SCOPE)?;
            let (key, value) = value.split_once('=').ok_or(SCOPE)?;
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .ok_or(SCOPE)?;
            if !matches!(key.trim(), "data-border-skin" | "data-custom-border-skin")
                || !(value == "classic" && key.trim() == "data-border-skin"
                    || value.strip_prefix("custom:") == Some(slug))
            {
                return Err(SCOPE);
            }
            (r, 0)
        } else {
            return Err(SCOPE);
        };
        flags |= flag;
        priority += u8::from(!s.starts_with(":where("));
        predicates += 1;
        if predicates > 8 {
            return Err(LIMITS);
        }
        s = next;
    }
    let suffix = s.replace('>', " ");
    let suffix = suffix.split_whitespace().collect::<Vec<_>>().join(" ");
    let part = match suffix.as_str() {
        "" if s.is_empty() => Part::Card,
        ".terminal-card__header" => Part::Header,
        ".terminal-card__surface" | ".output" => Part::Surface,
        actions => {
            let actions = actions
                .strip_prefix(".terminal-card__header ")
                .unwrap_or(actions);
            let pseudo = actions
                .strip_prefix(".terminal-card__actions button")
                .ok_or(SCOPE)?;
            flags |= match pseudo {
                "" => 0,
                ":hover" => BUTTON_HOVER,
                ":focus-visible" | ":focus" => BUTTON_FOCUS,
                ":hover:focus-visible" | ":focus-visible:hover" => BUTTON_HOVER | BUTTON_FOCUS,
                _ => return Err(SCOPE),
            };
            priority += u8::from(!pseudo.is_empty());
            Part::Button
        }
    };
    Ok((part, flags, priority))
}

fn number(s: &str) -> Checked<f32> {
    s.parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or(INVALID)
}
fn px(s: &str) -> Checked<f32> {
    let value = if let Some(v) = s.strip_suffix("px") {
        number(v)?
    } else if number(s)? == 0. {
        0.
    } else {
        return Err(INVALID);
    };
    if value.abs() > 256. {
        return Err(LIMITS);
    }
    Ok(value)
}
fn thickness(s: &str) -> Checked<f32> {
    let width = px(s)?;
    if !(0.0..=48.).contains(&width) {
        return Err(LIMITS);
    }
    Ok(width)
}

fn color(s: &str) -> Checked<Tint> {
    use cssparser::color::{parse_hash_color, parse_named_color};
    let make = |r, g, b, a: f32| {
        Tint::Fixed(Color32::from_rgba_unmultiplied(
            r,
            g,
            b,
            (255. * a.clamp(0., 1.)).round() as u8,
        ))
    };
    if let Some(hash) = s.strip_prefix('#') {
        let (r, g, b, a) = parse_hash_color(hash.as_bytes()).map_err(|_| INVALID)?;
        return Ok(make(r, g, b, a));
    }
    if s == "var(--terminal-background)" {
        return Ok(Tint::Terminal);
    }
    if let Some(raw) = s
        .strip_prefix("rgb(")
        .or_else(|| s.strip_prefix("rgba("))
        .or_else(|| s.strip_prefix("hsl("))
        .or_else(|| s.strip_prefix("hsla("))
        .and_then(|v| v.strip_suffix(')'))
    {
        let list = raw.replace([',', '/'], " ");
        let values = list.split_whitespace().collect::<Vec<_>>();
        if !(3..=4).contains(&values.len()) {
            return Err(INVALID);
        }
        let channel = |raw: &str, max: f32| -> Checked<f32> {
            let v = if let Some(percent) = raw.strip_suffix('%') {
                number(percent)? * max / 100.
            } else {
                number(raw)?
            };
            if !(0.0..=max).contains(&v) {
                return Err(INVALID);
            }
            Ok(v)
        };
        let c = |i: usize| channel(values[i], 255.).map(|v| v.round() as u8);
        let a = values
            .get(3)
            .map(|v| channel(v, 1.))
            .transpose()?
            .unwrap_or(1.);
        if s.starts_with("hsl") {
            let h = angle(values[0])? / 30.;
            let sat = channel(values[1], 1.)?;
            let light = channel(values[2], 1.)?;
            let chroma = sat * light.min(1. - light);
            let rgb = |n: f32| {
                let k = (n + h).rem_euclid(12.);
                let v = light - chroma * (k - 3.).min(9. - k).clamp(-1., 1.);
                (v * 255.).round() as u8
            };
            return Ok(make(rgb(0.), rgb(8.), rgb(4.), a));
        }
        return Ok(make(c(0)?, c(1)?, c(2)?, a));
    }
    match s {
        "transparent" => Ok(Tint::Fixed(Color32::TRANSPARENT)),
        "currentcolor" => Ok(Tint::Current),
        _ => {
            let (r, g, b) = parse_named_color(s).map_err(|_| INVALID)?;
            Ok(make(r, g, b, 1.))
        }
    }
}

fn angle(s: &str) -> Checked<f32> {
    for (unit, scale) in [
        ("turn", 360.),
        ("grad", 0.9),
        ("deg", 1.),
        ("rad", 180. / std::f32::consts::PI),
        ("", 1.),
    ] {
        if let Some(n) = s.strip_suffix(unit) {
            return Ok((number(n)?.rem_euclid(360. / scale) * scale).rem_euclid(360.));
        }
    }
    Err(INVALID)
}

fn radial(header: &str) -> Checked<Axis> {
    let (shape, position) = match header.strip_prefix("at ") {
        Some(at) => ("", at),
        None => header.split_once(" at ").unwrap_or((header, "center")),
    };
    let mut circle = None;
    let mut size = None;
    for word in shape.split_whitespace() {
        match word {
            "circle" | "ellipse" if circle.is_none() => circle = Some(word == "circle"),
            "closest-side" | "closest-corner" | "farthest-side" | "farthest-corner"
                if size.is_none() =>
            {
                size = Some(word)
            }
            _ => return Err(INVALID),
        }
    }
    let axis = |token: &str, start: &str, end: &str| match token {
        "center" => Ok(0.5),
        v if v == start => Ok(0.),
        v if v == end => Ok(1.),
        other => {
            let fraction = number(other.strip_suffix('%').ok_or(INVALID)?)? / 100.;
            if !(0.0..=1.).contains(&fraction) {
                return Err(INVALID);
            }
            Ok(fraction)
        }
    };
    let (x, y) = match parts(position, ' ')?.as_slice() {
        [y @ ("top" | "bottom")] => ("center", *y),
        [x] => (*x, "center"),
        [y @ ("top" | "bottom"), x] => (*x, *y),
        [x, y] => (*x, *y),
        _ => return Err(INVALID),
    };
    let size = size.unwrap_or("farthest-corner");
    Ok(Axis::Radial {
        at: vec2(axis(x, "left", "right")?, axis(y, "top", "bottom")?),
        circle: circle.unwrap_or(false),
        closest: size.starts_with("closest"),
        corner: size.ends_with("corner"),
    })
}

fn gradient(s: &str, kind: &str) -> Checked<Fill> {
    let chunks = parts(s, ',')?;
    let repeat = kind == "repeating-linear-gradient";
    let head = chunks[0];
    let (axis, start) = if kind == "radial-gradient" {
        if matches!(
            head.split_whitespace().next(),
            Some(
                "circle"
                    | "ellipse"
                    | "at"
                    | "closest-side"
                    | "closest-corner"
                    | "farthest-side"
                    | "farthest-corner"
            )
        ) {
            (radial(head)?, 1)
        } else {
            (radial("")?, 0)
        }
    } else if let Some(sides) = head.strip_prefix("to ") {
        let mut side = Vec2::ZERO;
        for name in sides.split_whitespace() {
            match name {
                "left" if side.x == 0. => side.x = -1.,
                "right" if side.x == 0. => side.x = 1.,
                "top" if side.y == 0. => side.y = -1.,
                "bottom" if side.y == 0. => side.y = 1.,
                _ => return Err(INVALID),
            }
        }
        if side == Vec2::ZERO {
            return Err(INVALID);
        }
        (Axis::Side(side), 1)
    } else if ["deg", "turn", "rad"].iter().any(|u| head.ends_with(u)) {
        (Axis::Angle(angle(head)?.to_radians()), 1)
    } else {
        (Axis::Side(Vec2::Y), 0)
    };
    let values = &chunks[start..];
    if !(2..=24).contains(&values.len()) {
        return Err(INVALID);
    }
    let mut points = Vec::<(f32, Tint)>::new();
    let mut pending = 0;
    for (i, part) in values.iter().enumerate() {
        let words = parts(part, ' ')?;
        if !(1..=3).contains(&words.len()) {
            return Err(INVALID);
        }
        let tint = color(words[0])?;
        if words.len() == 1 && i > 0 && i + 1 < values.len() {
            pending += 1;
            points.push((0., tint));
            continue;
        }
        let implicit = [if i == 0 { "0" } else { "100%" }];
        if words.len() == 1 && repeat && i != 0 {
            return Err(INVALID);
        }
        let places = if words.len() == 1 {
            &implicit[..]
        } else {
            &words[1..]
        };
        for word in places {
            let t = if let Some(percent) = word.strip_suffix('%').filter(|_| !repeat) {
                number(percent)? / 100.
            } else {
                let value = px(word)?;
                if !repeat && value != 0. {
                    return Err(INVALID);
                }
                value
            };
            if t < 0. || !repeat && t > 1. {
                return Err(INVALID);
            }
            let start = points.len() - pending;
            let previous = points[..start].last().map_or(0., |p| p.0);
            let t = t.max(previous);
            for (i, point) in points[start..].iter_mut().enumerate() {
                point.0 = previous + (t - previous) * (i + 1) as f32 / (pending + 1) as f32;
            }
            pending = 0;
            points.push((t, tint));
        }
    }
    let period = if repeat {
        let n = points.last().ok_or(INVALID)?.0;
        if n < 1. {
            return Err(INVALID);
        }
        Some(n)
    } else {
        None
    };
    let first = points[0].1;
    if points.iter().all(|(_, t)| *t == first) {
        return Ok(Fill::Solid(first));
    }
    let stops = points
        .into_iter()
        .map(|(t, c)| {
            let Tint::Fixed(color) = c else {
                return Err(INVALID);
            };
            Ok((t / period.unwrap_or(1.), color))
        })
        .collect::<Checked<Vec<_>>>()?;
    Ok(Fill::Gradient(Ramp {
        axis,
        period,
        stops,
        texture: OnceLock::new(),
    }))
}
fn background(raw: &str) -> Checked<Arc<[Layer]>> {
    if raw == "none" {
        return Ok(Arc::from([]));
    }
    let layers = parts(raw, ',')?;
    if layers.len() > 8 {
        return Err(LIMITS);
    }
    layers
        .into_iter()
        .map(|s| {
            let words = parts(s, ' ')?;
            let first = words.first().ok_or(INVALID)?;
            let fill = if let Some((
                kind @ ("linear-gradient" | "repeating-linear-gradient" | "radial-gradient"),
                args,
            )) = first.strip_suffix(')').and_then(|s| s.split_once('('))
            {
                gradient(args, kind)?
            } else {
                Fill::Solid(color(first)?)
            };
            let clip = match &words[1..] {
                [] | ["border-box"] => Clip::Box,
                ["padding-box"] | ["content-box"] => Clip::Padding,
                ["top", "left", "/", "100%", height, "no-repeat"] => Clip::Top(thickness(height)?),
                ["bottom", "left", "/", "100%", height, "no-repeat"] => {
                    Clip::Bottom(thickness(height)?)
                }
                _ => return Err(INVALID),
            };
            Ok(Layer { fill, clip })
        })
        .collect()
}
fn shadows(raw: &str) -> Checked<Arc<[Shadow]>> {
    if raw == "none" {
        return Ok(Arc::from([]));
    }
    let shadows = parts(raw, ',')?;
    if shadows.len() > 8 {
        return Err(LIMITS);
    }
    shadows
        .into_iter()
        .map(|s| {
            let mut inner = false;
            let mut lengths = Vec::new();
            let mut tint = None;
            for word in parts(s, ' ')? {
                if word == "inset" && !inner {
                    inner = true;
                } else if let Ok(v) = px(word) {
                    lengths.push(v);
                } else if tint.is_none() {
                    tint = Some(color(word)?);
                } else {
                    return Err(INVALID);
                }
            }
            if !(2..=4).contains(&lengths.len()) {
                return Err(INVALID);
            }
            let blur = lengths.get(2).copied().unwrap_or(0.);
            if blur < 0. {
                return Err(INVALID);
            }
            Ok(Shadow {
                inner,
                displacement: vec2(lengths[0], lengths[1]),
                blur,
                spread: lengths.get(3).copied().unwrap_or(0.),
                color: tint.unwrap_or(Tint::Current),
            })
        })
        .collect()
}
fn variable(s: &str) -> bool {
    s.strip_prefix("--").is_some_and(|key| {
        !key.is_empty()
            && key.len() <= 64
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    })
}
fn sides<T: Copy>(value: &str, parse: impl Fn(&str) -> Checked<T>) -> Checked<[T; 4]> {
    match parts(value, ' ')?.as_slice() {
        [a] => Ok([parse(a)?; 4]),
        [a, b] => {
            let (a, b) = (parse(a)?, parse(b)?);
            Ok([a, b, a, b])
        }
        [a, b, c] => {
            let b = parse(b)?;
            Ok([parse(a)?, b, parse(c)?, b])
        }
        [a, b, c, d] => Ok([parse(a)?, parse(b)?, parse(c)?, parse(d)?]),
        _ => Err(INVALID),
    }
}

fn line_style(s: &str) -> Checked<Pattern> {
    match s {
        "solid" => Ok(Pattern::Solid),
        "none" | "hidden" => Ok(Pattern::Hidden),
        "dashed" => Ok(Pattern::Dashed),
        "dotted" => Ok(Pattern::Dotted),
        "double" => Ok(Pattern::Double),
        _ => Err(INVALID),
    }
}

fn line_width(s: &str) -> Checked<f32> {
    match s {
        "thin" => Ok(1.),
        "medium" => Ok(3.),
        "thick" => Ok(5.),
        _ => thickness(s),
    }
}

fn edge(s: &str, suffix: &str) -> Checked<Edge> {
    let mut edge = Edge::default();
    match suffix {
        "-width" => edge.width = Some(line_width(s)?),
        "-color" => edge.color = Some(color(s)?),
        "-style" => edge.pattern = Some(line_style(s)?),
        "" => {
            for value in parts(s, ' ')? {
                if let Ok(pattern) = line_style(value)
                    && edge.pattern.is_none()
                {
                    edge.pattern = Some(pattern);
                } else if let Ok(width) = line_width(value)
                    && edge.width.is_none()
                {
                    edge.width = Some(width);
                } else if edge.color.is_none() {
                    edge.color = Some(color(value)?);
                } else {
                    return Err(INVALID);
                }
            }
            edge.pattern.get_or_insert(Pattern::Hidden);
            edge.width.get_or_insert(3.);
            edge.color.get_or_insert(Tint::Current);
        }
        _ => return Err(INVALID),
    }
    Ok(edge)
}

fn image_border(s: &str) -> Checked<Arc<[Layer]>> {
    let values = parts(s, ' ')?;
    let source = match values.as_slice() {
        ["none"] => return Ok(Arc::from([])),
        [value] | [value, "1"] | [value, "1", "stretch"] => *value,
        _ => return Err(INVALID),
    };
    if !(source.starts_with("linear-gradient(")
        || source.starts_with("radial-gradient(")
        || source.starts_with("repeating-linear-gradient("))
    {
        return Err(INVALID);
    }
    background(source)
}

fn declarations(body: &str) -> Checked<Style> {
    let mut out = Style::default();
    let mut count = 0;
    for entry in body.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        count += 1;
        if count > 64 || entry.len() > 4096 {
            return Err(LIMITS);
        }
        let (key, value) = entry.split_once(':').ok_or(INVALID)?;
        let key = key.trim();
        let value = value.trim();
        if value.is_empty() || value.contains([':', '"', '\'', '{', '}']) {
            return Err(INVALID);
        }
        parts(value, ',')?;
        match key {
            "border-radius" => out.radius = Some(sides(value, thickness)?),
            "border-image" | "border-image-source" => out.border_image = Some(image_border(value)?),
            "border-image-slice" if value == "1" => {}
            "border-image-repeat" if value == "stretch" => {}
            "border-style" | "border-color" | "border-width" => {
                for (side, update) in out
                    .edges
                    .iter_mut()
                    .zip(sides(value, |v| edge(v, &key[6..]))?)
                {
                    side.merge(update);
                }
            }
            "outline-offset" => out.offset = Some(px(value)?),
            "color" => out.color = Some(color(value)?),
            "opacity" => {
                let opacity = number(value)?;
                if !(0.0..=1.).contains(&opacity) {
                    return Err(INVALID);
                }
                out.opacity = Some(opacity);
            }
            "box-shadow" => out.shadows = Some(shadows(value)?),
            "background-color" => out.backdrop = Some(color(value)?),
            "background" | "background-image" => {
                if key == "background" {
                    out.backdrop = Some(Tint::Fixed(Color32::TRANSPARENT));
                }
                out.layers = Some(background(value)?)
            }
            v if v.starts_with("outline") => out.outline.merge(edge(value, &v[7..])?),
            v if v.starts_with("border") => {
                let tail = &v[6..];
                if let Some((i, suffix)) = ["-top", "-right", "-bottom", "-left"]
                    .iter()
                    .enumerate()
                    .find_map(|(i, key)| tail.strip_prefix(key).map(|s| (i, s)))
                {
                    out.edges[i].merge(edge(value, suffix)?);
                } else {
                    let stroke = edge(value, tail)?;
                    if tail.is_empty() {
                        out.border_image = Some(Arc::from([]));
                    }
                    for item in &mut out.edges {
                        item.merge(stroke);
                    }
                }
            }
            _ => return Err(INVALID),
        }
    }
    if count == 0 {
        return Err(INVALID);
    }
    Ok(out)
}

fn strip(input: &str) -> Checked<String> {
    if input.len() > MAX_CSS
        || input.contains(['\\', '<'])
        || input
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(UNSAFE);
    }
    let mut clean = String::new();
    let mut rest = input;
    while let Some((start, tail)) = rest.split_once("/*") {
        clean.push_str(start);
        rest = tail.split_once("*/").ok_or(INVALID)?.1;
    }
    clean.push_str(rest);
    if !clean.is_ascii() || clean.contains(['@', '!']) || clean.contains("//") {
        return Err(UNSAFE);
    }
    Ok(clean)
}
pub(super) fn parse(source: &str, slug: &str) -> Checked<(Sheet, String)> {
    let clean = strip(source)?;
    Ok((cascade::parse(&clean, slug)?, clean))
}

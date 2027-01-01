//! Compile the small set of native card states when a stylesheet changes.
use super::*;

type Properties = HashMap<String, String>;

#[derive(Clone)]
struct Block<'a> {
    part: Part,
    flags: u8,
    priority: u8,
    entries: Arc<[(&'a str, &'a str)]>,
}

#[derive(Default)]
pub(in crate::border::custom) struct Sheet {
    mask: u8,
    styles: HashMap<(Part, u8), Style>,
}

impl Sheet {
    pub(in crate::border::custom) fn resolve(&self, part: Part, states: u8) -> Style {
        let flags = if part == Part::Button {
            states
        } else {
            states & (SELECTED | HOVER | ATTENTION)
        };
        self.styles
            .get(&(part, flags & self.mask))
            .cloned()
            .unwrap_or_default()
    }
}

fn entries(body: &str) -> Checked<Arc<[(&str, &str)]>> {
    let mut result = Vec::new();
    for text in body.split(';').map(str::trim).filter(|v| !v.is_empty()) {
        if result.len() >= 64 || text.len() > 4096 {
            return Err(LIMITS);
        }
        let (name, value) = text.split_once(':').ok_or(INVALID)?;
        let (name, value) = (name.trim(), value.trim());
        if value.is_empty()
            || value.contains([':', '"', '\'', '{', '}'])
            || name.starts_with("--") && !variable(name)
        {
            return Err(INVALID);
        }
        parts(value, ',')?;
        // Also validate unused fallback branches before sharing the source with another client.
        let lower = value.to_ascii_lowercase();
        for token in lower.split('(').take(lower.matches('(').count()) {
            let function = token
                .trim_end()
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .next()
                .unwrap_or_default();
            if !matches!(
                function,
                "" | "rgb"
                    | "rgba"
                    | "hsl"
                    | "hsla"
                    | "var"
                    | "calc"
                    | "linear-gradient"
                    | "radial-gradient"
                    | "repeating-linear-gradient"
            ) {
                return Err(UNSAFE);
            }
        }
        result.push((name, value));
    }
    if result.is_empty() {
        return Err(INVALID);
    }
    Ok(result.into())
}

fn parameters(input: &str) -> Checked<(&str, &str)> {
    let mut depth = 0;
    for (at, c) in input.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Ok((&input[..at], &input[at + 1..])),
            ')' => depth -= 1,
            _ => {}
        }
    }
    Err(INVALID)
}

fn expand(raw: &str, vars: &Properties, depth: u8, budget: &mut usize) -> Checked<String> {
    if depth > 12 {
        return Err(LIMITS);
    }
    *budget = budget.checked_sub(raw.len()).ok_or(LIMITS)?;
    let mut rest = raw;
    let mut output = String::new();
    while let Some((left, right)) = rest.split_once("var(") {
        output.push_str(left);
        let (args, next) = parameters(right)?;
        let (name, fallback) = args
            .split_once(',')
            .map_or((args, None), |(key, v)| (key, Some(v)));
        let name = name.trim();
        if !variable(name) {
            return Err(INVALID);
        }
        if let Some(value) = vars.get(name) {
            output.push_str(&expand(value, vars, depth + 1, budget)?);
        } else if name == "--terminal-background" {
            output.push_str("var(--terminal-background)");
        } else {
            output.push_str(&expand(
                fallback.ok_or(INVALID)?.trim(),
                vars,
                depth + 1,
                budget,
            )?);
        }
        rest = next;
    }
    output.push_str(rest);
    if output.len() > 4096 {
        return Err(LIMITS);
    }
    let lower = output.to_ascii_lowercase();
    let mut rest = lower.as_str();
    let mut value = String::new();
    while let Some((left, right)) = rest.split_once("calc(") {
        value.push_str(left);
        let (args, next) = parameters(right)?;
        value.push_str(&calc::compute(args)?);
        rest = next;
    }
    value.push_str(rest);
    Ok(value)
}

fn typed(value: &str) -> bool {
    color(value).is_ok()
        || px(value).is_ok()
        || number(value.trim_end_matches('%')).is_ok_and(|n| n.abs() <= 10000.)
        || background(value).is_ok()
        || edge(value, "").is_ok()
        || shadows(value).is_ok()
}

fn compile(
    rules: &[Block<'_>],
    part: Part,
    states: u8,
    parent: &Properties,
    cache: &mut HashMap<String, Style>,
) -> Checked<(Style, Properties)> {
    let relevant = rules
        .iter()
        .filter(|r| r.part == part && r.flags & states == r.flags);
    let mut scope = parent.clone();
    for block in relevant.clone() {
        for &(key, value) in block.entries.iter().filter(|(k, _)| k.starts_with("--")) {
            scope.insert(key.into(), value.into());
        }
    }
    let mut computed = Properties::new();
    let mut budget = MAX_CSS * 8;
    for (name, value) in &scope {
        let result = expand(value, &scope, 0, &mut budget)?;
        if !typed(&result) {
            return Err(INVALID);
        }
        computed.insert(name.clone(), result);
    }
    let mut style = Style::default();
    for block in relevant {
        let mut resolved = String::new();
        for &(key, raw) in block.entries.iter() {
            if key.starts_with("--") {
                continue;
            }
            let value = expand(raw, &computed, 0, &mut budget)?;
            resolved.push_str(&key.to_ascii_lowercase());
            resolved.push(':');
            resolved.push_str(&value);
            resolved.push(';');
        }
        if resolved.is_empty() {
            continue;
        }
        if let Some(rule) = cache.get(&resolved) {
            style.merge(rule)
        } else {
            let rule = declarations(&resolved)?;
            style.merge(&rule);
            cache.insert(resolved, rule);
        }
    }
    Ok((style, computed))
}

pub(super) fn parse(clean: &str, slug: &str) -> Checked<Sheet> {
    let mut output = Sheet::default();
    let mut rest = clean.trim();
    let mut rules = Vec::new();
    let mut count = 0;
    while !rest.is_empty() {
        let (selectors, tail) = rest.split_once('{').ok_or(INVALID)?;
        let (body, next) = tail.split_once('}').ok_or(INVALID)?;
        rest = next.trim_start();
        count += 1;
        if count > 256 || selectors.len() > 1024 {
            return Err(LIMITS);
        }
        let entries = entries(body)?;
        for selector in parts(selectors, ',')? {
            if rules.len() >= 512 {
                return Err(LIMITS);
            }
            let (part, flags, priority) = condition(selector, slug)?;
            output.mask |= flags;
            rules.push(Block {
                part,
                flags,
                priority,
                entries: entries.clone(),
            });
        }
    }
    if rules.is_empty() {
        return Err(INVALID);
    }
    rules.sort_by_key(|r| r.priority);
    let mut cache = HashMap::new();
    let mut resolve = |part, states, parent: &Properties| {
        let (style, props) = compile(&rules, part, states, parent, &mut cache)?;
        output.styles.insert((part, states), style);
        Ok::<_, &'static str>(props)
    };
    for states in 0..8_u8 {
        if states & !output.mask != 0 {
            continue;
        }
        let root = resolve(Part::Card, states, &Properties::new())?;
        let heading = resolve(Part::Header, states, &root)?;
        resolve(Part::Surface, states, &root)?;
        for button in [0, BUTTON_HOVER, BUTTON_FOCUS, BUTTON_FOCUS | BUTTON_HOVER] {
            if button & !output.mask == 0 {
                resolve(Part::Button, states | button, &heading)?;
            }
        }
    }
    Ok(output)
}

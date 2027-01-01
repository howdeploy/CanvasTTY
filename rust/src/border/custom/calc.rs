//! Length and scalar arithmetic for native paints. No viewport units or external data.
use super::*;
use cssparser::{ParseError, Parser, Token};

struct Amount(f32, &'static str);

fn value(p: &mut Parser<'_>) -> Checked<Amount> {
    match p.next().map_err(|_| INVALID)? {
        Token::Number { value, .. } => Ok(Amount(*value, "")),
        Token::Percentage { unit_value, .. } => Ok(Amount(*unit_value * 100., "%")),
        Token::Dimension { value, unit, .. } if unit.as_ref() == "px" => Ok(Amount(*value, "px")),
        Token::Function(name) if name.as_ref() != "calc" => Err(INVALID),
        Token::ParenthesisBlock | Token::Function(_) => p
            .parse_nested_block(|p| sum(p).map_err(ParseError::<&'static str>::custom))
            .map_err(|_| INVALID),
        _ => Err(INVALID),
    }
}

fn product(p: &mut Parser<'_>) -> Checked<Amount> {
    let mut left = value(p)?;
    loop {
        if p.try_parse(|p| p.expect_delim('*')).is_ok() {
            let right = value(p)?;
            if left.1.is_empty() {
                left.1 = right.1
            } else if !right.1.is_empty() {
                return Err(INVALID);
            }
            left.0 *= right.0;
        } else if p.try_parse(|p| p.expect_delim('/')).is_ok() {
            let right = value(p)?;
            if !right.1.is_empty() || right.0 == 0. {
                return Err(INVALID);
            }
            left.0 /= right.0;
        } else {
            return Ok(left);
        }
    }
}

fn sum(p: &mut Parser<'_>) -> Checked<Amount> {
    let mut left = product(p)?;
    while !p.is_exhausted() {
        let sign = match p.next().map_err(|_| INVALID)? {
            Token::Delim('+') => 1.,
            Token::Delim('-') => -1.,
            _ => return Err(INVALID),
        };
        let right = product(p)?;
        if left.1 != right.1 {
            return Err(INVALID);
        }
        left.0 += sign * right.0;
    }
    Ok(left)
}

pub(super) fn compute(raw: &str) -> Checked<String> {
    let result = sum(&mut Parser::new(raw))?;
    if !result.0.is_finite() || result.0.abs() > 10000. {
        return Err(LIMITS);
    }
    Ok(format!("{}{}", result.0, result.1))
}

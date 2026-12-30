//! Original photography notation with an explicit host-supplied decimal mark.
use crate::MISSING;

#[derive(Clone, Copy, Debug)]
pub enum Numeric<'a> {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Double(f64),
    Text(&'a str),
}
impl Numeric<'_> {
    fn double(self) -> Option<f64> {
        let value = match self {
            Self::Null => 0.,
            Self::Bool(value) => f64::from(u8::from(value)),
            Self::Int(value) => value as f64,
            Self::Uint(value) => value as f64,
            Self::Double(value) => value,
            Self::Text(value) if value.len() <= 1024 => {
                value.trim().replace(',', "").parse().ok()?
            }
            Self::Text(_) => return None,
        };
        value.is_finite().then_some(value)
    }
    fn uint(self) -> Option<u32> {
        match self {
            Self::Null => Some(0),
            Self::Bool(value) => Some(u32::from(value)),
            Self::Int(value) => value.try_into().ok(),
            Self::Uint(value) => value.try_into().ok(),
            Self::Text(value) if value.len() <= 1024 => value.trim().parse().ok(),
            Self::Text(_) => None,
            Self::Double(value) => {
                let value = value.round_ties_even();
                (value.is_finite() && value >= 0. && value <= f64::from(u32::MAX))
                    .then_some(value as u32)
            }
        }
    }
}
fn fixed(value: f64, places: usize, decimal: &str) -> String {
    // The original CLR custom patterns use fifteen significant decimal digits
    // before rounding the requested fractional places. Positive values only.
    let scientific = format!("{value:.14e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("finite scientific number");
    let point = exponent.parse::<i32>().expect("scientific exponent") + 1;
    let digits = mantissa.bytes().filter(|c| *c != b'.').collect::<Vec<_>>();
    let (mut whole, mut fraction) = if point <= 0 {
        let mut fraction = vec![b'0'; (-point) as usize];
        fraction.extend(digits);
        (vec![b'0'], fraction)
    } else if (point as usize) < digits.len() {
        (
            digits[..point as usize].to_vec(),
            digits[point as usize..].to_vec(),
        )
    } else {
        let mut whole = digits;
        whole.resize(point as usize, b'0');
        (whole, vec![])
    };
    fraction.resize(fraction.len().max(places + 1), b'0');
    let round = fraction[places] >= b'5';
    fraction.truncate(places);
    if round {
        let mut carry = true;
        for digit in fraction.iter_mut().rev().chain(whole.iter_mut().rev()) {
            if *digit == b'9' {
                *digit = b'0';
            } else {
                *digit += 1;
                carry = false;
                break;
            }
        }
        if carry {
            whole.insert(0, b'1');
        }
    }
    while fraction.last() == Some(&b'0') {
        fraction.pop();
    }
    let mut output = String::from_utf8(whole).expect("decimal digits");
    if !fraction.is_empty() {
        output.push_str(decimal);
        output.push_str(std::str::from_utf8(&fraction).expect("decimal digits"));
    }
    output
}
fn scalar(value: Numeric<'_>, prefix: &str, suffix: &str, decimal: &str) -> String {
    value.double().filter(|v| *v > 0.).map_or_else(
        || MISSING.into(),
        |v| format!("{prefix}{}{suffix}", fixed(v, 1, decimal)),
    )
}
fn integer(value: Numeric<'_>, prefix: &str, suffix: &str) -> String {
    value
        .uint()
        .filter(|v| *v > 0)
        .map_or_else(|| MISSING.into(), |v| format!("{prefix}{v}{suffix}"))
}
pub fn dpi(value: Numeric<'_>, decimal: &str) -> String {
    scalar(value, "", " DPI", decimal)
}
pub fn bit_depth(value: Numeric<'_>) -> String {
    integer(value, "", " bit")
}
pub fn iso(value: Numeric<'_>) -> String {
    integer(value, "ISO ", "")
}
pub fn focal_length(value: Numeric<'_>, decimal: &str) -> String {
    scalar(value, "", " mm", decimal)
}
pub fn aperture(value: Numeric<'_>, decimal: &str) -> String {
    scalar(value, "f/", "", decimal)
}
pub fn exposure_time(value: Numeric<'_>, decimal: &str) -> String {
    value.double().filter(|v| *v > 0.).map_or_else(
        || MISSING.into(),
        |seconds| {
            if seconds >= 1. {
                return format!("{} s", fixed(seconds, 3, decimal));
            }
            let reciprocal = (1. / seconds).round_ties_even();
            let denominator = if reciprocal.is_finite() && reciprocal < 9_223_372_036_854_775_808. {
                reciprocal as i64
            } else {
                i64::MIN
            };
            format!("1/{} s", denominator.max(1))
        },
    )
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod tests;

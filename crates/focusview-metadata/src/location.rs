//! Passive location math only. This module never reads files or enables GPS.
use serde::{Deserialize, Serialize};
const MAX_LABEL_UNITS: usize = 160;
const MAX_INPUT_BYTES: usize = 16 * 1024;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Location {
    latitude_microdegrees: i32,
    longitude_microdegrees: i32,
    label: String,
}
impl Location {
    pub fn from_decimal(latitude: f64, longitude: f64, label: &str) -> Option<Self> {
        if !latitude.is_finite()
            || !longitude.is_finite()
            || !(-90. ..=90.).contains(&latitude)
            || !(-180. ..=180.).contains(&longitude)
            || label.len() > MAX_INPUT_BYTES
        {
            return None;
        }
        Some(Self {
            latitude_microdegrees: (latitude * 1_000_000.).round() as i32,
            longitude_microdegrees: (longitude * 1_000_000.).round() as i32,
            label: sanitize(label),
        })
    }
    pub fn from_dms(
        latitude: [f64; 3],
        latitude_reference: &str,
        longitude: [f64; 3],
        longitude_reference: &str,
        label: &str,
    ) -> Option<Self> {
        Self::from_decimal(
            dms(latitude, latitude_reference, 90., 'N', 'S')?,
            dms(longitude, longitude_reference, 180., 'E', 'W')?,
            label,
        )
    }
    pub fn latitude(&self) -> f64 {
        f64::from(self.latitude_microdegrees) / 1_000_000.
    }
    pub fn longitude(&self) -> f64 {
        f64::from(self.longitude_microdegrees) / 1_000_000.
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    pub fn coordinate_text(&self) -> String {
        format!("{:.6}, {:.6}", self.latitude(), self.longitude())
    }
    pub fn display_text(&self) -> String {
        if self.label.trim().is_empty() {
            self.coordinate_text()
        } else {
            self.label.clone()
        }
    }
    pub fn valid(&self) -> bool {
        (-90_000_000..=90_000_000).contains(&self.latitude_microdegrees)
            && (-180_000_000..=180_000_000).contains(&self.longitude_microdegrees)
            && self.label.encode_utf16().count() <= MAX_LABEL_UNITS
            && !self
                .label
                .chars()
                .any(|c| c.is_control() || (c.is_whitespace() && c != ' '))
    }
}
fn dms(v: [f64; 3], reference: &str, max: f64, positive: char, negative: char) -> Option<f64> {
    if reference.len() > 32
        || v.iter().any(|v| !v.is_finite())
        || v[0] < 0.
        || v[0] > max
        || !(0. ..60.).contains(&v[1])
        || !(0. ..60.).contains(&v[2])
        || (v[0] == max && (v[1] != 0. || v[2] != 0.))
    {
        return None;
    }
    let reference = reference.trim();
    if reference.encode_utf16().count() != 1 {
        return None;
    }
    let mut uppercase = reference.chars().next()?.to_uppercase();
    let direction = uppercase.next()?;
    if uppercase.next().is_some() {
        return None;
    }
    let sign = if direction == positive {
        1.
    } else if direction == negative {
        -1.
    } else {
        return None;
    };
    Some(sign * (v[0] + v[1] / 60. + v[2] / 3600.))
}
fn whitespace(unit: u16) -> bool {
    matches!(unit,0x0009..=0x000d|0x0020|0x0085|0x00a0|0x1680|0x2000..=0x200a|0x2028|0x2029|0x202f|0x205f|0x3000)
}
fn sanitize(label: &str) -> String {
    let mut out = Vec::with_capacity(MAX_LABEL_UNITS);
    let mut pending = false;
    for unit in label.encode_utf16() {
        if whitespace(unit) {
            pending = !out.is_empty();
            continue;
        }
        if unit <= 0x001f || (0x007f..=0x009f).contains(&unit) {
            continue;
        }
        if pending && out.len() < MAX_LABEL_UNITS {
            out.push(0x20);
        }
        pending = false;
        if out.len() >= MAX_LABEL_UNITS {
            break;
        }
        out.push(unit);
    }
    // Match the original's UTF-8 serialization at a truncated surrogate boundary.
    String::from_utf16_lossy(&out)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn text(s: &str) -> String {
        String::from_utf8(
            (0..s.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
                .collect(),
        )
        .unwrap()
    }
    fn number(s: &str) -> f64 {
        f64::from_bits(u64::from_str_radix(s, 16).unwrap())
    }
    #[test]
    fn original_csharp_decimal_dms_labels_and_coordinates_are_exact() {
        let mut count = 0;
        for line in include_str!("location-golden.tsv")
            .lines()
            .filter(|l| !l.starts_with('#'))
        {
            let p: Vec<_> = line.split('\t').collect();
            let (result, expected, label) = if p[0] == "D" {
                assert_eq!(p.len(), 7);
                (
                    Location::from_decimal(number(p[1]), number(p[2]), &text(p[3])),
                    p[4],
                    p[5],
                )
            } else {
                assert_eq!(p.len(), 13);
                (
                    Location::from_dms(
                        [number(p[1]), number(p[2]), number(p[3])],
                        &text(p[4]),
                        [number(p[5]), number(p[6]), number(p[7])],
                        &text(p[8]),
                        &text(p[9]),
                    ),
                    p[10],
                    p[11],
                )
            };
            if expected == "-" {
                assert!(result.is_none(), "{line}");
            } else {
                let result = result.unwrap();
                assert!(result.valid());
                assert_eq!(result.coordinate_text(), expected, "{line}");
                assert_eq!(result.label(), text(label), "{line}");
            }
            count += 1;
        }
        assert_eq!(count, 140);
    }
    #[test]
    fn typed_locations_keep_integer_bounds_and_explicit_input_budgets() {
        assert!(Location::from_decimal(0., 0., &"x".repeat(MAX_INPUT_BYTES + 1)).is_none());
        assert!(Location::from_dms([0., 0., 0.], &"N".repeat(33), [0., 0., 0.], "E", "").is_none());
        let loc = Location::from_decimal(-0., -0., " \t ").unwrap();
        assert_eq!(loc.display_text(), "0.000000, 0.000000");
        assert!(
            !Location {
                latitude_microdegrees: 90_000_001,
                longitude_microdegrees: 0,
                label: String::new()
            }
            .valid()
        );
        assert!(
            !Location {
                latitude_microdegrees: 0,
                longitude_microdegrees: 0,
                label: "bad\nlabel".into()
            }
            .valid()
        );
    }
}

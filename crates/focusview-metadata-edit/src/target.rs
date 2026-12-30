//! Original focus-captured pane/path/property identity, including native UTF-16.
use focusview_ordering::ordinal_key_utf16;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    pane: u8,
    path: Vec<u16>,
    property: String,
}
fn blank(value: &[u16]) -> bool {
    char::decode_utf16(value.iter().copied()).all(|c| c.is_ok_and(char::is_whitespace))
}
fn same(left: Option<&[u16]>, right: Option<&[u16]>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) if a.len() <= 32767 && b.len() <= 32767 && !blank(a) && !blank(b) => {
            ordinal_key_utf16(a) == ordinal_key_utf16(b)
        }
        _ => false,
    }
}
impl Target {
    pub fn capture(
        active: u8,
        telemetry: u8,
        path: Option<&[u16]>,
        displayed: Option<&[u16]>,
        property: Option<&str>,
    ) -> Option<Self> {
        if active != telemetry || !same(path, displayed) {
            return None;
        }
        let property = property?.trim();
        if property.is_empty() || property.encode_utf16().take(129).count() > 128 {
            return None;
        }
        Some(Self {
            pane: telemetry,
            path: path?.to_vec(),
            property: property.into(),
        })
    }
    pub fn is_current(
        &self,
        active: u8,
        telemetry: u8,
        path: Option<&[u16]>,
        displayed: Option<&[u16]>,
    ) -> bool {
        self.pane == active
            && self.pane == telemetry
            && same(Some(&self.path), path)
            && same(Some(&self.path), displayed)
    }
    pub fn pane(&self) -> u8 {
        self.pane
    }
    pub fn path(&self) -> &[u16] {
        &self.path
    }
    pub fn property(&self) -> &str {
        &self.property
    }
}

#[cfg(test)]
#[path = "target_tests.rs"]
mod tests;

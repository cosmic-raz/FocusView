//! Bounded primary-item AVIF property mapping. Unrelated thumbnail/alpha
//! properties must never determine the primary image's color or orientation.
use image::{DynamicImage, ImageBuffer, Rgba};
mod exif;

const MAX_BOXES: usize = 1024;
const MAX_ICC: usize = 4 * 1024 * 1024;
type Pixels16 = ImageBuffer<Rgba<u16>, Vec<u16>>;

#[derive(Clone, Copy)]
struct BoxView<'a> {
    kind: [u8; 4],
    data: &'a [u8],
}

fn boxes(mut data: &[u8]) -> Result<Vec<BoxView<'_>>, String> {
    let mut result = Vec::new();
    while !data.is_empty() {
        if data.len() < 8 || result.len() >= MAX_BOXES {
            return Err("AVIF box table is truncated or exceeds 1024 entries".into());
        }
        let mut size = u64::from(u32::from_be_bytes(data[..4].try_into().unwrap()));
        let mut header = 8;
        if size == 1 {
            if data.len() < 16 {
                return Err("Truncated AVIF wide box".into());
            }
            size = u64::from_be_bytes(data[8..16].try_into().unwrap());
            header = 16;
        }
        if size == 0 {
            size = data.len() as u64;
        }
        let size = usize::try_from(size).map_err(|_| "AVIF box size overflow")?;
        if size < header || size > data.len() {
            return Err("AVIF box extends beyond its parent".into());
        }
        result.push(BoxView {
            kind: data[4..8].try_into().unwrap(),
            data: &data[header..size],
        });
        data = &data[size..];
    }
    Ok(result)
}

fn unique<'a>(items: &[BoxView<'a>], kind: &[u8; 4]) -> Result<&'a [u8], String> {
    let mut found = items.iter().filter(|b| &b.kind == kind);
    let first = found
        .next()
        .ok_or("AVIF required item/property table is missing")?;
    if found.next().is_some() {
        return Err("Duplicate AVIF item/property table".into());
    }
    Ok(first.data)
}

fn take<'a>(data: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
    if data.len() < n {
        return Err("Truncated AVIF property association".into());
    }
    let (value, rest) = data.split_at(n);
    *data = rest;
    Ok(value)
}
fn uint(data: &mut &[u8], n: usize) -> Result<u32, String> {
    Ok(take(data, n)?
        .iter()
        .fold(0, |v, b| (v << 8) | u32::from(*b)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Transform {
    Crop([u32; 8]),
    Rotate(u8),
    Mirror(u8),
}

#[derive(Default, Debug)]
pub struct Metadata {
    pub color: Option<[u16; 3]>,
    pub full_range: Option<bool>,
    pub icc: Option<Vec<u8>>,
    pub dimensions: Option<[u32; 2]>,
    transforms: Vec<Transform>,
}

pub fn inspect(bytes: &[u8]) -> Result<Metadata, String> {
    let top = boxes(bytes)?;
    if top
        .iter()
        .any(|b| &b.kind == b"ftyp" && b.data.len() > 4096)
    {
        return Err("AVIF brand table exceeds 4096 bytes".into());
    }
    let meta = unique(&top, b"meta")?;
    if meta.get(..4) != Some(&[0, 0, 0, 0]) {
        return Err("Unsupported AVIF meta version/flags".into());
    }
    let meta = boxes(&meta[4..])?;
    let locations = unique(&meta, b"iloc")?;
    if locations.len() > 1024 * 1024 {
        return Err("AVIF location table exceeds 1 MiB".into());
    }
    // Preserve the shared 256-item / 4096-extent / 128-MiB collected-data
    // admission before avif-parse can concatenate repeated item extents.
    crate::heif::validate_locations(locations, bytes.len() as u64)?;
    let mut primary = unique(&meta, b"pitm")?;
    let version = uint(&mut primary, 1)?;
    if uint(&mut primary, 3)? != 0 || version > 1 {
        return Err("Unsupported AVIF primary-item header".into());
    }
    let primary_id = uint(&mut primary, if version == 0 { 2 } else { 4 })?;
    if !primary.is_empty() {
        return Err("Invalid AVIF primary-item length".into());
    }
    let iprp = boxes(unique(&meta, b"iprp")?)?;
    let properties = boxes(unique(&iprp, b"ipco")?)?;
    let mut associations = Vec::new();
    let mut seen_items = std::collections::HashSet::new();
    for table in iprp.iter().filter(|b| &b.kind == b"ipma") {
        let mut data = table.data;
        let version = uint(&mut data, 1)?;
        let flags = uint(&mut data, 3)?;
        let count = uint(&mut data, 4)?;
        if version > 1 || flags > 1 || count > 256 {
            return Err("Unsupported or oversized AVIF association table".into());
        }
        for _ in 0..count {
            let item = uint(&mut data, if version == 0 { 2 } else { 4 })?;
            if !seen_items.insert(item) {
                return Err("Duplicate AVIF item association entry".into());
            }
            let count = uint(&mut data, 1)?;
            for _ in 0..count {
                let value = uint(&mut data, if flags == 0 { 1 } else { 2 })?;
                let mask = if flags == 0 { 0x7f } else { 0x7fff };
                let index = value & mask;
                if index as usize > properties.len() {
                    return Err("AVIF property association index is outside ipco".into());
                }
                if item == primary_id && index != 0 {
                    associations.push((index as usize - 1, value & !mask != 0));
                }
            }
        }
        if !data.is_empty() {
            return Err("Trailing AVIF association bytes".into());
        }
    }
    if associations.is_empty() {
        return Err("AVIF primary item has no mapped properties".into());
    }
    let mut result = Metadata::default();
    let mut seen = std::collections::HashSet::new();
    let mut transform_order = 0;
    for (index, essential) in associations {
        if !seen.insert(index) {
            return Err("Repeated AVIF primary property".into());
        }
        let property = properties[index];
        let data = property.data;
        match &property.kind {
            b"colr" => {
                if data.len() < 4 {
                    return Err("Truncated AVIF color property".into());
                }
                match &data[..4] {
                    b"nclx" => {
                        if data.len() != 11 || result.color.is_some() || data[10] & 0x7f != 0 {
                            return Err("Invalid or duplicate AVIF nclx property".into());
                        }
                        result.color = Some(
                            [0, 1, 2]
                                .map(|i| u16::from_be_bytes([data[4 + i * 2], data[5 + i * 2]])),
                        );
                        result.full_range = Some(data[10] & 0x80 != 0);
                    }
                    b"prof" | b"rICC" => {
                        if data.len() - 4 > MAX_ICC || result.icc.is_some() {
                            return Err("AVIF ICC profile exceeds 4 MiB or is duplicated".into());
                        }
                        result.icc = Some(data[4..].to_vec());
                    }
                    _ => return Err("Unsupported AVIF color-property type".into()),
                }
            }
            b"ispe" => {
                if data.len() != 12 || data[..4] != [0; 4] || result.dimensions.is_some() {
                    return Err("Invalid or duplicate AVIF spatial extent".into());
                }
                result.dimensions = Some([
                    u32::from_be_bytes(data[4..8].try_into().unwrap()),
                    u32::from_be_bytes(data[8..12].try_into().unwrap()),
                ]);
            }
            b"clap" | b"irot" | b"imir" => {
                let order = match &property.kind {
                    b"clap" => 1,
                    b"irot" => 2,
                    _ => 3,
                };
                if order <= transform_order {
                    return Err(
                        "AVIF transforms must occur once in crop/rotate/mirror order".into(),
                    );
                }
                transform_order = order;
                let transform = match &property.kind {
                    b"clap" if data.len() == 32 => Transform::Crop(std::array::from_fn(|i| {
                        u32::from_be_bytes(data[i * 4..i * 4 + 4].try_into().unwrap())
                    })),
                    b"irot" if data.len() == 1 && data[0] < 4 => Transform::Rotate(data[0]),
                    b"imir" if data.len() == 1 && data[0] < 2 => Transform::Mirror(data[0]),
                    _ => return Err("Invalid AVIF transformation property".into()),
                };
                result.transforms.push(transform);
            }
            b"pasp" => {
                if data.len() != 8 || data[..4] != data[4..] || data[..4] == [0; 4] {
                    return Err("AVIF pixel aspect must be 1:1".into());
                }
            }
            b"av1C" | b"pixi" | b"clli" | b"mdcv" => {}
            _ if essential => {
                return Err(format!(
                    "Unsupported essential AVIF property {:?}",
                    property.kind
                ));
            }
            _ => {}
        }
    }
    // HEIF item transforms remain authoritative. Without one, verify that
    // primary-associated EXIF has no pixel transform before admitting it.
    let mut exif_items = std::collections::HashSet::new();
    for table in meta.iter().filter(|b| &b.kind == b"iinf") {
        let mut data = table.data;
        let version = uint(&mut data, 1)?;
        if uint(&mut data, 3)? != 0 || version > 1 {
            return Err("Unsupported AVIF item-info header".into());
        }
        let count = uint(&mut data, if version == 0 { 2 } else { 4 })?;
        let items = boxes(data)?;
        if count > 256 || count as usize != items.len() {
            return Err("AVIF item-info count mismatch".into());
        }
        for item in items {
            if &item.kind != b"infe" {
                return Err("Invalid AVIF item-info entry".into());
            }
            let mut data = item.data;
            let version = uint(&mut data, 1)?;
            uint(&mut data, 3)?;
            if ![2, 3].contains(&version) {
                return Err("Unsupported AVIF item-info entry version".into());
            }
            let item_id = uint(&mut data, if version == 2 { 2 } else { 4 })?;
            uint(&mut data, 2)?;
            let kind = take(&mut data, 4)?;
            if kind == b"Exif"
                && !result
                    .transforms
                    .iter()
                    .any(|t| matches!(t, Transform::Rotate(_) | Transform::Mirror(_)))
            {
                if !exif_items.insert(item_id) {
                    return Err("Duplicate AVIF EXIF item".into());
                }
                exif::verify_no_transform(bytes, &meta, item_id, primary_id)?;
            }
        }
    }
    Ok(result)
}

fn crop_rect(values: [u32; 8], width: u32, height: u32) -> Result<[u32; 4], String> {
    let mut dimensions = [0; 2];
    for i in 0..2 {
        let (n, d) = (values[i * 2], values[i * 2 + 1]);
        if d == 0 || n == 0 || n % d != 0 {
            return Err("AVIF fractional/empty crop extent is unsupported".into());
        }
        dimensions[i] = n / d;
    }
    let mut origin = [0; 2];
    for (i, source) in [width, height].into_iter().enumerate() {
        let denominator = i128::from(values[5 + i * 2]);
        if dimensions[i] > source || denominator == 0 {
            return Err("AVIF crop is outside the source".into());
        }
        let offset = i128::from(values[4 + i * 2] as i32);
        let n = i128::from(source - dimensions[i]) * denominator + 2 * offset;
        let d = 2 * denominator;
        if n < 0 || n % d != 0 || n / d + i128::from(dimensions[i]) > i128::from(source) {
            return Err("AVIF crop origin is fractional or outside source".into());
        }
        origin[i] = (n / d) as u32;
    }
    Ok([origin[0], origin[1], dimensions[0], dimensions[1]])
}

impl Metadata {
    pub fn orient(
        &self,
        pixels: Pixels16,
        mut cancel: impl FnMut() -> bool,
    ) -> Result<Option<Pixels16>, String> {
        let mut image = DynamicImage::ImageRgba16(pixels);
        for transform in &self.transforms {
            if cancel() {
                return Ok(None);
            }
            image = match *transform {
                Transform::Crop(values) => {
                    let [x, y, w, h] = crop_rect(values, image.width(), image.height())?;
                    image.crop_imm(x, y, w, h)
                }
                Transform::Rotate(0) => image,
                Transform::Rotate(1) => image.rotate270(), // HEIF angles are anti-clockwise.
                Transform::Rotate(2) => image.rotate180(),
                Transform::Rotate(3) => image.rotate90(),
                Transform::Mirror(0) => image.flipv(), // ISO 23008-12:2022, libavif 1.2.
                Transform::Mirror(1) => image.fliph(),
                _ => return Err("Invalid AVIF transformation".into()),
            };
        }
        Ok((!cancel()).then(|| image.into_rgba16()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn atom(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [
            ((data.len() + 8) as u32).to_be_bytes().as_slice(),
            kind,
            data,
        ]
        .concat()
    }
    fn container(properties: Vec<Vec<u8>>, entries: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut associations = vec![0; 4];
        associations.extend((entries.len() as u32).to_be_bytes());
        for (id, indices) in entries {
            associations.extend(id.to_be_bytes());
            associations.push(indices.len() as u8);
            associations.extend(indices);
        }
        let iprp = [
            atom(b"ipco", &properties.concat()),
            atom(b"ipma", &associations),
        ]
        .concat();
        atom(
            b"meta",
            &[
                vec![0; 4],
                atom(b"pitm", &[0, 0, 0, 0, 0, 1]),
                atom(b"iloc", &[0; 8]),
                atom(b"iprp", &iprp),
            ]
            .concat(),
        )
    }
    #[test]
    fn primary_mapping_excludes_other_item_color_and_orientation() {
        let bytes = container(
            vec![
                atom(
                    b"colr",
                    &[b"nclx".as_slice(), &[0, 1, 0, 13, 0, 6, 128]].concat(),
                ),
                atom(b"irot", &[3]),
                atom(
                    b"colr",
                    &[b"nclx".as_slice(), &[0, 9, 0, 16, 0, 9, 128]].concat(),
                ),
            ],
            &[(1, vec![1, 2]), (2, vec![3])],
        );
        let metadata = inspect(&bytes).unwrap();
        assert_eq!(metadata.color, Some([1, 13, 6]));
        assert_eq!(metadata.transforms, vec![Transform::Rotate(3)]);
        for end in 0..bytes.len() {
            assert!(inspect(&bytes[..end]).is_err());
        }
    }
    #[test]
    fn malformed_associations_reserved_transforms_and_unknown_essential_fail() {
        for (property, index) in [
            (atom(b"irot", &[4]), 1),
            (atom(b"imir", &[2]), 1),
            (atom(b"test", &[]), 129),
            (atom(b"irot", &[1]), 2),
        ] {
            assert!(inspect(&container(vec![property], &[(1, vec![index])])).is_err());
        }
        assert!(
            inspect(&container(
                vec![atom(b"irot", &[1]), atom(b"imir", &[0])],
                &[(1, vec![2, 1])]
            ))
            .is_err()
        );
        assert!(inspect(&container(vec![atom(b"irot", &[1])], &[(1, vec![1, 1])])).is_err());
    }
    #[test]
    fn exif_without_primary_orientation_and_malformed_box_tables_fail_closed() {
        let entry = atom(
            b"infe",
            &[2, 0, 0, 0, 0, 2, 0, 0, b'E', b'x', b'i', b'f', 0],
        );
        let iinf = atom(b"iinf", &[&[0, 0, 0, 0, 0, 1][..], &entry].concat());
        for (property, accepted) in [(atom(b"av1C", &[]), false), (atom(b"irot", &[3]), true)] {
            let bytes = container(vec![property], &[(1, vec![1])]);
            let bytes = atom(b"meta", &[&bytes[8..], &iinf].concat());
            assert_eq!(inspect(&bytes).is_ok(), accepted);
        }
        for bytes in [
            [1u32.to_be_bytes().as_slice(), b"meta", &15u64.to_be_bytes()].concat(),
            [
                1u32.to_be_bytes().as_slice(),
                b"meta",
                &u64::MAX.to_be_bytes(),
            ]
            .concat(),
            atom(b"meta", &[1, 0, 0, 0]),
            atom(b"meta", &[]),
            atom(b"ftyp", &[0; 4097]),
            vec![0; 1024 * 8 + 1],
        ] {
            assert!(inspect(&bytes).is_err());
        }
    }

    #[test]
    fn extent_allocation_budget_is_applied_before_container_assembly() {
        // One item with three repeated 64-MiB extents in a tiny file. The
        // decoder must reject its requested collected allocation, not attempt it.
        let mut locations = vec![0, 0, 0, 0, 0x44, 0, 0, 1, 0, 1, 0, 0, 0, 3];
        for _ in 0..3 {
            locations.extend(0u32.to_be_bytes());
            locations.extend((64u32 * 1024 * 1024).to_be_bytes());
        }
        let bytes = container(vec![atom(b"irot", &[0])], &[(1, vec![1])]);
        let old_meta = boxes(&bytes[12..]).unwrap();
        let fields: Vec<_> = old_meta
            .iter()
            .filter(|b| &b.kind != b"iloc")
            .map(|b| atom(&b.kind, b.data))
            .collect();
        let bytes = atom(
            b"meta",
            &[vec![0; 4], fields.concat(), atom(b"iloc", &locations)].concat(),
        );
        let error = inspect(&bytes).unwrap_err();
        assert!(error.contains("128 MiB"), "{error}");
    }
    #[test]
    fn crop_rotation_and_both_mirror_axes_match_asymmetric_grid() {
        let image = ImageBuffer::from_fn(4, 2, |x, y| {
            Rgba([((y * 4 + x + 1) * 257) as u16, 0, 0, 65535])
        });
        let metadata = Metadata {
            transforms: vec![
                Transform::Crop([2, 1, 2, 1, 0, 1, 0, 1]),
                Transform::Rotate(1),
                Transform::Mirror(0),
            ],
            ..Default::default()
        };
        let output = metadata.orient(image.clone(), || false).unwrap().unwrap();
        assert_eq!(output.dimensions(), (2, 2));
        assert_eq!(
            output.pixels().map(|p| p[0] / 257).collect::<Vec<_>>(),
            vec![2, 6, 3, 7]
        );
        let metadata = Metadata {
            transforms: vec![Transform::Mirror(1)],
            ..Default::default()
        };
        let output = metadata.orient(image, || false).unwrap().unwrap();
        assert_eq!(
            output.pixels().map(|p| p[0] / 257).collect::<Vec<_>>(),
            vec![4, 3, 2, 1, 8, 7, 6, 5]
        );
        assert!(crop_rect([1, 1, 2, 1, 0, 1, 0, 1], 4, 2).is_err());
        assert!(crop_rect([2, 0, 2, 1, 0, 1, 0, 1], 4, 2).is_err());
    }
}

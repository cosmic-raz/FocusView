use crate::Result;
pub const MAX_DIMENSION: u32 = 32_768;
pub const MAX_OUTPUT_PIXELS: u64 = 67_108_864;
pub const MAX_TILES: usize = 4096;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Scale {
    Enhance = 1,
    Two = 2,
    Four = 4,
    Eight = 8,
}
impl TryFrom<u8> for Scale {
    type Error = String;
    fn try_from(value: u8) -> Result<Self> {
        match value {
            1 => Ok(Self::Enhance),
            2 => Ok(Self::Two),
            4 => Ok(Self::Four),
            8 => Ok(Self::Eight),
            _ => Err("Choose Enhance 1x, 2x, 4x or 8x.".into()),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub source: [u32; 2],
    pub target: [u32; 2],
    pub scale: Scale,
    pub passes: u32,
}
impl Plan {
    pub fn new(source: [u32; 2], scale: Scale) -> Result<Self> {
        if source.contains(&0) {
            return Err("Super-resolution needs positive source dimensions.".into());
        }
        let factor = u32::from(scale as u8);
        let target = [
            source[0]
                .checked_mul(factor)
                .ok_or("Output width overflow")?,
            source[1]
                .checked_mul(factor)
                .ok_or("Output height overflow")?,
        ];
        if target.iter().any(|&x| x > MAX_DIMENSION)
            || u64::from(target[0]) * u64::from(target[1]) > MAX_OUTPUT_PIXELS
        {
            return Err("Output exceeds 32,768 per side or 67,108,864 pixels.".into());
        }
        Ok(Self {
            source,
            target,
            scale,
            passes: match scale {
                Scale::Enhance | Scale::Two => 1,
                Scale::Four => 2,
                Scale::Eight => 3,
            },
        })
    }
    pub fn total_tiles(self, tile_size: u32) -> Result<usize> {
        let mut size = self.source;
        let mut count = 0usize;
        for _ in 0..self.passes {
            count = count
                .checked_add(tile_count(size, tile_size)?)
                .ok_or("Tile count overflow")?;
            size = [
                size[0].checked_mul(2).ok_or("Pass width overflow")?,
                size[1].checked_mul(2).ok_or("Pass height overflow")?,
            ];
        }
        Ok(count)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    core: [u32; 4],
    context: [u32; 4],
}
impl Tile {
    pub fn core(self) -> [u32; 4] {
        self.core
    }
    pub fn context(self) -> [u32; 4] {
        self.context
    }
    pub fn output(self) -> [u32; 4] {
        self.core.map(|x| x * 2)
    }
    pub fn crop(self) -> [u32; 2] {
        [
            (self.core[0] - self.context[0]) * 2,
            (self.core[1] - self.context[1]) * 2,
        ]
    }
}
pub fn tile_count(size: [u32; 2], tile_size: u32) -> Result<usize> {
    if size.contains(&0) || size.iter().any(|&x| x > MAX_DIMENSION) || tile_size == 0 {
        return Err("Invalid or oversized tile dimensions.".into());
    }
    let count = u64::from((size[0] - 1) / tile_size + 1) * u64::from((size[1] - 1) / tile_size + 1);
    if count > MAX_TILES as u64 {
        return Err("Tile plan exceeds the 4,096-tile budget.".into());
    }
    Ok(count as usize)
}
pub fn tiles(size: [u32; 2], tile_size: u32, padding: u32) -> Result<Vec<Tile>> {
    let count = tile_count(size, tile_size)?;
    let [width, height] = size;
    let mut result = Vec::new();
    result
        .try_reserve_exact(count)
        .map_err(|_| "Cannot reserve the bounded tile plan")?;
    for y in (0..height).step_by(tile_size as usize) {
        for x in (0..width).step_by(tile_size as usize) {
            let w = tile_size.min(width - x);
            let h = tile_size.min(height - y);
            let cx = x.saturating_sub(padding);
            let cy = y.saturating_sub(padding);
            let right =
                (u64::from(x) + u64::from(w) + u64::from(padding)).min(u64::from(width)) as u32;
            let bottom =
                (u64::from(y) + u64::from(h) + u64::from(padding)).min(u64::from(height)) as u32;
            result.push(Tile {
                core: [x, y, w, h],
                context: [cx, cy, right - cx, bottom - cy],
            });
        }
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    #[test]
    fn original_csharp_84_plans_and_5237_canonical_rows() {
        let dimensions = [
            [1, 1],
            [2, 2],
            [127, 129],
            [128, 128],
            [129, 257],
            [273, 145],
            [4096, 4096],
            [8192, 8192],
            [32768, 1],
            [32768, 2048],
            [32769, 1],
            [i32::MAX as u32, 1],
            [0, 1],
            [1, 0],
        ];
        let mut facts = String::new();
        for [w, h] in dimensions {
            for scale in [1, 2, 4, 8, 0, 3] {
                write!(&mut facts, "P,{w},{h},{scale}").unwrap();
                match Scale::try_from(scale).and_then(|s| Plan::new([w, h], s)) {
                    Ok(p) => writeln!(&mut facts, ",{},{},{}", p.target[0], p.target[1], p.passes)
                        .unwrap(),
                    Err(_) => writeln!(&mut facts, ",ERR").unwrap(),
                }
            }
        }
        for (w, h, t, p) in [
            (1, 1, 128, 16),
            (2, 2, 128, 16),
            (129, 257, 128, 16),
            (273, 145, 128, 16),
            (17, 31, 8, 3),
            (4096, 4096, 128, 16),
            (32768, 2048, 128, 16),
        ] {
            writeln!(
                &mut facts,
                "C,{w},{h},{t},{p},{}",
                tile_count([w, h], t).unwrap()
            )
            .unwrap();
            for tile in tiles([w, h], t, p).unwrap() {
                let [x, y, cw, ch] = tile.core();
                let [cx, cy, ww, hh] = tile.context();
                let [ox, oy, ow, oh] = tile.output();
                let [cropx, cropy] = tile.crop();
                writeln!(
                    &mut facts,
                    "T,{x},{y},{cw},{ch},{cx},{cy},{ww},{hh},{ox},{oy},{ow},{oh},{cropx},{cropy}"
                )
                .unwrap();
            }
        }
        assert_eq!(facts.lines().count(), 5237);
        assert_eq!(
            format!("{:x}", Sha256::digest(facts.as_bytes())),
            "515e00bbeabb322209d9edb6aaf3ffc3b2f7f79f0d8568873b9ea94ec9c6f176"
        );
    }
    #[test]
    fn hostile_geometry_is_bounded_and_edge_contexts_cannot_overflow() {
        assert!(tiles([32768, 32768], 1, 0).is_err());
        assert!(tiles([u32::MAX, 1], 128, 16).is_err());
        assert!(tiles([1, 1], 0, 0).is_err());
        assert!(Plan::new([u32::MAX, 1], Scale::Eight).is_err());
        let all = tiles([129, 257], 128, u32::MAX).unwrap();
        assert!(all.iter().all(|t| t.context() == [0, 0, 129, 257]));
        let area: u64 = all
            .iter()
            .map(|t| u64::from(t.core()[2]) * u64::from(t.core()[3]))
            .sum();
        assert_eq!(area, 129 * 257);
        assert_eq!(
            Plan::new([4096, 4096], Scale::Two)
                .unwrap()
                .total_tiles(128)
                .unwrap(),
            1024
        );
    }
}

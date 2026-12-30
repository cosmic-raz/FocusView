use crate::{Result, text};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
};
pub const CONTEXT: usize = 77;
pub const MAX_QUERY_BYTES: usize = 4096;
const CACHE_BYTES: usize = 256 * 1024;
pub struct Tokenizer {
    vocabulary: HashMap<String, i64>,
    ranks: HashMap<String, HashMap<String, u32>>,
    encoder: [char; 256],
    cache: HashMap<String, Vec<i64>>,
    cache_bytes: usize,
}
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Tokenization cancelled.".into())
    } else {
        Ok(())
    }
}
impl Tokenizer {
    pub fn from_bytes(vocabulary: &[u8], merges: &[u8]) -> Result<Self> {
        if vocabulary.len() > 2 * 1024 * 1024 || merges.len() > 1024 * 1024 {
            return Err("Tokenizer tables exceed their byte budget.".into());
        }
        let vocabulary: HashMap<String, i64> =
            serde_json::from_slice(vocabulary).map_err(|e| e.to_string())?;
        if vocabulary.is_empty()
            || vocabulary.len() > 65536
            || vocabulary
                .iter()
                .any(|(key, &id)| key.len() > 512 || !(0..=49407).contains(&id))
        {
            return Err("Invalid CLIP vocabulary/table budget.".into());
        }
        let merges = std::str::from_utf8(merges).map_err(|e| e.to_string())?;
        let lines: Vec<_> = merges.lines().collect();
        if lines.len() < 2
            || lines.len() > 65536
            || !lines[0]
                .get(..8)
                .is_some_and(|h| h.eq_ignore_ascii_case("#version"))
        {
            return Err("Invalid CLIP merge header/table budget.".into());
        }
        let mut ranks: HashMap<String, HashMap<String, u32>> = HashMap::new();
        for (index, line) in lines.into_iter().enumerate().skip(1) {
            if line.trim().is_empty() {
                continue;
            }
            let parts: Vec<_> = line.split(' ').filter(|p| !p.is_empty()).collect();
            if parts.len() != 2 || parts.iter().any(|p| p.len() > 512) {
                return Err(format!("Invalid CLIP merge row {}.", index + 1));
            }
            ranks
                .entry(parts[0].into())
                .or_default()
                .entry(parts[1].into())
                .or_insert((index - 1) as u32);
        }
        let mut encoder = ['\0'; 256];
        let mut extra = 256u32;
        for byte in 0u8..=255 {
            encoder[usize::from(byte)] = if matches!(byte,b'!'..=b'~'|0xA1..=0xAC|0xAE..=0xFF) {
                char::from(byte)
            } else {
                let c = char::from_u32(extra).unwrap();
                extra += 1;
                c
            };
        }
        Ok(Self {
            vocabulary,
            ranks,
            encoder,
            cache: HashMap::new(),
            cache_bytes: 0,
        })
    }
    pub fn tokenize(&mut self, query: &str, cancel: &AtomicBool) -> Result<[i64; CONTEXT]> {
        check(cancel)?;
        if query.len() > MAX_QUERY_BYTES {
            return Err("CLIP query exceeds 4096 UTF-8 bytes.".into());
        }
        let clean = text::clean(query);
        let mut output = [0; CONTEXT];
        output[0] = 49406;
        let mut at = 1;
        for piece in text::pieces(&clean) {
            check(cancel)?;
            let encoded: String = piece
                .bytes()
                .map(|byte| self.encoder[usize::from(byte)])
                .collect();
            let ids = self.bpe(&encoded, cancel)?;
            for &id in &ids {
                if at == CONTEXT - 1 {
                    output[at] = 49407;
                    return Ok(output);
                }
                output[at] = id;
                at += 1;
            }
        }
        output[at] = 49407;
        Ok(output)
    }
    fn bpe(&mut self, token: &str, cancel: &AtomicBool) -> Result<Vec<i64>> {
        if let Some(ids) = self.cache.get(token) {
            return Ok(ids.clone());
        }
        let mut word: Vec<String> = token.chars().map(|c| c.to_string()).collect();
        let last = word.last_mut().ok_or("Empty CLIP token")?;
        last.push_str("</w>");
        while word.len() > 1 {
            check(cancel)?;
            let mut best = None;
            for (index, pair) in word.windows(2).enumerate() {
                if let Some(&rank) = self.ranks.get(&pair[0]).and_then(|r| r.get(&pair[1]))
                    && best.is_none_or(|(old, _)| rank < old)
                {
                    best = Some((rank, index));
                }
            }
            let Some((_, index)) = best else {
                break;
            };
            let first = word[index].clone();
            let second = word[index + 1].clone();
            let mut merged = Vec::with_capacity(word.len());
            let mut i = 0;
            while i < word.len() {
                if i + 1 < word.len() && word[i] == first && word[i + 1] == second {
                    merged.push(format!("{}{}", word[i], word[i + 1]));
                    i += 2;
                } else {
                    merged.push(std::mem::take(&mut word[i]));
                    i += 1;
                }
            }
            word = merged;
        }
        let ids: Vec<_> = word
            .iter()
            .map(|piece| {
                self.vocabulary
                    .get(piece)
                    .copied()
                    .ok_or_else(|| "Required token missing from CLIP vocabulary.".to_string())
            })
            .collect::<Result<_>>()?;
        let bytes = token.len() + ids.len() * std::mem::size_of::<i64>();
        if self.cache.len() >= 1024 || self.cache_bytes + bytes > CACHE_BYTES {
            self.cache.clear();
            self.cache_bytes = 0;
        }
        if bytes <= CACHE_BYTES {
            self.cache.insert(token.into(), ids.clone());
            self.cache_bytes += bytes;
        }
        Ok(ids)
    }
}

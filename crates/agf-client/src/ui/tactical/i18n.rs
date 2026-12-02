//! Localisation string table (`zh-CN` first-class, `en-US` secondary) and TTF glyph-coverage check.
use anyhow::{Context, Result};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

pub const DEFAULT_STRINGS_JSON: &str =
    include_str!("../../../../../examples/tactical-ui/strings.json");
pub const BUNDLED_CJK_FONT_BYTES: &[u8] =
    include_bytes!("../../../../../assets/fonts/DroidSansFallbackFull.ttf");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Locale {
    #[default]
    ZhCn,
    EnUs,
}

impl Locale {
    pub const fn code(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::EnUs => "en-US",
        }
    }

    pub const fn toggle(self) -> Self {
        match self {
            Self::ZhCn => Self::EnUs,
            Self::EnUs => Self::ZhCn,
        }
    }

    pub const ALL: [Self; 2] = [Self::ZhCn, Self::EnUs];
}

#[derive(Clone, Debug, Deserialize)]
struct RawStringTable {
    #[allow(dead_code)]
    schema_version: String,
    locales: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Clone, Debug)]
pub struct StringTable {
    locales: BTreeMap<String, BTreeMap<String, String>>,
}

impl Default for StringTable {
    fn default() -> Self {
        Self::from_json_str(DEFAULT_STRINGS_JSON).expect("bundled tactical strings.json must parse")
    }
}

impl StringTable {
    pub fn from_json_str(src: &str) -> Result<Self> {
        let raw: RawStringTable =
            serde_json::from_str(src).context("parse tactical UI strings.json")?;
        Ok(Self {
            locales: raw.locales,
        })
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read string table {}", path.display()))?;
        Self::from_json_str(&text)
    }

    pub fn get<'a>(&'a self, locale: Locale, key: &'a str) -> &'a str {
        self.locales
            .get(locale.code())
            .and_then(|map| map.get(key))
            .or_else(|| self.locales.get("en-US").and_then(|map| map.get(key)))
            .map(String::as_str)
            .unwrap_or(key)
    }

    pub fn fmt(&self, locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
        let mut out = self.get(locale, key).to_owned();
        for &(name, val) in args {
            let needle = format!("{{{name}}}");
            out = out.replace(&needle, val);
        }
        out
    }

    /// Resolve a string that may be prefixed with NAV's `str:<key>` convention,
    /// returning the localised string if prefixed or the literal text otherwise.
    pub fn resolve_maybe_key<'a>(&'a self, locale: Locale, text: &'a str) -> &'a str {
        if let Some(key) = text.strip_prefix("str:") {
            self.get(locale, key)
        } else {
            text
        }
    }

    pub fn locale_keys(&self, locale: Locale) -> impl Iterator<Item = (&str, &str)> {
        self.locales
            .get(locale.code())
            .into_iter()
            .flat_map(|m| m.iter().map(|(k, v)| (k.as_str(), v.as_str())))
    }

    pub fn all_entries(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.locales.iter().flat_map(|(loc, map)| {
            map.iter()
                .map(move |(k, v)| (loc.as_str(), k.as_str(), v.as_str()))
        })
    }
}

/// Minimal, zero-dependency TrueType/OpenType `cmap` table reader (format 4 + format 12).
/// Used to guarantee every character in the string table has a real glyph (non-zero glyph ID)
/// in `assets/fonts/DroidSansFallbackFull.ttf` (plus any additional font files).
pub struct TtfCmap<'a> {
    data: &'a [u8],
    subtables: Vec<(u16, usize)>,
}

impl<'a> TtfCmap<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        anyhow::ensure!(data.len() >= 12, "TTF data too short");
        let num_tables = read_u16(data, 4)? as usize;
        let mut cmap_offset = None;
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            if rec + 16 > data.len() {
                break;
            }
            if &data[rec..rec + 4] == b"cmap" {
                cmap_offset = Some(read_u32(data, rec + 8)? as usize);
                break;
            }
        }
        let cmap_off = cmap_offset.context("TTF missing cmap table")?;
        let num_subtables = read_u16(data, cmap_off + 2)? as usize;
        let mut subtables = Vec::new();
        for i in 0..num_subtables {
            let rec = cmap_off + 4 + i * 8;
            let platform_id = read_u16(data, rec)?;
            let encoding_id = read_u16(data, rec + 2)?;
            let rel_off = read_u32(data, rec + 4)? as usize;
            let abs_off = cmap_off + rel_off;
            if abs_off + 2 > data.len() {
                continue;
            }
            let format = read_u16(data, abs_off)?;
            let unicode_subtable =
                platform_id == 0 || (platform_id == 3 && matches!(encoding_id, 1 | 10));
            if unicode_subtable && matches!(format, 4 | 12) {
                subtables.push((format, abs_off));
            }
        }
        anyhow::ensure!(!subtables.is_empty(), "TTF has no Unicode cmap subtable");
        // Prefer format 12 (full UCS-4) before format 4 (BMP).
        subtables.sort_by_key(|&(fmt, _)| if fmt == 12 { 0 } else { 1 });
        Ok(Self { data, subtables })
    }

    pub fn glyph_id(&self, ch: char) -> Option<u32> {
        let cp = ch as u32;
        for &(fmt, off) in &self.subtables {
            let gid = match fmt {
                12 => self.lookup_format12(off, cp),
                4 if cp <= 0xFFFF => self.lookup_format4(off, cp as u16),
                _ => None,
            };
            if let Some(id) = gid
                && id != 0
            {
                return Some(id);
            }
        }
        None
    }

    fn lookup_format12(&self, off: usize, cp: u32) -> Option<u32> {
        let num_groups = read_u32(self.data, off + 12).ok()? as usize;
        let mut lo = 0usize;
        let mut hi = num_groups;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let g = off + 16 + mid * 12;
            let start = read_u32(self.data, g).ok()?;
            let end = read_u32(self.data, g + 4).ok()?;
            if cp < start {
                hi = mid;
            } else if cp > end {
                lo = mid + 1;
            } else {
                let start_gid = read_u32(self.data, g + 8).ok()?;
                return Some(start_gid + (cp - start));
            }
        }
        None
    }

    fn lookup_format4(&self, off: usize, cp: u16) -> Option<u32> {
        let seg_count_x2 = read_u16(self.data, off + 6).ok()? as usize;
        let seg_count = seg_count_x2 / 2;
        let end_codes_off = off + 14;
        let start_codes_off = end_codes_off + seg_count_x2 + 2;
        let id_delta_off = start_codes_off + seg_count_x2;
        let id_range_off = id_delta_off + seg_count_x2;
        for i in 0..seg_count {
            let end = read_u16(self.data, end_codes_off + i * 2).ok()?;
            if cp > end {
                continue;
            }
            let start = read_u16(self.data, start_codes_off + i * 2).ok()?;
            if cp < start {
                return None;
            }
            let delta = read_u16(self.data, id_delta_off + i * 2).ok()? as i16;
            let range_pos = id_range_off + i * 2;
            let range_offset = read_u16(self.data, range_pos).ok()? as usize;
            let gid = if range_offset == 0 {
                (cp as i32 + delta as i32) as u16
            } else {
                let glyph_idx_pos = range_pos + range_offset + (cp - start) as usize * 2;
                let raw = read_u16(self.data, glyph_idx_pos).ok()?;
                if raw == 0 {
                    0
                } else {
                    (raw as i32 + delta as i32) as u16
                }
            };
            return (gid != 0).then_some(u32::from(gid));
        }
        None
    }
}

/// Returns any non-whitespace, non-control characters that lack a glyph in all provided TTF fonts.
pub fn find_missing_glyphs<'a>(
    fonts: &[&[u8]],
    texts: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<char>> {
    let parsed: Vec<TtfCmap<'_>> = fonts
        .iter()
        .map(|bytes| TtfCmap::parse(bytes))
        .collect::<Result<_>>()?;
    let mut missing = std::collections::BTreeSet::new();
    for text in texts {
        for ch in text.chars() {
            if ch.is_control() || ch.is_whitespace() {
                continue;
            }
            if !parsed.iter().any(|cmap| cmap.glyph_id(ch).is_some()) {
                missing.insert(ch);
            }
        }
    }
    Ok(missing.into_iter().collect())
}

fn read_u16(data: &[u8], off: usize) -> Result<u16> {
    let slice = data
        .get(off..off + 2)
        .context("unexpected EOF reading u16")?;
    Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_u32(data: &[u8], off: usize) -> Result<u32> {
    let slice = data
        .get(off..off + 4)
        .context("unexpected EOF reading u32")?;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

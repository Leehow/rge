use crate::schema::{Color, ColorSpec, TextAlign, Theme};
use cosmic_text::{
    Align as CtAlign, Attrs, Buffer, CacheKey, Family, FontSystem, Metrics, Shaping, SwashCache,
    SwashContent, Weight, Wrap,
};
use std::collections::HashMap;
use std::path::Path;

/// Theme-aware color palette for BBCode shorthand tags (`[gold]`, `[red]`, `[green]`, `[muted]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichPalette {
    pub gold: Color,
    pub red: Color,
    pub green: Color,
    pub muted: Color,
}

impl Default for RichPalette {
    fn default() -> Self {
        Self {
            gold: Color::rgba(0.95, 0.81, 0.45, 1.),
            red: Color::rgba(0.92, 0.43, 0.38, 1.),
            green: Color::rgba(0.45, 0.84, 0.58, 1.),
            muted: Color::rgba(0.66, 0.63, 0.58, 1.),
        }
    }
}

impl RichPalette {
    pub fn from_theme(theme: &Theme) -> Self {
        let def = Self::default();
        let resolve = |key: &str, fallback: Color| -> Color {
            if theme.tokens.contains_key(key) {
                let c = ColorSpec::Str(format!("${key}")).resolve(&theme.tokens);
                if c.a > 0.01 {
                    return c;
                }
            }
            fallback
        };
        Self {
            gold: resolve("bb_gold", def.gold),
            red: resolve("bb_red", def.red),
            green: resolve("bb_green", def.green),
            muted: resolve("bb_muted", def.muted),
        }
    }

    fn cache_key(self) -> [u32; 4] {
        let pack = |c: Color| -> u32 {
            let r = (c.r.clamp(0., 1.) * 255.).round() as u32;
            let g = (c.g.clamp(0., 1.) * 255.).round() as u32;
            let b = (c.b.clamp(0., 1.) * 255.).round() as u32;
            let a = (c.a.clamp(0., 1.) * 255.).round() as u32;
            (r << 24) | (g << 16) | (b << 8) | a
        };
        [pack(self.gold), pack(self.red), pack(self.green), pack(self.muted)]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RasterizedGlyph {
    pub key: CacheKey,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub is_color: bool,
    /// Straight alpha mask (1 byte/pixel) if !is_color, or RGBA8 (4 bytes/pixel) if is_color.
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PositionedGlyph {
    pub key: CacheKey,
    /// Physical pixel position relative to the top-left of the text rect.
    pub x: f32,
    pub y: f32,
    pub width: u32,
    pub height: u32,
    pub is_color: bool,
    pub color: Color,
}

#[derive(Clone, Debug)]
pub struct ShapedText {
    pub glyphs: Vec<PositionedGlyph>,
    pub content_size_logical: [f32; 2],
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MeasureKey {
    text: String,
    rich: bool,
    font_family: Option<String>,
    font_size_bits: u32,
    font_weight: u16,
    line_height_bits: u32,
    max_width_q: Option<i32>,
    scale_bits: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ShapeKey {
    text: String,
    rich: bool,
    palette_key: [u32; 4],
    font_family: Option<String>,
    font_size_bits: u32,
    font_weight: u16,
    line_height_bits: u32,
    align: u8,
    box_w_q: i32,
    box_h_q: i32,
    scale_bits: u32,
}

#[derive(Clone, Debug)]
struct CachedGlyph {
    key: CacheKey,
    x: f32,
    y: f32,
    width: u32,
    height: u32,
    is_color: bool,
    color_override: Option<Color>,
}

#[derive(Clone, Debug)]
struct CachedShape {
    glyphs: Vec<CachedGlyph>,
    content_size_logical: [f32; 2],
    truncated: bool,
}

pub struct TextEngine {
    font_system: FontSystem,
    swash_cache: SwashCache,
    glyph_cache: HashMap<CacheKey, RasterizedGlyph>,
    measure_cache: HashMap<MeasureKey, [f32; 2]>,
    shape_cache: HashMap<ShapeKey, CachedShape>,
    loaded_files: HashMap<String, ()>,
    measure_hits: u64,
    measure_misses: u64,
    shape_hits: u64,
    shape_misses: u64,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new(true)
    }
}

impl TextEngine {
    pub fn new(load_system_fonts: bool) -> Self {
        let mut db = cosmic_text::fontdb::Database::new();
        if load_system_fonts {
            // Fast targeted system CJK font loading on macOS/Windows/Linux avoids
            // scanning hundreds of unused font faces during fallback shaping.
            let fast_paths: &[&str] = &[
                "/System/Library/Fonts/PingFang.ttc",
                "/System/Library/Fonts/STHeiti Medium.ttc",
                "/System/Library/Fonts/Supplemental/Songti.ttc",
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
                "/System/Library/Fonts/HelveticaNeue.ttc",
                "/System/Library/Fonts/SFNS.ttf",
                "C:/Windows/Fonts/msyh.ttc",
                "C:/Windows/Fonts/msyhbd.ttc",
                "C:/Windows/Fonts/simsun.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            ];
            let mut loaded_any = false;
            for p in fast_paths {
                let path = Path::new(p);
                if path.is_file() && db.load_font_file(path).is_ok() {
                    loaded_any = true;
                }
            }
            if !loaded_any {
                db.load_system_fonts();
            }
        }
        // Extra font directories (e.g. a UI asset pack) — `RGE_UI_FONT_DIRS=dir1:dir2`.
        if let Some(dirs) = std::env::var_os("RGE_UI_FONT_DIRS") {
            for dir in std::env::split_paths(&dirs) {
                db.load_fonts_dir(dir);
            }
        }
        // Always ensure bundled CJK fallback is available even on minimal environments.
        db.load_font_data(
            include_bytes!("../../../assets/fonts/DroidSansFallbackFull.ttf").to_vec(),
        );
        let font_system = FontSystem::new_with_locale_and_db("zh-CN".into(), db);
        Self {
            font_system,
            swash_cache: SwashCache::new(),
            glyph_cache: HashMap::new(),
            measure_cache: HashMap::new(),
            shape_cache: HashMap::new(),
            loaded_files: HashMap::new(),
            measure_hits: 0,
            measure_misses: 0,
            shape_hits: 0,
            shape_misses: 0,
        }
    }

    /// Return `(hits, misses)` accumulated across measure and shape caches without resetting.
    pub fn cache_counters(&self) -> (u64, u64) {
        (
            self.measure_hits + self.shape_hits,
            self.measure_misses + self.shape_misses,
        )
    }

    /// Drain and reset `(hits, misses)` across measure and shape caches for per-frame telemetry.
    pub fn take_cache_counters(&mut self) -> (u64, u64) {
        let out = self.cache_counters();
        self.measure_hits = 0;
        self.measure_misses = 0;
        self.shape_hits = 0;
        self.shape_misses = 0;
        out
    }

    pub fn load_font_bytes(&mut self, bytes: Vec<u8>) {
        self.font_system.db_mut().load_font_data(bytes);
        self.measure_cache.clear();
        self.shape_cache.clear();
    }

    pub fn load_font_file(&mut self, path: &Path) -> anyhow::Result<()> {
        let key = path.to_string_lossy().into_owned();
        if self.loaded_files.contains_key(&key) {
            return Ok(());
        }
        let bytes = std::fs::read(path)?;
        self.font_system.db_mut().load_font_data(bytes);
        self.loaded_files.insert(key, ());
        self.measure_cache.clear();
        self.shape_cache.clear();
        Ok(())
    }

    /// True when a face with this family name is loaded (case-insensitive).
    pub fn has_family(&self, family: &str) -> bool {
        self.font_system.db().faces().any(|f| {
            f.families
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(family))
        })
    }

    pub fn glyph_bitmap(&self, key: &CacheKey) -> Option<&RasterizedGlyph> {
        self.glyph_cache.get(key)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn measure(
        &mut self,
        text: &str,
        font_family: Option<&str>,
        font_size: f32,
        font_weight: u16,
        line_height: f32,
        max_width_logical: Option<f32>,
        scale: f32,
    ) -> [f32; 2] {
        self.measure_impl(
            text,
            false,
            font_family,
            font_size,
            font_weight,
            line_height,
            max_width_logical,
            scale,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn measure_rich(
        &mut self,
        text: &str,
        font_family: Option<&str>,
        font_size: f32,
        font_weight: u16,
        line_height: f32,
        max_width_logical: Option<f32>,
        scale: f32,
    ) -> [f32; 2] {
        self.measure_impl(
            text,
            true,
            font_family,
            font_size,
            font_weight,
            line_height,
            max_width_logical,
            scale,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn measure_impl(
        &mut self,
        text: &str,
        rich: bool,
        font_family: Option<&str>,
        font_size: f32,
        font_weight: u16,
        line_height: f32,
        max_width_logical: Option<f32>,
        scale: f32,
    ) -> [f32; 2] {
        if text.is_empty() {
            return [0., line_height];
        }
        let scale = scale.max(0.5);
        let key = MeasureKey {
            text: text.to_owned(),
            rich,
            font_family: font_family.map(str::to_owned),
            font_size_bits: font_size.to_bits(),
            font_weight,
            line_height_bits: line_height.to_bits(),
            max_width_q: max_width_logical.map(|w| (w * 2.0).round() as i32),
            scale_bits: scale.to_bits(),
        };
        if let Some(&cached) = self.measure_cache.get(&key) {
            self.measure_hits += 1;
            return cached;
        }
        self.measure_misses += 1;
        if self.measure_cache.len() > 4096 {
            self.measure_cache.clear();
        }

        let metrics = Metrics::new((font_size * scale).max(1.), (line_height * scale).max(1.));
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        buffer.set_wrap(&mut self.font_system, Wrap::WordOrGlyph);
        buffer.set_size(
            &mut self.font_system,
            max_width_logical.map(|w| (w * scale).max(1.)),
            None,
        );
        let attrs = make_attrs(font_family, font_weight);
        if rich {
            let spans = parse_bbcode_spans(text, RichPalette::default());
            let ct_spans: Vec<(&str, Attrs)> = spans
                .iter()
                .map(|sp| {
                    let mut a = make_attrs(font_family, if sp.bold { 700 } else { font_weight });
                    if let Some(c) = sp.color {
                        a = a.color(to_ct_color(c));
                    }
                    (sp.text.as_str(), a)
                })
                .collect();
            buffer.set_rich_text(
                &mut self.font_system,
                ct_spans,
                attrs,
                Shaping::Advanced,
                None,
            );
        } else {
            buffer.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        }
        buffer.shape_until_scroll(&mut self.font_system, false);

        let mut max_w = 0.0_f32;
        let mut line_count = 0usize;
        for run in buffer.layout_runs() {
            max_w = max_w.max(run.line_w);
            line_count += 1;
        }
        let h = (line_count.max(1) as f32) * metrics.line_height;
        let out = [(max_w / scale).ceil(), (h / scale).ceil()];
        self.measure_cache.insert(key, out);
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub fn shape(
        &mut self,
        text: &str,
        font_family: Option<&str>,
        font_size: f32,
        font_weight: u16,
        line_height: f32,
        align: TextAlign,
        color: Color,
        box_logical: [f32; 2],
        scale: f32,
    ) -> ShapedText {
        self.shape_impl(
            text,
            false,
            RichPalette::default(),
            font_family,
            font_size,
            font_weight,
            line_height,
            align,
            color,
            box_logical,
            scale,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn shape_rich(
        &mut self,
        text: &str,
        font_family: Option<&str>,
        font_size: f32,
        font_weight: u16,
        line_height: f32,
        align: TextAlign,
        color: Color,
        box_logical: [f32; 2],
        scale: f32,
    ) -> ShapedText {
        self.shape_rich_themed(
            text,
            RichPalette::default(),
            font_family,
            font_size,
            font_weight,
            line_height,
            align,
            color,
            box_logical,
            scale,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn shape_rich_themed(
        &mut self,
        text: &str,
        palette: RichPalette,
        font_family: Option<&str>,
        font_size: f32,
        font_weight: u16,
        line_height: f32,
        align: TextAlign,
        color: Color,
        box_logical: [f32; 2],
        scale: f32,
    ) -> ShapedText {
        self.shape_impl(
            text,
            true,
            palette,
            font_family,
            font_size,
            font_weight,
            line_height,
            align,
            color,
            box_logical,
            scale,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_impl(
        &mut self,
        text: &str,
        rich: bool,
        palette: RichPalette,
        font_family: Option<&str>,
        font_size: f32,
        font_weight: u16,
        line_height: f32,
        align: TextAlign,
        color: Color,
        box_logical: [f32; 2],
        scale: f32,
    ) -> ShapedText {
        let scale = scale.max(0.5);
        let align_code = match align {
            TextAlign::Left => 0,
            TextAlign::Center => 1,
            TextAlign::Right => 2,
        };
        let key = ShapeKey {
            text: text.to_owned(),
            rich,
            palette_key: if rich { palette.cache_key() } else { [0; 4] },
            font_family: font_family.map(str::to_owned),
            font_size_bits: font_size.to_bits(),
            font_weight,
            line_height_bits: line_height.to_bits(),
            align: align_code,
            box_w_q: (box_logical[0] * 2.0).round() as i32,
            box_h_q: (box_logical[1] * 2.0).round() as i32,
            scale_bits: scale.to_bits(),
        };
        if let Some(cached) = self.shape_cache.get(&key) {
            self.shape_hits += 1;
            return ShapedText {
                glyphs: cached
                    .glyphs
                    .iter()
                    .map(|g| {
                        let c = match g.color_override {
                            Some(mut ov) => {
                                ov.a *= color.a;
                                ov
                            }
                            None => color,
                        };
                        PositionedGlyph {
                            key: g.key,
                            x: g.x,
                            y: g.y,
                            width: g.width,
                            height: g.height,
                            is_color: g.is_color,
                            color: c,
                        }
                    })
                    .collect(),
                content_size_logical: cached.content_size_logical,
                truncated: cached.truncated,
            };
        }
        self.shape_misses += 1;
        if self.shape_cache.len() > 2048 {
            self.shape_cache.clear();
        }

        let metrics = Metrics::new((font_size * scale).max(1.), (line_height * scale).max(1.));
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        buffer.set_wrap(&mut self.font_system, Wrap::WordOrGlyph);
        let box_w_px = (box_logical[0] * scale).max(1.);
        let box_h_px = (box_logical[1] * scale).max(1.);
        buffer.set_size(&mut self.font_system, Some(box_w_px), None);
        let attrs = make_attrs(font_family, font_weight);
        let ct_align = match align {
            TextAlign::Left => CtAlign::Left,
            TextAlign::Center => CtAlign::Center,
            TextAlign::Right => CtAlign::Right,
        };
        if rich {
            let spans = parse_bbcode_spans(text, palette);
            let ct_spans: Vec<(&str, Attrs)> = spans
                .iter()
                .map(|sp| {
                    let mut a = make_attrs(font_family, if sp.bold { 700 } else { font_weight });
                    if let Some(c) = sp.color {
                        a = a.color(to_ct_color(c));
                    }
                    (sp.text.as_str(), a)
                })
                .collect();
            buffer.set_rich_text(
                &mut self.font_system,
                ct_spans,
                attrs,
                Shaping::Advanced,
                None,
            );
        } else {
            buffer.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        }
        for line in buffer.lines.iter_mut() {
            line.set_align(Some(ct_align));
        }
        buffer.shape_until_scroll(&mut self.font_system, false);

        let mut cached_glyphs = Vec::new();
        let mut max_w = 0.0_f32;
        let mut total_h = 0.0_f32;

        for run in buffer.layout_runs() {
            max_w = max_w.max(run.line_w);
            total_h = total_h.max(run.line_top + run.line_height);
            for glyph in run.glyphs.iter() {
                let physical = glyph.physical((0., 0.), 1.0);
                let cache_key = physical.cache_key;
                if !self.glyph_cache.contains_key(&cache_key)
                    && let Some(image) = self
                        .swash_cache
                        .get_image(&mut self.font_system, cache_key)
                {
                    let (is_color, data) = match image.content {
                        SwashContent::Mask => (false, image.data.clone()),
                        SwashContent::Color => (true, image.data.clone()),
                        SwashContent::SubpixelMask => {
                            let mono = image
                                .data
                                .chunks_exact(3)
                                .map(|rgb| {
                                    ((u16::from(rgb[0]) + u16::from(rgb[1]) + u16::from(rgb[2])) / 3)
                                        as u8
                                })
                                .collect();
                            (false, mono)
                        }
                    };
                    self.glyph_cache.insert(
                        cache_key,
                        RasterizedGlyph {
                            key: cache_key,
                            left: image.placement.left,
                            top: image.placement.top,
                            width: image.placement.width,
                            height: image.placement.height,
                            is_color,
                            data,
                        },
                    );
                }
                if let Some(bmp) = self.glyph_cache.get(&cache_key)
                    && bmp.width > 0
                    && bmp.height > 0
                {
                    let gx = physical.x as f32 + bmp.left as f32;
                    let gy = run.line_y + physical.y as f32 - bmp.top as f32;
                    let color_override = glyph.color_opt.map(|c| {
                        Color::rgba(
                            c.r() as f32 / 255.,
                            c.g() as f32 / 255.,
                            c.b() as f32 / 255.,
                            c.a() as f32 / 255.,
                        )
                    });
                    cached_glyphs.push(CachedGlyph {
                        key: cache_key,
                        x: gx,
                        y: gy,
                        width: bmp.width,
                        height: bmp.height,
                        is_color: bmp.is_color,
                        color_override,
                    });
                }
            }
        }

        let truncated = total_h > box_h_px + 2.0 || max_w > box_w_px + 2.0;
        let content_size_logical = [max_w / scale, total_h / scale];
        let glyphs = cached_glyphs
            .iter()
            .map(|g| {
                let c = match g.color_override {
                    Some(mut ov) => {
                        ov.a *= color.a;
                        ov
                    }
                    None => color,
                };
                PositionedGlyph {
                    key: g.key,
                    x: g.x,
                    y: g.y,
                    width: g.width,
                    height: g.height,
                    is_color: g.is_color,
                    color: c,
                }
            })
            .collect();
        self.shape_cache.insert(
            key,
            CachedShape {
                glyphs: cached_glyphs,
                content_size_logical,
                truncated,
            },
        );
        ShapedText {
            glyphs,
            content_size_logical,
            truncated,
        }
    }
}

struct RichSpan {
    text: String,
    color: Option<Color>,
    bold: bool,
}

/// Parse Godot-style BBCode tags: `[b]...[/b]`, `[color=#RRGGBB]...[/color]`, `[gold]...[/gold]`, `[red]...[/red]`, `[green]...[/green]`, `[muted]...[/muted]`.
pub fn parse_bbcode_plain(input: &str) -> String {
    parse_bbcode_spans(input, RichPalette::default())
        .into_iter()
        .map(|s| s.text)
        .collect()
}

fn parse_bbcode_spans(input: &str, palette: RichPalette) -> Vec<RichSpan> {
    let mut spans = Vec::new();
    let mut color_stack: Vec<Color> = Vec::new();
    let mut bold_depth: usize = 0;
    let mut buf = String::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    let flush = |buf: &mut String,
                 spans: &mut Vec<RichSpan>,
                 color_stack: &[Color],
                 bold_depth: usize| {
        if !buf.is_empty() {
            spans.push(RichSpan {
                text: std::mem::take(buf),
                color: color_stack.last().copied(),
                bold: bold_depth > 0,
            });
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'['
            && let Some(rel_end) = input[i..].find(']')
        {
            let tag = &input[i + 1..i + rel_end];
            let handled = match tag {
                "b" => {
                    flush(&mut buf, &mut spans, &color_stack, bold_depth);
                    bold_depth += 1;
                    true
                }
                "/b" => {
                    flush(&mut buf, &mut spans, &color_stack, bold_depth);
                    bold_depth = bold_depth.saturating_sub(1);
                    true
                }
                "gold" => {
                    flush(&mut buf, &mut spans, &color_stack, bold_depth);
                    color_stack.push(palette.gold);
                    true
                }
                "red" => {
                    flush(&mut buf, &mut spans, &color_stack, bold_depth);
                    color_stack.push(palette.red);
                    true
                }
                "green" => {
                    flush(&mut buf, &mut spans, &color_stack, bold_depth);
                    color_stack.push(palette.green);
                    true
                }
                "muted" => {
                    flush(&mut buf, &mut spans, &color_stack, bold_depth);
                    color_stack.push(palette.muted);
                    true
                }
                "/color" | "/gold" | "/red" | "/green" | "/muted" => {
                    flush(&mut buf, &mut spans, &color_stack, bold_depth);
                    color_stack.pop();
                    true
                }
                _ if tag.starts_with("color=") => {
                    if let Ok(c) = Color::parse(&tag[6..]) {
                        flush(&mut buf, &mut spans, &color_stack, bold_depth);
                        color_stack.push(c);
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            };
            if handled {
                i += rel_end + 1;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut buf, &mut spans, &color_stack, bold_depth);
    if spans.is_empty() {
        spans.push(RichSpan {
            text: String::new(),
            color: None,
            bold: false,
        });
    }
    spans
}

fn to_ct_color(c: Color) -> cosmic_text::Color {
    cosmic_text::Color::rgba(
        (c.r.clamp(0., 1.) * 255.).round() as u8,
        (c.g.clamp(0., 1.) * 255.).round() as u8,
        (c.b.clamp(0., 1.) * 255.).round() as u8,
        (c.a.clamp(0., 1.) * 255.).round() as u8,
    )
}

fn make_attrs<'a>(font_family: Option<&'a str>, font_weight: u16) -> Attrs<'a> {
    let mut attrs = Attrs::new().weight(Weight(font_weight));
    if let Some(fam) = font_family {
        attrs = attrs.family(match fam {
            "sans-serif" | "sans" => Family::SansSerif,
            "serif" => Family::Serif,
            "monospace" | "mono" => Family::Monospace,
            other => Family::Name(other),
        });
    } else {
        attrs = attrs.family(Family::SansSerif);
    }
    attrs
}

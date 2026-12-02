use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const UI_SCHEMA_VERSION: &str = "rge-ui/0.1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const ZERO: Self = Self {
        x: 0.,
        y: 0.,
        w: 0.,
        h: 0.,
    };
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn center(self) -> [f32; 2] {
        [self.x + self.w * 0.5, self.y + self.h * 0.5]
    }
    pub fn contains(self, p: [f32; 2]) -> bool {
        p[0] >= self.x && p[0] <= self.right() && p[1] >= self.y && p[1] <= self.bottom()
    }
    pub fn expand(self, edges: Edges) -> Self {
        Self {
            x: self.x - edges.left,
            y: self.y - edges.top,
            w: (self.w + edges.left + edges.right).max(0.),
            h: (self.h + edges.top + edges.bottom).max(0.),
        }
    }
    pub fn intersect(self, other: Self) -> Self {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        Self {
            x: x0,
            y: y0,
            w: (x1 - x0).max(0.),
            h: (y1 - y0).max(0.),
        }
    }
    pub fn intersects(self, other: Self) -> bool {
        let inter = self.intersect(other);
        inter.w > 0.5 && inter.h > 0.5
    }
    pub fn is_empty(self) -> bool {
        self.w <= 0. || self.h <= 0.
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    pub const ZERO: Self = Self {
        top: 0.,
        right: 0.,
        bottom: 0.,
        left: 0.,
    };
    pub fn all(v: f32) -> Self {
        Self {
            top: v,
            right: v,
            bottom: v,
            left: v,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EdgesSpec {
    All(f32),
    Pair([f32; 2]),
    Quad([f32; 4]),
    Named(Edges),
}

impl EdgesSpec {
    pub fn resolve(&self) -> Edges {
        match *self {
            Self::All(v) => Edges::all(v),
            Self::Pair([v, h]) => Edges {
                top: v,
                right: h,
                bottom: v,
                left: h,
            },
            Self::Quad([t, r, b, l]) => Edges {
                top: t,
                right: r,
                bottom: b,
                left: l,
            },
            Self::Named(e) => e,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Radius(pub [f32; 4]); // tl, tr, br, bl

impl Radius {
    pub const ZERO: Self = Self([0.; 4]);
    pub fn all(v: f32) -> Self {
        Self([v; 4])
    }
    pub fn max_val(self) -> f32 {
        self.0.into_iter().fold(0.0_f32, f32::max)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RadiusSpec {
    All(f32),
    Corners([f32; 4]),
}

impl RadiusSpec {
    pub fn resolve(&self) -> Radius {
        match *self {
            Self::All(v) => Radius::all(v.max(0.)),
            Self::Corners(c) => Radius(c.map(|v| v.max(0.))),
        }
    }
}

/// sRGB color in 0..=1 range with straight alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Self = Self {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 0.,
    };
    pub const WHITE: Self = Self {
        r: 1.,
        g: 1.,
        b: 1.,
        a: 1.,
    };
    pub const BLACK: Self = Self {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 1.,
    };
    pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
    pub fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }
    pub fn mul_alpha(self, factor: f32) -> Self {
        Self {
            a: (self.a * factor).clamp(0., 1.),
            ..self
        }
    }
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0., 1.);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }
    /// Relative luminance for WCAG contrast diagnostics.
    pub fn luminance(self) -> f32 {
        fn lin(c: f32) -> f32 {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }
    pub fn contrast_ratio(self, bg: Self) -> f32 {
        let l1 = self.luminance();
        let l2 = bg.luminance();
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }
    pub fn parse(text: &str) -> Result<Self> {
        let s = text.trim();
        if let Some(hex) = s.strip_prefix('#') {
            let parse_hex = |slice: &str| -> Result<u8> {
                u8::from_str_radix(slice, 16).with_context(|| format!("invalid hex color {s}"))
            };
            return match hex.len() {
                3 => {
                    let r = parse_hex(&hex[0..1])? * 17;
                    let g = parse_hex(&hex[1..2])? * 17;
                    let b = parse_hex(&hex[2..3])? * 17;
                    Ok(Self::rgba(r as f32 / 255., g as f32 / 255., b as f32 / 255., 1.))
                }
                6 => {
                    let r = parse_hex(&hex[0..2])?;
                    let g = parse_hex(&hex[2..4])?;
                    let b = parse_hex(&hex[4..6])?;
                    Ok(Self::rgba(r as f32 / 255., g as f32 / 255., b as f32 / 255., 1.))
                }
                8 => {
                    let r = parse_hex(&hex[0..2])?;
                    let g = parse_hex(&hex[2..4])?;
                    let b = parse_hex(&hex[4..6])?;
                    let a = parse_hex(&hex[6..8])?;
                    Ok(Self::rgba(
                        r as f32 / 255.,
                        g as f32 / 255.,
                        b as f32 / 255.,
                        a as f32 / 255.,
                    ))
                }
                _ => bail!("unsupported hex color length: {s}"),
            };
        }
        if let Some(inner) = s
            .strip_prefix("rgba(")
            .or_else(|| s.strip_prefix("rgb("))
            .and_then(|v| v.strip_suffix(')'))
        {
            let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
            if parts.len() == 3 || parts.len() == 4 {
                let r = parts[0].parse::<f32>()? / 255.;
                let g = parts[1].parse::<f32>()? / 255.;
                let b = parts[2].parse::<f32>()? / 255.;
                let a = if parts.len() == 4 {
                    parts[3].parse::<f32>()?
                } else {
                    1.
                };
                return Ok(Self::rgba(
                    r.clamp(0., 1.),
                    g.clamp(0., 1.),
                    b.clamp(0., 1.),
                    a.clamp(0., 1.),
                ));
            }
        }
        match s {
            "transparent" => Ok(Self::TRANSPARENT),
            "white" => Ok(Self::WHITE),
            "black" => Ok(Self::BLACK),
            _ => bail!("invalid color string: {s}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ColorSpec {
    Str(String),
    Rgba([f32; 4]),
}

impl ColorSpec {
    pub fn resolve(&self, tokens: &BTreeMap<String, serde_json::Value>) -> Color {
        match self {
            Self::Rgba([r, g, b, a]) => Color::rgba(*r, *g, *b, *a),
            Self::Str(raw) => {
                if let Some(key) = raw.strip_prefix('$')
                    && let Some(val) = tokens.get(key)
                {
                    if let Some(s) = val.as_str() {
                        return Color::parse(s).unwrap_or(Color::TRANSPARENT);
                    }
                    if let Ok(arr) = serde_json::from_value::<[f32; 4]>(val.clone()) {
                        return Color::rgba(arr[0], arr[1], arr[2], arr[3]);
                    }
                }
                Color::parse(raw).unwrap_or(Color::TRANSPARENT)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DimSpec {
    Px(f32),
    Str(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Dim {
    #[default]
    Auto,
    Px(f32),
    Percent(f32),
}

impl DimSpec {
    pub fn resolve(&self) -> Dim {
        match self {
            Self::Px(v) => Dim::Px(*v),
            Self::Str(s) => {
                let s = s.trim();
                if s.eq_ignore_ascii_case("auto") {
                    Dim::Auto
                } else if let Some(p) = s.strip_suffix('%') {
                    p.trim()
                        .parse::<f32>()
                        .map(|v| Dim::Percent(v / 100.))
                        .unwrap_or(Dim::Auto)
                } else if let Some(px) = s.strip_suffix("px") {
                    px.trim().parse::<f32>().map(Dim::Px).unwrap_or(Dim::Auto)
                } else {
                    s.parse::<f32>().map(Dim::Px).unwrap_or(Dim::Auto)
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    #[default]
    Box,
    Row,
    Column,
    Stack,
    Grid,
    Text,
    RichText,
    Image,
    Button,
    Input,
    Slider,
    Switch,
    ProgressBar,
    TabBar,
    Scroll,
    Viewport,
    WorldAnchor,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimPreset {
    #[default]
    None,
    Pulse,
    Float,
    Glow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabItem {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub src_rect: Option<[f32; 4]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PositionMode {
    #[default]
    Relative,
    Absolute,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Stretch,
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overflow {
    #[default]
    Visible,
    Hidden,
    Scroll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerEvents {
    #[default]
    Auto,
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFit {
    #[default]
    Stretch,
    Contain,
    Cover,
    Tile,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    #[default]
    Normal,
    Additive,
    Multiply,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HitShape {
    Rect,
    Rounded,
    Circle,
    AlphaMask {
        image: String,
        #[serde(default = "default_alpha_threshold")]
        threshold: f32,
    },
    None,
}

fn default_alpha_threshold() -> f32 {
    0.1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientSpec {
    pub from: ColorSpec,
    pub to: ColorSpec,
    /// Angle in degrees: 0 = left->right, 90 = top->bottom.
    #[serde(default = "default_gradient_angle")]
    pub angle_deg: f32,
}

fn default_gradient_angle() -> f32 {
    90.
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShadowSpec {
    pub color: ColorSpec,
    #[serde(default)]
    pub offset: [f32; 2],
    #[serde(default = "default_blur")]
    pub blur: f32,
    #[serde(default)]
    pub spread: f32,
}

fn default_blur() -> f32 {
    12.
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterSpec {
    #[serde(default)]
    pub grayscale: f32,
    #[serde(default = "default_one")]
    pub brightness: f32,
    #[serde(default = "default_one")]
    pub contrast: f32,
}

fn default_one() -> f32 {
    1.
}

impl Default for FilterSpec {
    fn default() -> Self {
        Self {
            grayscale: 0.,
            brightness: 1.,
            contrast: 1.,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NineSliceSpec {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
    #[serde(default = "default_one")]
    pub scale: f32,
    #[serde(default)]
    pub tile_center: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PaintLayer {
    Shadow(ShadowSpec),
    Quad {
        #[serde(default)]
        background: Option<ColorSpec>,
        #[serde(default)]
        gradient: Option<GradientSpec>,
        #[serde(default)]
        border_width: f32,
        #[serde(default)]
        border_color: Option<ColorSpec>,
        #[serde(default)]
        radius: Option<RadiusSpec>,
        #[serde(default)]
        outset: Option<EdgesSpec>,
    },
    Image {
        image: String,
        #[serde(default)]
        src_rect: Option<[f32; 4]>,
        #[serde(default)]
        mask_image: Option<String>,
        #[serde(default)]
        tint: Option<ColorSpec>,
        #[serde(default)]
        nine_slice: Option<NineSliceSpec>,
        #[serde(default)]
        fit: ImageFit,
        #[serde(default)]
        blend: BlendMode,
        #[serde(default)]
        filter: FilterSpec,
        #[serde(default)]
        radius: Option<RadiusSpec>,
        #[serde(default)]
        outset: Option<EdgesSpec>,
        /// Optional explicit logical size `[w, h]` for non-stretched anchored emblems/ornaments.
        #[serde(default)]
        size: Option<[f32; 2]>,
        /// Normalized anchor `[0..1, 0..1]` inside the node rect when `size` is set (default `[0.5, 0.5]`).
        #[serde(default)]
        align: Option<[f32; 2]>,
        /// Logical pixel offset `[dx, dy]` applied after anchoring.
        #[serde(default)]
        offset: Option<[f32; 2]>,
    },
    CustomShader {
        shader: String,
        #[serde(default)]
        image: Option<String>,
        #[serde(default)]
        params: [f32; 4],
        #[serde(default)]
        radius: Option<RadiusSpec>,
        #[serde(default)]
        outset: Option<EdgesSpec>,
    },
    Arc {
        /// Starting angle in degrees (-90 = 12 o'clock).
        #[serde(default = "default_arc_start")]
        start_deg: f32,
        /// Sweep angle in degrees (0..=360). Overridden by `bind_progress` (0..=1) if set.
        #[serde(default = "default_arc_sweep")]
        sweep_deg: f32,
        #[serde(default = "default_arc_thickness")]
        thickness: f32,
        color: ColorSpec,
        #[serde(default)]
        gradient_to: Option<ColorSpec>,
        #[serde(default = "default_true")]
        rounded_caps: bool,
        #[serde(default)]
        outset: Option<EdgesSpec>,
    },
    Path {
        /// Normalized [0..1, 0..1] points inside the node's visual rect.
        points: Vec<[f32; 2]>,
        #[serde(default = "default_path_thickness")]
        thickness: f32,
        color: ColorSpec,
        #[serde(default)]
        gradient_to: Option<ColorSpec>,
    },
}

fn default_arc_start() -> f32 {
    -90.
}
fn default_arc_sweep() -> f32 {
    360.
}
fn default_arc_thickness() -> f32 {
    4.
}
fn default_path_thickness() -> f32 {
    2.
}
fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StylePatch {
    pub width: Option<DimSpec>,
    pub height: Option<DimSpec>,
    pub min_width: Option<DimSpec>,
    pub min_height: Option<DimSpec>,
    pub max_width: Option<DimSpec>,
    pub max_height: Option<DimSpec>,
    pub flex_grow: Option<f32>,
    pub flex_shrink: Option<f32>,
    pub flex_wrap: Option<bool>,
    pub columns: Option<u16>,
    pub gap: Option<f32>,
    pub row_gap: Option<f32>,
    pub col_gap: Option<f32>,
    pub padding: Option<EdgesSpec>,
    pub margin: Option<EdgesSpec>,
    pub position: Option<PositionMode>,
    pub left: Option<DimSpec>,
    pub right: Option<DimSpec>,
    pub top: Option<DimSpec>,
    pub bottom: Option<DimSpec>,
    pub align_items: Option<Align>,
    pub align_self: Option<Align>,
    pub justify_content: Option<Justify>,
    pub z_index: Option<i32>,
    pub overflow: Option<Overflow>,
    pub pointer_events: Option<PointerEvents>,
    pub hit_shape: Option<HitShape>,
    pub visual_outset: Option<EdgesSpec>,

    // Surface properties
    pub background: Option<ColorSpec>,
    pub gradient: Option<GradientSpec>,
    pub border_width: Option<f32>,
    pub border_color: Option<ColorSpec>,
    pub radius: Option<RadiusSpec>,
    pub shadow: Option<ShadowSpec>,
    pub backdrop_blur: Option<f32>,
    pub opacity: Option<f32>,
    pub translate: Option<[f32; 2]>,
    pub scale: Option<f32>,
    pub filter: Option<FilterSpec>,
    pub blend: Option<BlendMode>,
    pub image: Option<String>,
    pub nine_slice: Option<NineSliceSpec>,
    pub mask_image: Option<String>,
    pub tint: Option<ColorSpec>,
    pub fit: Option<ImageFit>,
    pub shader: Option<String>,
    pub shader_params: Option<[f32; 4]>,

    // Typography
    pub color: Option<ColorSpec>,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub font_weight: Option<u16>,
    pub line_height: Option<f32>,
    pub text_align: Option<TextAlign>,
    pub text_shadow_color: Option<ColorSpec>,
    pub text_shadow_offset: Option<[f32; 2]>,

    // Controls & Animation
    pub accent_color: Option<ColorSpec>,
    pub track_color: Option<ColorSpec>,
    pub trail_color: Option<ColorSpec>,
    pub thumb_color: Option<ColorSpec>,
    pub track_image: Option<String>,
    pub fill_image: Option<String>,
    pub thumb_image: Option<String>,
    pub transition_ms: Option<f32>,
    pub anim: Option<AnimPreset>,
}

impl StylePatch {
    pub fn merge_from(&mut self, other: &Self) {
        macro_rules! take {
            ($($field:ident),* $(,)?) => {
                $(if other.$field.is_some() { self.$field = other.$field.clone(); })*
            };
        }
        take!(
            width,
            height,
            min_width,
            min_height,
            max_width,
            max_height,
            flex_grow,
            flex_shrink,
            flex_wrap,
            columns,
            gap,
            row_gap,
            col_gap,
            padding,
            margin,
            position,
            left,
            right,
            top,
            bottom,
            align_items,
            align_self,
            justify_content,
            z_index,
            overflow,
            pointer_events,
            hit_shape,
            visual_outset,
            background,
            gradient,
            border_width,
            border_color,
            radius,
            shadow,
            backdrop_blur,
            opacity,
            translate,
            scale,
            filter,
            blend,
            image,
            nine_slice,
            mask_image,
            tint,
            fit,
            shader,
            shader_params,
            color,
            font_family,
            font_size,
            font_weight,
            line_height,
            text_align,
            text_shadow_color,
            text_shadow_offset,
            accent_color,
            track_color,
            trail_color,
            thumb_color,
            track_image,
            fill_image,
            thumb_image,
            transition_ms,
            anim,
        );
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StateStyles {
    #[serde(default)]
    pub hover: Option<StylePatch>,
    #[serde(default)]
    pub active: Option<StylePatch>,
    #[serde(default)]
    pub focus: Option<StylePatch>,
    #[serde(default)]
    pub disabled: Option<StylePatch>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageAsset {
    pub path: String,
    /// Optional sub-rectangle [x, y, w, h] in pixels inside the source image.
    #[serde(default)]
    pub src_rect: Option<[f32; 4]>,
    #[serde(default)]
    pub nine_slice: Option<NineSliceSpec>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShaderAsset {
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub fonts: Vec<String>,
    #[serde(default)]
    pub default_font: Option<String>,
    #[serde(default)]
    pub tokens: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub images: BTreeMap<String, ImageAsset>,
    #[serde(default)]
    pub shaders: BTreeMap<String, ShaderAsset>,
    #[serde(default)]
    pub classes: BTreeMap<String, StylePatch>,
    #[serde(default)]
    pub class_states: BTreeMap<String, StateStyles>,
    #[serde(default)]
    pub class_layers: BTreeMap<String, Vec<PaintLayer>>,
    #[serde(default)]
    pub class_foreground_layers: BTreeMap<String, Vec<PaintLayer>>,
    #[serde(default)]
    pub components: BTreeMap<String, UiNode>,
    /// Font alias → candidate families (first installed wins), e.g. `kit-body` → [Noto Serif SC, Songti SC].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub font_stacks: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UiNode {
    pub id: String,
    #[serde(default)]
    pub kind: NodeKind,
    #[serde(default)]
    pub class: Option<String>,
    #[serde(default)]
    pub visible: Option<bool>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub style: StylePatch,
    #[serde(default)]
    pub states: StateStyles,
    #[serde(default)]
    pub layers: Vec<PaintLayer>,
    #[serde(default)]
    pub foreground_layers: Vec<PaintLayer>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub tooltip: Option<String>,
    #[serde(default)]
    pub multiline: bool,
    /// Control state & bounds (Slider, Switch, ProgressBar, TabBar).
    #[serde(default)]
    pub value: Option<f32>,
    #[serde(default)]
    pub min: Option<f32>,
    #[serde(default)]
    pub max: Option<f32>,
    #[serde(default)]
    pub step: Option<f32>,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub tabs: Vec<TabItem>,
    #[serde(default)]
    pub active_tab: Option<String>,
    /// Dynamic host data bindings (e.g. `bind_text: "hero.hp_label"`).
    #[serde(default)]
    pub bind_text: Option<String>,
    #[serde(default)]
    pub bind_visible: Option<String>,
    #[serde(default)]
    pub bind_width: Option<String>,
    #[serde(default)]
    pub bind_progress: Option<String>,
    #[serde(default)]
    pub bind_value: Option<String>,
    #[serde(default)]
    pub bind_checked: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub src_rect: Option<[f32; 4]>,
    #[serde(default)]
    pub action: Option<String>,
    /// Optional target node id to toggle visibility when clicked.
    #[serde(default)]
    pub toggle_target: Option<String>,
    #[serde(default)]
    pub viewport_scene: Option<String>,
    /// World-space anchor target id or normalized viewport coordinate [0..1, 0..1].
    #[serde(default)]
    pub world_anchor: Option<[f32; 2]>,
    /// Reusable component prefab instantiation (`use: "SpellCard"`, `props: { ... }`).
    #[serde(default, rename = "use")]
    pub use_component: Option<String>,
    #[serde(default)]
    pub props: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub children: Vec<UiNode>,
}

impl UiNode {
    pub fn class_names(&self) -> Vec<&str> {
        self.class
            .as_deref()
            .map(|c| c.split_whitespace().collect())
            .unwrap_or_default()
    }
    pub fn find(&self, id: &str) -> Option<&UiNode> {
        if self.id == id {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.find(id) {
                return Some(found);
            }
        }
        None
    }
    pub fn find_mut(&mut self, id: &str) -> Option<&mut UiNode> {
        if self.id == id {
            return Some(self);
        }
        for child in &mut self.children {
            if let Some(found) = child.find_mut(id) {
                return Some(found);
            }
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiDocument {
    #[serde(default = "default_schema_version")]
    pub schema_version: String,
    #[serde(default)]
    pub title: String,
    #[serde(default = "default_design_size")]
    pub design_size: [u32; 2],
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub components: BTreeMap<String, UiNode>,
    pub root: UiNode,
}

impl UiDocument {
    /// Expand all `"use": "<ComponentName>"` prefab instances using document + theme components.
    pub fn expand_components(&mut self, theme: &Theme) -> Result<()> {
        let mut catalog = theme.components.clone();
        for (k, v) in &self.components {
            catalog.insert(k.clone(), v.clone());
        }
        if catalog.is_empty() {
            return Ok(());
        }
        let expanded = expand_node(&self.root, &catalog, 0)?;
        self.root = expanded;
        Ok(())
    }
}

fn substitute_json(val: &serde_json::Value, props: &BTreeMap<String, serde_json::Value>) -> serde_json::Value {
    match val {
        serde_json::Value::String(s) => {
            if let Some(inner) = s.strip_prefix("{{").and_then(|t| t.strip_suffix("}}")) {
                let key = inner.trim();
                if let Some(rep) = props.get(key) {
                    return rep.clone();
                }
            }
            if !s.contains("{{") {
                return val.clone();
            }
            let mut out = s.clone();
            for (k, v) in props {
                let needle = format!("{{{{{k}}}}}");
                if out.contains(&needle) {
                    let rep = v
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string());
                    out = out.replace(&needle, &rep);
                }
            }
            serde_json::Value::String(out)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(|v| substitute_json(v, props)).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), substitute_json(v, props));
            }
            serde_json::Value::Object(out)
        }
        other => other.clone(),
    }
}

fn prefix_descendant_ids(node: &mut UiNode, prefix: &str, is_root: bool) {
    if !is_root {
        node.id = format!("{prefix}__{}", node.id);
    }
    for ch in &mut node.children {
        prefix_descendant_ids(ch, prefix, false);
    }
}

fn expand_node(
    node: &UiNode,
    catalog: &BTreeMap<String, UiNode>,
    depth: usize,
) -> Result<UiNode> {
    if depth > 16 {
        bail!("component expansion exceeded max depth (16) at node `{}`", node.id);
    }
    let mut current = if let Some(comp_name) = &node.use_component {
        let template = catalog
            .get(comp_name)
            .with_context(|| format!("unknown UI component `{comp_name}` referenced by `{}`", node.id))?;
        let raw = serde_json::to_value(template)?;
        let substituted = substitute_json(&raw, &node.props);
        let mut inst: UiNode = serde_json::from_value(substituted)
            .with_context(|| format!("failed to instantiate component `{comp_name}` at `{}`", node.id))?;
        inst.id = node.id.clone();
        prefix_descendant_ids(&mut inst, &node.id, true);
        // Merge instance-level overrides on top of component defaults
        if let Some(cls) = &node.class {
            inst.class = Some(match &inst.class {
                Some(base) => format!("{base} {cls}"),
                None => cls.clone(),
            });
        }
        if node.visible.is_some() {
            inst.visible = node.visible;
        }
        if node.disabled {
            inst.disabled = true;
        }
        inst.style.merge_from(&node.style);
        if node.text.is_some() {
            inst.text = node.text.clone();
        }
        if node.tooltip.is_some() {
            inst.tooltip = node.tooltip.clone();
        }
        if node.action.is_some() {
            inst.action = node.action.clone();
        }
        if node.toggle_target.is_some() {
            inst.toggle_target = node.toggle_target.clone();
        }
        if node.image.is_some() {
            inst.image = node.image.clone();
        }
        if node.src_rect.is_some() {
            inst.src_rect = node.src_rect;
        }
        if !node.children.is_empty() {
            inst.children.extend(node.children.clone());
        }
        inst.use_component = None;
        inst.props.clear();
        inst
    } else {
        node.clone()
    };

    let mut expanded_children = Vec::with_capacity(current.children.len());
    for ch in &current.children {
        expanded_children.push(expand_node(ch, catalog, depth + 1)?);
    }
    current.children = expanded_children;
    Ok(current)
}

fn default_schema_version() -> String {
    UI_SCHEMA_VERSION.into()
}
fn default_design_size() -> [u32; 2] {
    [1280, 720]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum UiPatch {
    SetText { id: String, text: String },
    SetVisible { id: String, visible: bool },
    SetDisabled { id: String, disabled: bool },
    SetImage { id: String, image: String },
    MergeStyle { id: String, style: StylePatch },
    AppendChild { parent_id: String, node: UiNode },
    RemoveNode { id: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SimulateStep {
    Hover { id: String },
    Click { id: String },
    Type { id: String, text: String },
    Submit { id: String },
    Scroll { id: String, delta_y: f32 },
    WaitMs { ms: f32 },
    Capture { name: String },
}

#[derive(Clone, Debug)]
pub struct ResolvedStyle {
    pub width: Dim,
    pub height: Dim,
    pub min_width: Dim,
    pub min_height: Dim,
    pub max_width: Dim,
    pub max_height: Dim,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_wrap: bool,
    pub columns: u16,
    pub row_gap: f32,
    pub col_gap: f32,
    pub padding: Edges,
    pub margin: Edges,
    pub position: PositionMode,
    pub left: Dim,
    pub right: Dim,
    pub top: Dim,
    pub bottom: Dim,
    pub align_items: Align,
    pub align_self: Option<Align>,
    pub justify_content: Justify,
    pub z_index: i32,
    pub overflow: Overflow,
    pub pointer_events: PointerEvents,
    pub hit_shape: HitShape,
    pub visual_outset: Edges,

    pub background: Option<Color>,
    pub gradient: Option<(Color, Color, f32)>,
    pub border_width: f32,
    pub border_color: Color,
    pub radius: Radius,
    pub shadow: Option<(Color, [f32; 2], f32, f32)>,
    pub backdrop_blur: f32,
    pub opacity: f32,
    pub translate: [f32; 2],
    pub scale: f32,
    pub filter: FilterSpec,
    pub blend: BlendMode,
    pub image: Option<String>,
    pub nine_slice: Option<NineSliceSpec>,
    pub mask_image: Option<String>,
    pub tint: Color,
    pub fit: ImageFit,
    pub shader: Option<String>,
    pub shader_params: [f32; 4],

    pub color: Color,
    pub font_family: Option<String>,
    pub font_size: f32,
    pub font_weight: u16,
    pub line_height: f32,
    pub text_align: TextAlign,
    pub text_shadow_color: Option<Color>,
    pub text_shadow_offset: [f32; 2],
    pub accent_color: Color,
    pub track_color: Color,
    pub trail_color: Color,
    pub thumb_color: Option<Color>,
    pub track_image: Option<String>,
    pub fill_image: Option<String>,
    pub thumb_image: Option<String>,
    pub transition_ms: f32,
    pub anim: AnimPreset,
}

impl ResolvedStyle {
    pub fn resolve(
        node: &UiNode,
        theme: &Theme,
        hovered: bool,
        active: bool,
        focused: bool,
        disabled: bool,
    ) -> Self {
        let mut merged = StylePatch::default();
        let mut state_merged = StateStyles::default();
        for cls in node.class_names() {
            if let Some(patch) = theme.classes.get(cls) {
                merged.merge_from(patch);
            }
            if let Some(st) = theme.class_states.get(cls) {
                if let Some(p) = &st.hover {
                    state_merged.hover.get_or_insert_with(Default::default).merge_from(p);
                }
                if let Some(p) = &st.active {
                    state_merged.active.get_or_insert_with(Default::default).merge_from(p);
                }
                if let Some(p) = &st.focus {
                    state_merged.focus.get_or_insert_with(Default::default).merge_from(p);
                }
                if let Some(p) = &st.disabled {
                    state_merged.disabled.get_or_insert_with(Default::default).merge_from(p);
                }
            }
        }
        merged.merge_from(&node.style);
        if let Some(p) = &node.states.hover {
            state_merged.hover.get_or_insert_with(Default::default).merge_from(p);
        }
        if let Some(p) = &node.states.active {
            state_merged.active.get_or_insert_with(Default::default).merge_from(p);
        }
        if let Some(p) = &node.states.focus {
            state_merged.focus.get_or_insert_with(Default::default).merge_from(p);
        }
        if let Some(p) = &node.states.disabled {
            state_merged.disabled.get_or_insert_with(Default::default).merge_from(p);
        }

        if disabled {
            if let Some(p) = &state_merged.disabled {
                merged.merge_from(p);
            }
        } else {
            if focused && let Some(p) = &state_merged.focus {
                merged.merge_from(p);
            }
            if hovered && let Some(p) = &state_merged.hover {
                merged.merge_from(p);
            }
            if active && let Some(p) = &state_merged.active {
                merged.merge_from(p);
            }
        }

        let t = &theme.tokens;
        let font_size = merged.font_size.unwrap_or(15.);
        let gap = merged.gap.unwrap_or(0.);
        let mut style = Self {
            width: merged.width.as_ref().map(DimSpec::resolve).unwrap_or(Dim::Auto),
            height: merged.height.as_ref().map(DimSpec::resolve).unwrap_or(Dim::Auto),
            min_width: merged.min_width.as_ref().map(DimSpec::resolve).unwrap_or(Dim::Auto),
            min_height: merged.min_height.as_ref().map(DimSpec::resolve).unwrap_or(Dim::Auto),
            max_width: merged.max_width.as_ref().map(DimSpec::resolve).unwrap_or(Dim::Auto),
            max_height: merged.max_height.as_ref().map(DimSpec::resolve).unwrap_or(Dim::Auto),
            flex_grow: merged.flex_grow.unwrap_or(0.),
            flex_shrink: merged.flex_shrink.unwrap_or(1.),
            flex_wrap: merged.flex_wrap.unwrap_or(false),
            columns: merged.columns.unwrap_or(4).max(1),
            row_gap: merged.row_gap.unwrap_or(gap),
            col_gap: merged.col_gap.unwrap_or(gap),
            padding: merged.padding.as_ref().map(EdgesSpec::resolve).unwrap_or(Edges::ZERO),
            margin: merged.margin.as_ref().map(EdgesSpec::resolve).unwrap_or(Edges::ZERO),
            position: merged.position.unwrap_or(PositionMode::Relative),
            left: merged.left.as_ref().map(DimSpec::resolve).unwrap_or(Dim::Auto),
            right: merged.right.as_ref().map(DimSpec::resolve).unwrap_or(Dim::Auto),
            top: merged.top.as_ref().map(DimSpec::resolve).unwrap_or(Dim::Auto),
            bottom: merged.bottom.as_ref().map(DimSpec::resolve).unwrap_or(Dim::Auto),
            align_items: merged.align_items.unwrap_or(match node.kind {
                NodeKind::Button | NodeKind::Input => Align::Center,
                _ => Align::Stretch,
            }),
            align_self: merged.align_self,
            justify_content: merged.justify_content.unwrap_or(match node.kind {
                NodeKind::Button => Justify::Center,
                _ => Justify::Start,
            }),
            z_index: merged.z_index.unwrap_or(0),
            overflow: merged.overflow.unwrap_or(match node.kind {
                NodeKind::Scroll => Overflow::Scroll,
                _ => Overflow::Visible,
            }),
            pointer_events: merged.pointer_events.unwrap_or(PointerEvents::Auto),
            hit_shape: merged.hit_shape.unwrap_or(HitShape::Rounded),
            visual_outset: merged
                .visual_outset
                .as_ref()
                .map(EdgesSpec::resolve)
                .unwrap_or(Edges::ZERO),
            background: merged.background.as_ref().map(|c| c.resolve(t)),
            gradient: merged
                .gradient
                .as_ref()
                .map(|g| (g.from.resolve(t), g.to.resolve(t), g.angle_deg)),
            border_width: merged.border_width.unwrap_or(0.),
            border_color: merged
                .border_color
                .as_ref()
                .map(|c| c.resolve(t))
                .unwrap_or(Color::TRANSPARENT),
            radius: merged.radius.as_ref().map(RadiusSpec::resolve).unwrap_or(Radius::ZERO),
            shadow: merged
                .shadow
                .as_ref()
                .map(|s| (s.color.resolve(t), s.offset, s.blur, s.spread)),
            backdrop_blur: merged.backdrop_blur.unwrap_or(0.).max(0.),
            opacity: merged.opacity.unwrap_or(1.).clamp(0., 1.),
            translate: merged.translate.unwrap_or([0., 0.]),
            scale: merged.scale.unwrap_or(1.),
            filter: merged.filter.unwrap_or_default(),
            blend: merged.blend.unwrap_or(BlendMode::Normal),
            image: merged.image,
            nine_slice: merged.nine_slice,
            mask_image: merged.mask_image,
            tint: merged.tint.as_ref().map(|c| c.resolve(t)).unwrap_or(Color::WHITE),
            fit: merged.fit.unwrap_or(ImageFit::Stretch),
            shader: merged.shader,
            shader_params: merged.shader_params.unwrap_or([0.; 4]),
            color: merged
                .color
                .as_ref()
                .map(|c| c.resolve(t))
                .unwrap_or(Color::rgba(0.95, 0.94, 0.90, 1.)),
            font_family: merged.font_family.or_else(|| theme.default_font.clone()),
            font_size,
            font_weight: merged.font_weight.unwrap_or(400),
            line_height: merged.line_height.unwrap_or(font_size * 1.35),
            text_align: merged.text_align.unwrap_or(TextAlign::Left),
            text_shadow_color: merged.text_shadow_color.as_ref().map(|c| c.resolve(t)),
            text_shadow_offset: merged.text_shadow_offset.unwrap_or([0., 1.]),
            accent_color: merged
                .accent_color
                .as_ref()
                .map(|c| c.resolve(t))
                .unwrap_or(Color::rgba(0.83, 0.69, 0.22, 1.)),
            track_color: merged
                .track_color
                .as_ref()
                .map(|c| c.resolve(t))
                .unwrap_or(Color::rgba(1., 1., 1., 0.14)),
            trail_color: merged
                .trail_color
                .as_ref()
                .map(|c| c.resolve(t))
                .unwrap_or(Color::rgba(0.95, 0.78, 0.35, 0.85)),
            thumb_color: merged.thumb_color.as_ref().map(|c| c.resolve(t)),
            track_image: merged.track_image,
            fill_image: merged.fill_image,
            thumb_image: merged.thumb_image,
            transition_ms: merged.transition_ms.unwrap_or(160.),
            anim: merged.anim.unwrap_or(AnimPreset::None),
        };

        // Built-in sensible state auto-derivation for buttons/inputs without explicit states
        if matches!(node.kind, NodeKind::Button) {
            if disabled && state_merged.disabled.is_none() {
                style.filter.grayscale = style.filter.grayscale.max(0.8);
                style.opacity *= 0.55;
            } else if active && state_merged.active.is_none() {
                style.filter.brightness *= 0.92;
                style.translate[1] += 1.;
            } else if hovered && state_merged.hover.is_none() {
                style.filter.brightness *= 1.12;
            }
        }
        style
    }
}

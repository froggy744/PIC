//! Quantised sources keep their historic processing. Scene2 stays in display-encoded
//! float through geometry, tone and compositing, then packs once for GTK or the encoder.
use super::*;

pub type Channels<T> = image::ImageBuffer<Rgba<T>, Vec<T>>;

pub trait RenderChannel: image::Primitive + Default + Send + Sync {
    fn to_byte_scale(self) -> f32;
    fn from_byte_scale(value: f32) -> Self;
}

impl RenderChannel for u8 {
    fn to_byte_scale(self) -> f32 {
        self as f32
    }
    fn from_byte_scale(value: f32) -> Self {
        value.round().clamp(0.0, 255.0) as u8
    }
}
impl RenderChannel for f32 {
    fn to_byte_scale(self) -> f32 {
        self * 255.0
    }
    fn from_byte_scale(value: f32) -> Self {
        super::float_tone::display_range(value / 255.0)
    }
}

#[derive(Clone)]
pub enum RenderFrame {
    Bytes(RgbaImage),
    Float(image::Rgba32FImage),
}

impl From<RgbaImage> for RenderFrame {
    fn from(image: RgbaImage) -> Self {
        Self::Bytes(image)
    }
}
impl From<image::Rgba32FImage> for RenderFrame {
    fn from(image: image::Rgba32FImage) -> Self {
        Self::Float(image)
    }
}
impl RenderFrame {
    pub fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Bytes(i) => i.dimensions(),
            Self::Float(i) => i.dimensions(),
        }
    }
    pub fn width(&self) -> u32 {
        self.dimensions().0
    }
    pub fn height(&self) -> u32 {
        self.dimensions().1
    }
    pub fn rotate(self, rotation: i32) -> Self {
        match self {
            Self::Bytes(i) => apply_library_rotation(i, rotation).into(),
            Self::Float(i) => apply_library_rotation(i, rotation).into(),
        }
    }
    pub fn geometry(self, recipe: &EditRecipe) -> Self {
        match self {
            Self::Bytes(i) => apply_geometry(i, recipe).into(),
            Self::Float(i) => apply_geometry(i, recipe).into(),
        }
    }
    pub fn tone(
        self,
        recipe: &EditRecipe,
        scale: f32,
        cancelled: impl Fn() -> bool,
    ) -> Option<Self> {
        match self {
            Self::Bytes(i) => apply_tone_scaled(i, recipe, scale, cancelled).map(Self::Bytes),
            Self::Float(i) => apply_float_tone_scaled(i, recipe, scale, cancelled).map(Self::Float),
        }
    }
    pub(super) fn fit(self, edge: u32) -> Self {
        match self {
            Self::Bytes(i) => super::super::export_batch::fit_max_edge(i, edge)
                .expect("valid dimensions")
                .into(),
            Self::Float(i) => image::DynamicImage::ImageRgba32F(i)
                .resize(edge, edge, image::imageops::FilterType::Lanczos3)
                .into_rgba32f()
                .into(),
        }
    }
    pub(super) fn overlays(self, recipe: &EditRecipe) -> Self {
        match self {
            Self::Bytes(i) => super::super::overlays::composite_overlays(i, recipe).into(),
            Self::Float(i) => super::super::overlays::composite_overlays(i, recipe).into(),
        }
    }
    #[cfg(test)]
    pub fn into_rgba32f(self) -> image::Rgba32FImage {
        match self {
            Self::Float(image) => image,
            Self::Bytes(image) => image::DynamicImage::ImageRgba8(image).into_rgba32f(),
        }
    }
    pub fn into_rgba8(self) -> RgbaImage {
        match self {
            Self::Bytes(i) => i,
            Self::Float(i) => {
                let (w, h) = i.dimensions();
                let bytes = i
                    .as_raw()
                    .par_iter()
                    .map(|&v| <u8 as RenderChannel>::from_byte_scale(v * 255.0))
                    .collect();
                RgbaImage::from_raw(w, h, bytes).expect("one output channel per input channel")
            }
        }
    }
}

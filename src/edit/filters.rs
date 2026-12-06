//! Instagram/Picasa-style one-tap filters.
//!
//! Each preset is a table of tuning constants run through one shared pipeline.
//! The pipeline is deliberately independent from the editor UI and renderer so
//! the look of each preset can be tuned without changing recipe plumbing.

use super::render::{ToneImage, ToneSample};
use image::Rgba;
#[cfg(test)]
use image::RgbaImage;
use rayon::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FilterPreset {
    #[default]
    None,
    Clarendon,
    Gingham,
    Juno,
    Lark,
    Valencia,
    Walden,
    PencilSketch,
    DisposableFilm,
    DigicamFlash,
    DreamGlow,
    Cinematic,
    GoldenHour,
    OldPhoto,
    Newspaper,
    Noir,
    Duotone,
    BleachBypass,
    InfraredBw,
    Kodachrome,
    FadedMatte,
    CoolNordic,
    CrossProcess,
    HighKey,
    LowKey,
    ClassicSilver,
    SplitTone,
    CopperGlow,
    RoseFade,
    PopColour,
    Twilight,
    Posterize,
    Solarize,
    NeonGradient,
    Wow,
}

impl FilterPreset {
    #[cfg(test)]
    pub const ALL: [FilterPreset; 34] = [
        FilterPreset::Clarendon,
        FilterPreset::Gingham,
        FilterPreset::Juno,
        FilterPreset::Lark,
        FilterPreset::Valencia,
        FilterPreset::Walden,
        Self::PencilSketch,
        Self::DisposableFilm,
        Self::DigicamFlash,
        Self::DreamGlow,
        Self::Cinematic,
        Self::GoldenHour,
        Self::OldPhoto,
        Self::Newspaper,
        Self::Noir,
        Self::Duotone,
        Self::BleachBypass,
        Self::InfraredBw,
        Self::Kodachrome,
        Self::FadedMatte,
        Self::CoolNordic,
        Self::CrossProcess,
        Self::HighKey,
        Self::LowKey,
        Self::ClassicSilver,
        Self::SplitTone,
        Self::CopperGlow,
        Self::RoseFade,
        Self::PopColour,
        Self::Twilight,
        Self::Posterize,
        Self::Solarize,
        Self::NeonGradient,
        Self::Wow,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FilterPreset::None => "None",
            FilterPreset::Clarendon => "Clarendon",
            FilterPreset::Gingham => "Gingham",
            FilterPreset::Juno => "Juno",
            FilterPreset::Lark => "Lark",
            FilterPreset::Valencia => "Valencia",
            FilterPreset::Walden => "Walden",
            Self::PencilSketch => "Pencil Sketch",
            Self::DisposableFilm => "Disposable",
            Self::DigicamFlash => "Digicam",
            Self::DreamGlow => "Dream Glow",
            Self::Cinematic => "Cinematic",
            Self::GoldenHour => "Golden Hour",
            Self::OldPhoto => "Old Photo",
            Self::Newspaper => "Newspaper",
            Self::Noir => "Noir",
            Self::Duotone => "Duotone",
            Self::BleachBypass => "Bleach",
            Self::InfraredBw => "Infrared B&W",
            Self::Kodachrome => "Kodachrome",
            Self::FadedMatte => "Faded Matte",
            Self::CoolNordic => "Cool Nordic",
            Self::CrossProcess => "Cross",
            Self::HighKey => "High-key",
            Self::LowKey => "Low-key",
            Self::ClassicSilver => "Classic Silver",
            Self::SplitTone => "Split Tone",
            Self::CopperGlow => "Copper Glow",
            Self::RoseFade => "Rose Fade",
            Self::PopColour => "Pop Colour",
            Self::Twilight => "Twilight",
            Self::Posterize => "Posterize",
            Self::Solarize => "Solarize",
            Self::NeonGradient => "Neon Gradient",
            Self::Wow => "Wow",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            FilterPreset::None => "none",
            FilterPreset::Clarendon => "clarendon",
            FilterPreset::Gingham => "gingham",
            FilterPreset::Juno => "juno",
            FilterPreset::Lark => "lark",
            FilterPreset::Valencia => "valencia",
            FilterPreset::Walden => "walden",
            Self::PencilSketch => "pencil_sketch",
            Self::DisposableFilm => "disposable_film",
            Self::DigicamFlash => "digicam_flash",
            Self::DreamGlow => "dream_glow",
            Self::Cinematic => "cinematic",
            Self::GoldenHour => "golden_hour",
            Self::OldPhoto => "old_photo",
            Self::Newspaper => "newspaper",
            Self::Noir => "noir",
            Self::Duotone => "duotone",
            Self::BleachBypass => "bleach_bypass",
            Self::InfraredBw => "infrared_bw",
            Self::Kodachrome => "kodachrome",
            Self::FadedMatte => "faded_matte",
            Self::CoolNordic => "cool_nordic",
            Self::CrossProcess => "cross_process",
            Self::HighKey => "high_key",
            Self::LowKey => "low_key",
            Self::ClassicSilver => "classic_silver",
            Self::SplitTone => "split_tone",
            Self::CopperGlow => "copper_glow",
            Self::RoseFade => "rose_fade",
            Self::PopColour => "pop_colour",
            Self::Twilight => "twilight",
            Self::Posterize => "posterize",
            Self::Solarize => "solarize",
            Self::NeonGradient => "neon_gradient",
            Self::Wow => "wow",
        }
    }

    pub fn decode(key: &str) -> Self {
        match key {
            "clarendon" => Self::Clarendon,
            "gingham" => Self::Gingham,
            "juno" => Self::Juno,
            "lark" => Self::Lark,
            "valencia" => Self::Valencia,
            "walden" => Self::Walden,
            "pencil_sketch" => Self::PencilSketch,
            "disposable_film" => Self::DisposableFilm,
            "digicam_flash" => Self::DigicamFlash,
            "dream_glow" => Self::DreamGlow,
            "cinematic" => Self::Cinematic,
            "golden_hour" => Self::GoldenHour,
            "old_photo" => Self::OldPhoto,
            "newspaper" => Self::Newspaper,
            "noir" => Self::Noir,
            "duotone" => Self::Duotone,
            "bleach_bypass" => Self::BleachBypass,
            "infrared_bw" => Self::InfraredBw,
            "kodachrome" => Self::Kodachrome,
            "faded_matte" => Self::FadedMatte,
            "cool_nordic" => Self::CoolNordic,
            "cross_process" => Self::CrossProcess,
            "high_key" => Self::HighKey,
            "low_key" => Self::LowKey,
            "classic_silver" => Self::ClassicSilver,
            "split_tone" => Self::SplitTone,
            "copper_glow" => Self::CopperGlow,
            "rose_fade" => Self::RoseFade,
            "pop_colour" => Self::PopColour,
            "twilight" => Self::Twilight,
            "posterize" => Self::Posterize,
            "solarize" => Self::Solarize,
            "neon_gradient" => Self::NeonGradient,
            "wow" => Self::Wow,
            _ => Self::None,
        }
    }
}

type Rgb = (f32, f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FilterParams {
    pub(crate) exposure: f32,
    pub(crate) shadow_lift: f32,
    pub(crate) tint: Rgb,
    pub(crate) shadow_tone: Rgb,
    pub(crate) highlight_tone: Rgb,
    pub(crate) split_strength: f32,
    pub(crate) saturation: f32,
    pub(crate) contrast: f32,
    pub(crate) vignette: f32,
}

pub(crate) fn params(preset: FilterPreset) -> FilterParams {
    match preset {
        FilterPreset::Clarendon => FilterParams {
            exposure: 1.05,
            shadow_lift: 0.02,
            tint: (0.99, 1.01, 1.04),
            shadow_tone: (0.85, 0.92, 1.05),
            highlight_tone: (1.02, 1.02, 1.00),
            split_strength: 0.35,
            saturation: 1.25,
            contrast: 0.20,
            vignette: 0.10,
        },
        FilterPreset::Gingham => FilterParams {
            exposure: 1.02,
            shadow_lift: 0.12,
            tint: (1.03, 1.00, 0.94),
            shadow_tone: (1.05, 1.00, 0.92),
            highlight_tone: (1.00, 0.99, 0.95),
            split_strength: 0.25,
            saturation: 0.85,
            contrast: -0.10,
            vignette: 0.12,
        },
        FilterPreset::Juno => FilterParams {
            exposure: 1.03,
            shadow_lift: 0.03,
            tint: (1.08, 1.00, 0.92),
            shadow_tone: (1.02, 0.95, 0.85),
            highlight_tone: (1.05, 1.00, 0.90),
            split_strength: 0.30,
            saturation: 1.30,
            contrast: 0.15,
            vignette: 0.18,
        },
        FilterPreset::Lark => FilterParams {
            exposure: 1.08,
            shadow_lift: 0.05,
            tint: (0.97, 1.00, 1.03),
            shadow_tone: (0.90, 0.97, 1.05),
            highlight_tone: (0.98, 1.00, 1.02),
            split_strength: 0.20,
            saturation: 0.90,
            contrast: 0.05,
            vignette: 0.08,
        },
        FilterPreset::Valencia => FilterParams {
            exposure: 1.06,
            shadow_lift: 0.10,
            tint: (1.10, 1.00, 0.92),
            shadow_tone: (1.05, 0.95, 0.95),
            highlight_tone: (1.08, 1.00, 0.90),
            split_strength: 0.30,
            saturation: 1.10,
            contrast: -0.05,
            vignette: 0.15,
        },
        FilterPreset::Walden => FilterParams {
            exposure: 1.12,
            shadow_lift: 0.08,
            tint: (1.05, 1.02, 0.85),
            shadow_tone: (1.00, 0.98, 0.90),
            highlight_tone: (1.05, 1.02, 0.85),
            split_strength: 0.25,
            saturation: 1.05,
            contrast: -0.08,
            vignette: 0.20,
        },
        FilterPreset::DisposableFilm => FilterParams {
            exposure: 1.04,
            shadow_lift: 0.065,
            tint: (1.05, 1.015, 0.93),
            saturation: 0.88,
            contrast: 0.12,
            vignette: 0.28,
            ..params(FilterPreset::None)
        },
        FilterPreset::DigicamFlash => FilterParams {
            exposure: 1.16,
            tint: (0.98, 1.01, 1.055),
            saturation: 1.17,
            contrast: 0.38,
            vignette: 0.22,
            ..params(FilterPreset::None)
        },
        FilterPreset::DreamGlow => FilterParams {
            exposure: 1.035,
            shadow_lift: 0.035,
            tint: (1.025, 0.99, 1.025),
            saturation: 0.84,
            contrast: -0.18,
            ..params(FilterPreset::None)
        },
        FilterPreset::Cinematic => FilterParams {
            exposure: 0.96,
            shadow_lift: 0.025,
            shadow_tone: (0.72, 1.06, 1.12),
            highlight_tone: (1.12, 1.025, 0.86),
            split_strength: 0.65,
            saturation: 0.85,
            contrast: 0.28,
            vignette: 0.18,
            ..params(FilterPreset::None)
        },
        FilterPreset::GoldenHour => FilterParams {
            exposure: 1.055,
            shadow_lift: 0.025,
            tint: (1.10, 1.025, 0.88),
            shadow_tone: (1.03, 0.96, 1.025),
            highlight_tone: (1.10, 1.025, 0.86),
            split_strength: 0.40,
            saturation: 1.08,
            contrast: 0.06,
            ..params(FilterPreset::None)
        },
        FilterPreset::OldPhoto => FilterParams {
            exposure: 1.04,
            shadow_lift: 0.09,
            tint: (1.10, 1.035, 0.88),
            shadow_tone: (1.03, 0.97, 0.83),
            highlight_tone: (1.08, 1.03, 0.89),
            split_strength: 0.42,
            saturation: 0.34,
            contrast: -0.20,
            vignette: 0.24,
        },
        FilterPreset::Noir => FilterParams {
            exposure: 1.02,
            saturation: 0.0,
            contrast: 0.78,
            vignette: 0.17,
            ..params(FilterPreset::None)
        },
        FilterPreset::BleachBypass => FilterParams {
            exposure: 1.015,
            tint: (1.015, 1.01, 0.99),
            saturation: 0.28,
            contrast: 0.65,
            vignette: 0.10,
            ..params(FilterPreset::None)
        },
        FilterPreset::Kodachrome => FilterParams {
            exposure: 1.02,
            tint: (1.07, 0.99, 1.04),
            saturation: 1.18,
            contrast: 0.18,
            ..params(FilterPreset::None)
        },
        FilterPreset::FadedMatte => FilterParams {
            shadow_lift: 0.14,
            saturation: 0.78,
            contrast: -0.12,
            ..params(FilterPreset::None)
        },
        FilterPreset::CoolNordic => FilterParams {
            tint: (0.94, 1.0, 1.08),
            shadow_tone: (0.86, 0.96, 1.12),
            split_strength: 0.35,
            saturation: 0.78,
            ..params(FilterPreset::None)
        },
        FilterPreset::CrossProcess => FilterParams {
            tint: (1.08, 1.04, 0.88),
            shadow_tone: (0.80, 1.08, 1.18),
            highlight_tone: (1.15, 1.03, 0.82),
            split_strength: 0.75,
            saturation: 1.15,
            contrast: 0.25,
            ..params(FilterPreset::None)
        },
        FilterPreset::HighKey => FilterParams {
            exposure: 1.20,
            shadow_lift: 0.08,
            saturation: 0.88,
            contrast: -0.12,
            ..params(FilterPreset::None)
        },
        FilterPreset::LowKey => FilterParams {
            exposure: 0.76,
            saturation: 0.90,
            contrast: 0.24,
            vignette: 0.12,
            ..params(FilterPreset::None)
        },
        FilterPreset::ClassicSilver => FilterParams {
            saturation: 0.0,
            contrast: 0.16,
            ..params(FilterPreset::None)
        },
        FilterPreset::SplitTone => FilterParams {
            shadow_tone: (0.78, 0.96, 1.14),
            highlight_tone: (1.12, 1.03, 0.88),
            split_strength: 0.55,
            saturation: 0.95,
            ..params(FilterPreset::None)
        },
        FilterPreset::CopperGlow => FilterParams {
            tint: (1.20, 0.98, 0.74),
            shadow_tone: (1.12, 0.91, 0.80),
            highlight_tone: (1.12, 1.04, 0.84),
            split_strength: 0.6,
            saturation: 0.72,
            contrast: 0.12,
            ..params(FilterPreset::None)
        },
        FilterPreset::RoseFade => FilterParams {
            exposure: 1.04,
            shadow_lift: 0.13,
            tint: (1.12, 0.94, 1.02),
            saturation: 0.72,
            contrast: -0.15,
            ..params(FilterPreset::None)
        },
        FilterPreset::PopColour => FilterParams {
            exposure: 1.03,
            tint: (1.06, 1.0, 1.06),
            saturation: 1.65,
            contrast: 0.38,
            ..params(FilterPreset::None)
        },
        FilterPreset::Twilight => FilterParams {
            exposure: 0.91,
            tint: (0.95, 0.94, 1.15),
            shadow_tone: (0.85, 0.84, 1.25),
            highlight_tone: (1.14, 0.92, 1.10),
            split_strength: 0.7,
            saturation: 1.12,
            contrast: 0.16,
            ..params(FilterPreset::None)
        },
        // Signature "wow factor" look: deep blacks, punchy contrast, vivid
        // colour and a teal-shadow/orange-highlight split tone.
        FilterPreset::Wow => FilterParams {
            exposure: 1.03,
            shadow_lift: 0.012,
            tint: (0.99, 1.0, 1.03),
            shadow_tone: (0.80, 0.94, 1.18),
            highlight_tone: (1.14, 1.03, 0.86),
            split_strength: 0.5,
            saturation: 1.50,
            contrast: 0.48,
            vignette: 0.14,
        },
        FilterPreset::None
        | FilterPreset::PencilSketch
        | FilterPreset::Newspaper
        | FilterPreset::Duotone
        | FilterPreset::InfraredBw
        | FilterPreset::Posterize
        | FilterPreset::Solarize
        | FilterPreset::NeonGradient => FilterParams {
            exposure: 1.0,
            shadow_lift: 0.0,
            tint: (1.0, 1.0, 1.0),
            shadow_tone: (1.0, 1.0, 1.0),
            highlight_tone: (1.0, 1.0, 1.0),
            split_strength: 0.0,
            saturation: 1.0,
            contrast: 0.0,
            vignette: 0.0,
        },
    }
}

#[cfg(test)]
pub fn apply_filter(image: &mut RgbaImage, preset: FilterPreset) {
    apply_filter_scaled(image, preset, 1.0);
}

/// Grain strength at `scale` output pixels per source pixel. Shrinking
/// averages about 1/scale² independent noise samples per output pixel, which
/// divides the noise by about 1/scale.
pub(crate) fn grain_scale(scale: f32) -> f32 {
    if scale >= 1.0 {
        1.0
    } else {
        scale
    }
}

/// [`apply_filter`] for pixels at `scale` output pixels per source pixel:
/// the looks' grain and Newspaper's dither are sized in source pixels.
pub(crate) fn apply_filter_scaled<T: ToneSample>(
    image: &mut ToneImage<T>,
    preset: FilterPreset,
    scale: f32,
) where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    if preset == FilterPreset::None {
        return;
    }
    if image.width() == 0 || image.height() == 0 {
        return;
    }
    if preset == FilterPreset::NeonGradient {
        for pixel in image.pixels_mut() {
            let y = (0.2126 * pixel[0].byte_scale()
                + 0.7152 * pixel[1].byte_scale()
                + 0.0722 * pixel[2].byte_scale())
                / 255.0;
            let (start, end, amount) = if y < 0.5 {
                ([10.0, 8.0, 55.0], [235.0, 20.0, 160.0], y * 2.0)
            } else {
                ([235.0, 20.0, 160.0], [255.0, 225.0, 100.0], (y - 0.5) * 2.0)
            };
            for channel in 0..3 {
                pixel[channel] =
                    T::from_byte_scale(start[channel] + (end[channel] - start[channel]) * amount);
            }
        }
        return;
    }
    if matches!(preset, FilterPreset::Posterize | FilterPreset::Solarize) {
        for pixel in image.pixels_mut() {
            for channel in &mut pixel.0[..3] {
                *channel = if preset == FilterPreset::Posterize {
                    T::from_unit((channel.unit() * 3.0).round() / 3.0)
                } else if channel.unit() >= 0.5 {
                    T::from_byte_scale(255.0 - channel.byte_scale())
                } else {
                    *channel
                };
            }
        }
        return;
    }
    if preset == FilterPreset::PencilSketch {
        apply_pencil_sketch(image);
        return;
    }
    if preset == FilterPreset::Newspaper {
        apply_newspaper(image, scale);
        return;
    }
    if preset == FilterPreset::Duotone || preset == FilterPreset::InfraredBw {
        image.pixels_mut().for_each(|pixel| {
            let r = pixel[0].unit();
            let g = pixel[1].unit();
            let b = pixel[2].unit();
            let colour = if preset == FilterPreset::Duotone {
                let y = contrast_curve(0.2126 * r + 0.7152 * g + 0.0722 * b, 0.25);
                [0.08 + 0.92 * y, 0.14 + 0.59 * y, 0.32 + 0.19 * y]
            } else {
                let y = contrast_curve((0.55 * r + 0.65 * g - 0.20 * b).clamp(0.0, 1.0), 0.65);
                [y, y, y]
            };
            for channel in 0..3 {
                pixel[channel] = T::from_unit(colour[channel]);
            }
        });
        return;
    }
    let p = params(preset);
    let (width, height) = image.dimensions();
    let cx = (width.max(1) - 1) as f32 * 0.5;
    let cy = (height.max(1) - 1) as f32 * 0.5;
    let max_dist = (cx * cx + cy * cy).sqrt().max(1.0);

    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let alpha = pixel[3];
        let mut r = pixel[0].unit();
        let mut g = pixel[1].unit();
        let mut b = pixel[2].unit();
        r *= p.exposure;
        g *= p.exposure;
        b *= p.exposure;
        r += p.shadow_lift * (1.0 - r);
        g += p.shadow_lift * (1.0 - g);
        b += p.shadow_lift * (1.0 - b);
        r *= p.tint.0;
        g *= p.tint.1;
        b *= p.tint.2;
        let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
        let shadow_weight = (1.0 - luma) * p.split_strength;
        let highlight_weight = luma * p.split_strength;
        r = r * (1.0 - shadow_weight) + r * p.shadow_tone.0 * shadow_weight;
        g = g * (1.0 - shadow_weight) + g * p.shadow_tone.1 * shadow_weight;
        b = b * (1.0 - shadow_weight) + b * p.shadow_tone.2 * shadow_weight;
        r = r * (1.0 - highlight_weight) + r * p.highlight_tone.0 * highlight_weight;
        g = g * (1.0 - highlight_weight) + g * p.highlight_tone.1 * highlight_weight;
        b = b * (1.0 - highlight_weight) + b * p.highlight_tone.2 * highlight_weight;
        let gray = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        r = gray + (r - gray) * p.saturation;
        g = gray + (g - gray) * p.saturation;
        b = gray + (b - gray) * p.saturation;
        r = contrast_curve(r, p.contrast);
        g = contrast_curve(g, p.contrast);
        b = contrast_curve(b, p.contrast);
        let dx = x as f32 - cx;
        let dy = y as f32 - cy;
        let falloff = 1.0 - p.vignette * ((dx * dx + dy * dy).sqrt() / max_dist).powi(2);
        r *= falloff;
        g *= falloff;
        b *= falloff;
        *pixel = Rgba([T::from_unit(r), T::from_unit(g), T::from_unit(b), alpha]);
    }
    match preset {
        FilterPreset::DisposableFilm => apply_grain(image, 0.035 * grain_scale(scale)),
        FilterPreset::DigicamFlash => apply_grain(image, 0.012 * grain_scale(scale)),
        FilterPreset::DreamGlow => apply_glow(image),
        FilterPreset::OldPhoto => apply_grain(image, 0.075 * grain_scale(scale)),
        _ => {}
    }
}

/// Colour-dodge sketch: local luminance differences form graphite strokes,
/// with a little original shading retained on the paper. Scale the blur with
/// the image so previews and exports have comparable stroke widths.
fn apply_pencil_sketch<T: ToneSample>(image: &mut ToneImage<T>)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let gray = image::ImageBuffer::from_fn(image.width(), image.height(), |x, y| {
        let p = image.get_pixel(x, y);
        let luma =
            0.2126 * p[0].byte_scale() + 0.7152 * p[1].byte_scale() + 0.0722 * p[2].byte_scale();
        // Transparent pixels represent paper, avoiding dark hidden-RGB halos.
        image::Luma([T::from_byte_scale(255.0 + (luma - 255.0) * p[3].unit())])
    });
    let sigma = (image.width().min(image.height()) as f32 * 0.004).max(0.8);
    let blurred = image::imageops::blur(&gray, sigma);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let value = gray.get_pixel(x, y)[0].unit();
        let local = blurred.get_pixel(x, y)[0].unit();
        let dodge = ((value + 0.015) / (local + 0.015)).min(1.0);
        let graphite = dodge.powf(3.0) * (0.88 + 0.12 * value);
        let shade = T::from_byte_scale(graphite * 255.0);
        pixel[0] = shade;
        pixel[1] = shade;
        pixel[2] = shade;
    }
}

/// Vintage press look: warm, lightly mottled newsprint with an ordered
/// 4x4 halftone screen. The Bayer pattern is deterministic for previews,
/// exports and repeated edits (no random noise or shifting frame-to-frame).
fn apply_newspaper<T: ToneSample>(image: &mut ToneImage<T>, scale: f32)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    // One output pixel covers 1/scale source pixels each way. Shrinking the
    // full-size screen averages its dots: over a whole 4×4 cell the ink share
    // is the number of thresholds the coverage passes. Blend towards that
    // average as the covered area grows from one source pixel to two (at
    // half size the shrink already blends neighbouring dots).
    let averaged_share = if scale >= 1.0 {
        0.0
    } else {
        (1.0 / scale - 1.0).clamp(0.0, 1.0)
    };
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        if pixel[3].byte_scale() == 0.0 {
            continue;
        }
        let gray = (0.2126 * pixel[0].byte_scale()
            + 0.7152 * pixel[1].byte_scale()
            + 0.0722 * pixel[2].byte_scale())
            / 255.0;
        let ink_coverage = (1.0 - gray).clamp(0.0, 1.0).powf(0.83);
        let threshold = (BAYER[(y % 4) as usize][(x % 4) as usize] as f32 + 0.5) / 16.0;
        let ink = ink_coverage >= threshold;
        let paper = [231_u8, 220, 196];
        let print = [36_u8, 34, 31];
        if averaged_share <= 0.0 {
            for c in 0..3 {
                pixel[c] = T::from_byte_scale(if ink { print[c] } else { paper[c] } as f32);
            }
            continue;
        }
        let dot = if ink { 1.0 } else { 0.0 };
        let cell = (ink_coverage * 16.0 + 0.5).floor().clamp(0.0, 16.0) / 16.0;
        let share = dot + (cell - dot) * averaged_share;
        for c in 0..3 {
            pixel[c] =
                T::from_byte_scale(paper[c] as f32 + (print[c] as f32 - paper[c] as f32) * share);
        }
    }
}

/// Fixed coordinate noise keeps redraws deterministic (no preview flicker).
pub(crate) fn apply_grain<T: ToneSample>(image: &mut ToneImage<T>, strength: f32)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let row_bytes = image.width() as usize * 4;
    image
        .as_mut()
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, row)| {
            let y = y as u32;
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                let x = x as u32;
                let mut hash = x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263) ^ 0x9e3779b9;
                hash = (hash ^ (hash >> 13)).wrapping_mul(1274126177);
                hash ^= hash >> 16;
                let noise = ((hash & 65535) as f32 / 65535.0 - 0.5) * strength * 255.0;
                for channel in 0..3 {
                    pixel[channel] = T::from_byte_scale(pixel[channel].byte_scale() + noise);
                }
            }
        });
}

fn apply_glow<T: ToneSample>(image: &mut ToneImage<T>)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let highlights = image::ImageBuffer::from_fn(image.width(), image.height(), |x, y| {
        let p = image.get_pixel(x, y);
        let luma =
            (0.2126 * p[0].byte_scale() + 0.7152 * p[1].byte_scale() + 0.0722 * p[2].byte_scale())
                / 255.0;
        image::Luma([T::from_byte_scale(
            ((luma - 0.55) / 0.45).clamp(0.0, 1.0) * p[3].byte_scale(),
        )])
    });
    let sigma = (image.width().min(image.height()) as f32 * 0.008).max(0.8);
    let bloom = image::imageops::blur(&highlights, sigma);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let glow = bloom.get_pixel(x, y)[0].unit() * 0.45;
        for channel in 0..3 {
            let original = pixel[channel].byte_scale();
            pixel[channel] = T::from_byte_scale(original + (255.0 - original) * glow);
        }
    }
}

fn contrast_curve(value: f32, contrast: f32) -> f32 {
    let x = value.clamp(0.0, 1.0);
    let amount = contrast.clamp(-1.0, 1.0) * 0.55;
    (x + amount * 4.0 * (x - 0.5) * x * (1.0 - x)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neon_gradient_maps_shadows_and_highlights_and_preserves_alpha() {
        let preset = FilterPreset::decode("neon_gradient");
        assert_ne!(preset, FilterPreset::None);
        let mut image = RgbaImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                Rgba([0, 0, 0, 127])
            } else {
                Rgba([255, 255, 255, 200])
            }
        });
        apply_filter(&mut image, preset);
        assert_eq!(image.get_pixel(0, 0).0, [10, 8, 55, 127]);
        assert_eq!(image.get_pixel(1, 0).0, [255, 225, 100, 200]);
    }

    #[test]
    fn creative_effects_transform_channels_and_preserve_alpha() {
        let source = RgbaImage::from_pixel(1, 1, Rgba([50, 130, 230, 123]));
        let mut poster = source.clone();
        let preset = FilterPreset::decode("posterize");
        assert!(FilterPreset::ALL.contains(&preset));
        apply_filter(&mut poster, preset);
        assert_eq!(poster.get_pixel(0, 0).0, [85, 170, 255, 123]);
        let mut solar = source.clone();
        let preset = FilterPreset::decode("solarize");
        assert!(FilterPreset::ALL.contains(&preset));
        apply_filter(&mut solar, preset);
        assert_eq!(solar.get_pixel(0, 0).0, [50, 125, 25, 123]);
    }

    #[test]
    fn artistic_presets_are_available() {
        assert_eq!(FilterPreset::Kodachrome.label(), "Kodachrome");
        for key in ["copper_glow", "rose_fade", "pop_colour", "twilight"] {
            let preset = FilterPreset::decode(key);
            assert_ne!(preset, FilterPreset::None, "missing {key}");
            assert!(FilterPreset::ALL.contains(&preset));
            assert_eq!(preset.key(), key);
        }
    }

    #[test]
    fn photographic_presets_are_available_and_silver_is_neutral() {
        for key in [
            "kodachrome",
            "faded_matte",
            "cool_nordic",
            "cross_process",
            "high_key",
            "low_key",
            "classic_silver",
            "split_tone",
        ] {
            let preset = FilterPreset::decode(key);
            assert_ne!(preset, FilterPreset::None, "missing {key}");
            assert!(FilterPreset::ALL.contains(&preset));
            assert_eq!(preset.key(), key);
        }
        let mut image = RgbaImage::from_pixel(1, 1, Rgba([170, 100, 50, 123]));
        apply_filter(&mut image, FilterPreset::decode("classic_silver"));
        let p = image.get_pixel(0, 0);
        assert!(p[0] == p[1] && p[1] == p[2]);
        assert_eq!(p[3], 123);
    }

    #[test]
    fn newspaper_and_old_photo_are_distinct_and_deterministic() {
        let source = RgbaImage::from_fn(32, 32, |x, y| {
            Rgba([(x * 6) as u8, (y * 6) as u8, 140, 177])
        });
        let mut newspaper = source.clone();
        let mut newspaper_again = source.clone();
        apply_filter(&mut newspaper, FilterPreset::Newspaper);
        apply_filter(&mut newspaper_again, FilterPreset::Newspaper);
        assert_eq!(newspaper.as_raw(), newspaper_again.as_raw());
        assert_ne!(newspaper.as_raw(), source.as_raw());
        assert!(newspaper.pixels().all(|p| p[3] == 177));
        let mut vintage = source.clone();
        apply_filter(&mut vintage, FilterPreset::OldPhoto);
        assert_ne!(vintage.as_raw(), source.as_raw());
        assert_ne!(vintage.as_raw(), newspaper.as_raw());
        for preset in [FilterPreset::Newspaper, FilterPreset::OldPhoto] {
            assert_eq!(FilterPreset::decode(preset.key()), preset);
        }
    }

    #[test]
    fn wow_preset_is_available_vivid_and_distinct() {
        let preset = FilterPreset::decode("wow");
        assert_eq!(preset, FilterPreset::Wow);
        assert_eq!(preset.label(), "Wow");
        assert_eq!(preset.key(), "wow");
        assert!(FilterPreset::ALL.contains(&preset));

        // A mid-tone colour photo must gain punch: wider channel spread and
        // deeper darks than the original (the "wow factor" signature).
        let source = RgbaImage::from_fn(16, 16, |x, y| {
            Rgba([90 + (x * 3) as u8, 110 + (y * 2) as u8, 140, 255])
        });
        let mut wow = source.clone();
        apply_filter(&mut wow, preset);
        assert_ne!(wow.as_raw(), source.as_raw());
        let chroma = |image: &RgbaImage| {
            image
                .pixels()
                .map(|p| {
                    let max = p[0].max(p[1]).max(p[2]) as i32;
                    let min = p[0].min(p[1]).min(p[2]) as i32;
                    max - min
                })
                .sum::<i32>()
        };
        assert!(chroma(&wow) > chroma(&source), "Wow must intensify colour");
        let source_dark_luma = source.pixels().map(|p| p[0] as i32).sum::<i32>();
        let wow_dark_luma = wow.pixels().map(|p| p[0] as i32).sum::<i32>();
        assert!(
            wow_dark_luma < source_dark_luma,
            "Wow must deepen red-channel darks"
        );
    }

    #[test]
    fn none_preset_is_a_no_op() {
        let mut image = RgbaImage::from_pixel(4, 4, Rgba([120, 130, 140, 255]));
        let before = image.clone();
        apply_filter(&mut image, FilterPreset::None);
        assert_eq!(image.as_raw(), before.as_raw());
    }

    #[test]
    fn every_named_preset_changes_the_image() {
        for preset in FilterPreset::ALL {
            let mut image = RgbaImage::from_pixel(6, 6, Rgba([120, 130, 140, 255]));
            let before = image.clone();
            apply_filter(&mut image, preset);
            assert_ne!(image.as_raw(), before.as_raw(), "{preset:?} did nothing");
        }
    }

    #[test]
    fn new_presets_have_distinct_tonal_treatments() {
        let source = RgbaImage::from_fn(3, 1, |x, _| match x {
            0 => Rgba([30, 140, 30, 255]),
            1 => Rgba([30, 30, 140, 255]),
            _ => Rgba([170, 115, 80, 255]),
        });
        let mut noir = source.clone();
        apply_filter(&mut noir, FilterPreset::Noir);
        assert!(noir.pixels().all(|p| p[0] == p[1] && p[1] == p[2]));

        let mut infrared = source.clone();
        apply_filter(&mut infrared, FilterPreset::InfraredBw);
        assert!(infrared.get_pixel(0, 0)[0] > infrared.get_pixel(1, 0)[0] + 60);
        assert!(infrared.pixels().all(|p| p[0] == p[1] && p[1] == p[2]));

        let mut duotone = source.clone();
        apply_filter(&mut duotone, FilterPreset::Duotone);
        assert!(duotone.get_pixel(1, 0)[2] > duotone.get_pixel(1, 0)[1]);
        assert!(duotone.get_pixel(2, 0)[0] > duotone.get_pixel(2, 0)[2]);

        let mut bleach = source.clone();
        apply_filter(&mut bleach, FilterPreset::BleachBypass);
        let original_chroma = source.get_pixel(2, 0)[0] - source.get_pixel(2, 0)[2];
        let bleach_chroma = bleach.get_pixel(2, 0)[0].abs_diff(bleach.get_pixel(2, 0)[2]);
        assert!(bleach_chroma < original_chroma / 2);
    }

    #[test]
    fn alpha_is_preserved() {
        for preset in FilterPreset::ALL {
            let mut image =
                RgbaImage::from_fn(8, 8, |x, y| Rgba([10, 200, 90, (x * 31 + y) as u8]));
            let before = image.clone();
            apply_filter(&mut image, preset);
            assert!(
                image
                    .pixels()
                    .zip(before.pixels())
                    .all(|(a, b)| a[3] == b[3]),
                "{preset:?}"
            );
        }
    }

    #[test]
    fn pencil_draws_dark_edges_on_light_paper() {
        let mut image = RgbaImage::from_fn(64, 64, |x, _| {
            let v = if x < 32 { 60 } else { 210 };
            Rgba([v, v, v, 255])
        });
        apply_filter(&mut image, FilterPreset::PencilSketch);
        assert!(image.pixels().all(|p| p[0] == p[1] && p[1] == p[2]));
        assert!(
            image.get_pixel(8, 32)[0] > 220,
            "flat areas should look like paper"
        );
        assert!(
            image.get_pixel(31, 32)[0] + 40 < image.get_pixel(8, 32)[0],
            "boundary should form a pencil stroke"
        );
    }

    #[test]
    fn glow_spreads_highlights_into_neighbouring_pixels() {
        let mut image = RgbaImage::from_fn(64, 64, |x, y| {
            let v = if (28..36).contains(&x) && (28..36).contains(&y) {
                255
            } else {
                30
            };
            Rgba([v, v, v, 255])
        });
        apply_filter(&mut image, FilterPreset::DreamGlow);
        assert!(image.get_pixel(27, 32)[0] > image.get_pixel(8, 32)[0]);
    }

    #[test]
    fn presets_are_distinct_deterministic_and_persist_through_recipes() {
        let source = RgbaImage::from_fn(32, 32, |x, y| {
            Rgba([(x * 8) as u8, (y * 8) as u8, ((x + y) * 4) as u8, 255])
        });
        let mut outputs = Vec::new();
        for preset in FilterPreset::ALL {
            let recipe = crate::edit::EditRecipe {
                filter: preset,
                ..Default::default()
            };
            let saved = crate::edit::EditRecipe::decode(&recipe.encode());
            assert_eq!(saved.filter, preset);
            let output = crate::edit::render::apply_recipe(source.clone(), &saved);
            assert_eq!(
                output,
                crate::edit::render::apply_recipe(source.clone(), &saved)
            );
            assert!(!outputs.contains(&output), "duplicate look: {preset:?}");
            outputs.push(output);
        }
    }

    #[test]
    fn presets_handle_empty_and_single_pixel_images() {
        for preset in FilterPreset::ALL {
            for (width, height) in [(0, 0), (0, 2), (1, 1), (1, 8), (8, 1)] {
                let mut image = RgbaImage::from_pixel(width, height, Rgba([80, 120, 160, 255]));
                apply_filter(&mut image, preset);
                assert_eq!(image.dimensions(), (width, height));
            }
        }
    }

    #[test]
    fn key_round_trips_through_decode() {
        for preset in FilterPreset::ALL {
            assert_eq!(FilterPreset::decode(preset.key()), preset);
        }
        assert_eq!(
            FilterPreset::decode("not-a-real-filter"),
            FilterPreset::None
        );
    }
}

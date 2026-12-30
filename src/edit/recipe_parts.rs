//! **Recipe parts**: which settings of an edit belong together. Everything
//! that carries only some of an edit (a preset, Paste, the Original view,
//! Reset adjustments, the photo proxy) names the parts it takes; no caller
//! lists fields.
//!
//! Every field of `EditRecipe` is in exactly one part: the table below does
//! not compile with one missing or named twice, so a new setting cannot
//! silently become part of a preset.

use super::model::EditRecipe;

macro_rules! parts {
    ($($(#[$about:meta])* $part:ident { $($field:ident),* $(,)? })*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Part {
            $($(#[$about])* $part,)*
        }

        impl Part {
            fn copy(self, from: &EditRecipe, to: &mut EditRecipe) {
                let EditRecipe { $($($field,)*)* } = from;
                match self {
                    $(Self::$part => { $(to.$field = $field.clone();)* })*
                }
            }
        }
    };
}

parts! {
    Geometry { crop, straighten, perspective }
    /// Image overlays and text: what Paste Text & Overlays Only carries.
    Layers { overlays, text_layers }
    Drawings { drawings }
    /// How bright and how warm the photo was taken: a preset has it only on
    /// request.
    Light { exposure, temperature, tint }
    /// The Tools tab but for `Light`.
    Tools {
        contrast, highlights, shadows, whites, blacks, fill_light, curves,
        saturation, vibrance, mixer, grading,
        sharpen, smooth, colour_noise, raw_noise,
        texture, clarity, dehaze, grain, vignette,
    }
    QuickFixes {
        auto_contrast, auto_color, auto_brightness, auto_enhance,
        legacy_auto_enhance,
    }
    /// The Filters tab.
    Look { filter, filter_amount, black_white, sepia }
    RawProcess { raw_process }
    AreaTone { area_tone }
}

/// What a preset always carries.
pub const STYLE: [Part; 3] = [Part::Tools, Part::QuickFixes, Part::Look];

/// What is painted on the photo.
pub const PAINTED: [Part; 2] = [Part::Layers, Part::Drawings];

impl EditRecipe {
    /// Replace `parts` with those of `other`.
    pub fn take(&mut self, parts: &[Part], other: &EditRecipe) {
        for part in parts {
            part.copy(other, self);
        }
    }

    /// Put `parts` back to neutral.
    pub fn clear(&mut self, parts: &[Part]) {
        self.take(parts, &EditRecipe::default());
    }

    /// This edit on a photo that may not be a RAW: only a RAW has the stage
    /// that draws RAW Noise Reduction and the area tone.
    pub fn for_photo(mut self, is_raw: bool) -> Self {
        if !is_raw {
            self.raw_noise = 0.0;
            self.area_tone = None;
        }
        self
    }
}

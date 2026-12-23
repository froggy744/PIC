//! Adjustments: the Tools tab's sliders, each described once in the list at
//! the bottom. Everything that has to name every slider follows that list:
//! storage in the recipe (`EditRecipe::decode`, `encode`), "is it neutral"
//! (`tone::is_neutral`), Reset adjustments, the panel's sections, and the
//! values and uniforms the GPU gets.
//!
//! What a slider does to the photo is not here: that is the CPU kernel
//! (`render::apply_tone_scaled`) and the GLSL kernel (`live_gpu`).
//!
//! A new slider is one entry here, its field in `EditRecipe`, and its maths
//! in the two kernels.

use super::model::EditRecipe;

/// A heading of the Tools tab, in the order the panel shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Light,
    Colour,
    Detail,
    Presence,
    Effects,
}

impl Section {
    pub const ALL: [Self; 5] = [
        Self::Light,
        Self::Colour,
        Self::Detail,
        Self::Presence,
        Self::Effects,
    ];

    pub fn heading(self) -> &'static str {
        match self {
            Self::Light => "LIGHT",
            Self::Colour => "COLOUR",
            Self::Detail => "DETAIL",
            Self::Presence => "PRESENCE",
            Self::Effects => "EFFECTS",
        }
    }

    /// The library setting that remembers whether the section is open.
    pub fn setting(self) -> &'static str {
        match self {
            Self::Light => "editor-section-light",
            Self::Colour => "editor-section-colour",
            Self::Detail => "editor-section-detail",
            Self::Presence => "editor-section-presence",
            Self::Effects => "editor-section-effects",
        }
    }

    /// The section's sliders, in panel order.
    pub fn adjustments(self) -> Vec<&'static Adjustment> {
        ALL.iter()
            .filter(|adjustment| adjustment.section == self)
            .collect()
    }
}

/// One slider. Its neutral value is always 0.
pub struct Adjustment {
    /// The name in stored recipes. Never change it: saved edits use it.
    pub key: &'static str,
    pub label: &'static str,
    pub section: Section,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub get: fn(&EditRecipe) -> f32,
    pub set: fn(&mut EditRecipe, f32),
}

pub fn by_key(key: &str) -> Option<&'static Adjustment> {
    ALL.iter().find(|adjustment| adjustment.key == key)
}

/// Put every slider back to neutral. Nothing else in the recipe changes.
pub fn reset(recipe: &mut EditRecipe) {
    for adjustment in &ALL {
        (adjustment.set)(recipe, 0.0);
    }
}

macro_rules! adjustments {
    ($($section:ident {
        $($field:ident: $key:literal, $label:literal, $uniform:literal,
            $min:literal..$max:literal, step $step:literal;)*
    })*) => {
        /// Every slider, section by section in panel order.
        pub static ALL: [Adjustment; UNIFORMS.len()] = [$($(Adjustment {
            key: $key,
            label: $label,
            section: Section::$section,
            min: $min,
            max: $max,
            step: $step,
            get: |recipe| recipe.$field,
            set: |recipe, value| recipe.$field = value,
        },)*)*];

        /// The GLSL uniform of each slider, in the order of [`ALL`].
        pub const UNIFORMS: &[&str] = &[$($($uniform,)*)*];

        /// Every slider's value on its own, small enough to copy per frame.
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct Values {
            $($(pub $field: f32,)*)*
        }

        impl Values {
            pub fn of(recipe: &EditRecipe) -> Self {
                Self { $($($field: recipe.$field,)*)* }
            }

            /// Each uniform with its value.
            pub fn uniforms(&self) -> [(&'static str, f32); UNIFORMS.len()] {
                [$($(($uniform, self.$field),)*)*]
            }
        }
    };
}

adjustments! {
    Light {
        exposure: "exposure", "Exposure", "uExposure", -2.0..2.0, step 0.05;
        contrast: "contrast", "Contrast", "uContrast", -1.0..1.0, step 0.02;
        highlights: "highlights", "Highlights", "uHighlights", -1.0..1.0, step 0.02;
        shadows: "shadows", "Shadows", "uShadows", -1.0..1.0, step 0.02;
        whites: "whites", "Whites", "uWhites", -1.0..1.0, step 0.02;
        blacks: "blacks", "Blacks", "uBlacks", -1.0..1.0, step 0.02;
        fill_light: "fill", "Fill Light", "uFillLight", -1.0..1.0, step 0.02;
    }
    Colour {
        saturation: "sat", "Saturation", "uSaturation", -1.0..1.0, step 0.02;
        vibrance: "vibrance", "Vibrance", "uVibrance", -1.0..1.0, step 0.02;
        temperature: "temp", "Warmth", "uTemperature", -1.0..1.0, step 0.02;
        tint: "tint", "Tint", "uTint", -1.0..1.0, step 0.02;
    }
    Detail {
        sharpen: "sharpen", "Sharpen", "uSharpen", 0.0..1.0, step 0.02;
        smooth: "smooth", "Noise Reduction", "uSmooth", 0.0..1.0, step 0.02;
        colour_noise: "colournoise", "Colour Noise Reduction", "uColourNoise", 0.0..1.0, step 0.02;
        raw_noise: "rawnoise", "RAW Noise Reduction", "uRawNoise", 0.0..1.0, step 0.02;
    }
    Presence {
        texture: "texture", "Texture", "uTexture", -1.0..1.0, step 0.02;
        clarity: "clarity", "Clarity", "uClarity", -1.0..1.0, step 0.02;
        dehaze: "dehaze", "Dehaze", "uDehaze", -1.0..1.0, step 0.02;
    }
    Effects {
        grain: "grain", "Grain", "uGrain", 0.0..1.0, step 0.02;
        vignette: "vignette", "Vignette", "uVignette", -1.0..1.0, step 0.02;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every slider at its own value, so that two swapped ones show.
    fn all_on() -> EditRecipe {
        let mut recipe = EditRecipe::default();
        for (index, adjustment) in ALL.iter().enumerate() {
            (adjustment.set)(&mut recipe, 0.05 * (index + 1) as f32);
        }
        recipe
    }

    #[test]
    fn every_slider_is_saved_counts_as_an_edit_and_resets() {
        for adjustment in &ALL {
            let key = adjustment.key;
            for value in [adjustment.min as f32, adjustment.max as f32] {
                if value == 0.0 {
                    continue;
                }
                let mut recipe = EditRecipe::default();
                (adjustment.set)(&mut recipe, value);
                assert!(!recipe.is_default(), "{key} is an edit");
                let saved = EditRecipe::decode_for_photo(&recipe.encode(), false);
                assert_eq!(saved, recipe, "{key} is saved");
                let beyond = EditRecipe::decode(&format!("v=1|{key}={}", value * 9.0));
                assert_eq!((adjustment.get)(&beyond), value, "{key} stays in range");
            }
        }
        let mut recipe = all_on();
        recipe.crop.left = 0.1;
        recipe.sepia = true;
        reset(&mut recipe);
        assert_eq!(Values::of(&recipe), Values::default());
        assert!(recipe.sepia && recipe.crop.left == 0.1, "only the sliders");
    }

    /// The text of an edit saved by v1.0.8. Thumbnails and saved photos are
    /// recognised by this text, so it must not change.
    #[test]
    fn an_edit_from_before_the_list_keeps_its_text() {
        let text = "v=1|crop=0.00000,0.00000,1.00000,1.00000|straighten=0.0000|exposure=-1.2500|contrast=0.1000|fill=0.1200|highlights=-0.1400|shadows=0.1600|whites=0.1800|blacks=-0.2000|temp=0.2200|tint=-0.2400|sat=0.2600|vibrance=0.2800|autocontrast=0|autocolor=1|autobrightness=0|autoenhance=0|bw=0|sepia=0|filter=none|filteramount=1.0000|sharpen=0.3000|clarity=-0.3200|smooth=0.3400|grain=0.3600|vignette=-0.3800";
        let recipe = EditRecipe::decode(text);
        assert_eq!((recipe.exposure, recipe.fill_light), (-1.25, 0.12));
        assert_eq!((recipe.temperature, recipe.saturation), (0.22, 0.26));
        assert_eq!((recipe.smooth, recipe.clarity), (0.34, -0.32));
        assert_eq!(recipe.encode(), text);
    }

    #[test]
    fn each_uniform_carries_its_own_slider() {
        let values = Values::of(&all_on()).uniforms();
        for (adjustment, (uniform, value)) in ALL.iter().zip(values) {
            assert_eq!(value, (adjustment.get)(&all_on()), "{uniform}");
        }
        assert!(values.contains(&("uVignette", all_on().vignette)));
    }
}

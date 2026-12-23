//! **Look**: the one tile chosen in the Filters tab. A photo has one at a time:
//! a filter, B&W, Sepia, or none of them (Original).

use super::filters::{FilterPreset, FilterSection};
use super::model::EditRecipe;
use super::recipe_parts::Part;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Original,
    Filter(FilterPreset),
    BlackWhite,
    Sepia,
}

impl Look {
    /// The picker: each heading with its looks.
    pub fn sections() -> Vec<(&'static str, Vec<Self>)> {
        let filters = |section| {
            FilterPreset::in_section(section)
                .iter()
                .map(|&filter| Self::Filter(filter))
        };
        vec![
            ("ORIGINAL", vec![Self::Original]),
            ("COLOUR", filters(FilterSection::Colour).collect()),
            (
                "FILM & VINTAGE",
                filters(FilterSection::Film).chain([Self::Sepia]).collect(),
            ),
            (
                "BLACK & WHITE",
                std::iter::once(Self::BlackWhite)
                    .chain(filters(FilterSection::BlackWhite))
                    .collect(),
            ),
            ("CREATIVE", filters(FilterSection::Creative).collect()),
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Filter(filter) => filter.label(),
            Self::BlackWhite => "B&W",
            Self::Sepia => "Sepia",
        }
    }

    /// Replace `recipe`'s look with this one, at full strength.
    pub fn put_on(self, recipe: &mut EditRecipe) {
        recipe.clear(&[Part::Look]);
        match self {
            Self::Original => {}
            Self::Filter(filter) => recipe.filter = filter,
            Self::BlackWhite => recipe.black_white = true,
            Self::Sepia => recipe.sepia = true,
        }
    }

    /// Whether `recipe` has this look. An edit saved by an old version can
    /// have a filter and B&W or Sepia together: then both are on.
    pub fn is_on(self, recipe: &EditRecipe) -> bool {
        match self {
            Self::Original => {
                recipe.filter == FilterPreset::None && !recipe.black_white && !recipe.sepia
            }
            Self::Filter(filter) => recipe.filter == filter,
            Self::BlackWhite => recipe.black_white,
            Self::Sepia => recipe.sepia,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Look> {
        let sections = Look::sections().into_iter();
        sections.flat_map(|(_, looks)| looks).collect()
    }

    #[test]
    fn choosing_a_look_replaces_the_one_before_at_full_strength_and_nothing_else() {
        let mut recipe = EditRecipe {
            exposure: 0.4,
            auto_brightness: true,
            filter_amount: 0.2,
            ..Default::default()
        };
        for look in all() {
            look.put_on(&mut recipe);
            let on: Vec<Look> = all().into_iter().filter(|l| l.is_on(&recipe)).collect();
            assert_eq!(on, [look], "one at a time");
            assert_eq!(recipe.filter_amount, 1.0);
            recipe.filter_amount = 0.2;
        }
        assert!(recipe.auto_brightness && recipe.exposure == 0.4);
    }

    #[test]
    fn the_picker_shows_each_look_once_and_leaves_out_the_retired_ones() {
        let looks = all();
        assert_eq!(looks[0], Look::Original);
        assert!(looks.contains(&Look::Filter(FilterPreset::Wow)));
        for (index, look) in looks.iter().enumerate() {
            assert!(!looks[..index].contains(look), "duplicate {look:?}");
        }
        for &retired in FilterPreset::in_section(FilterSection::Saved) {
            assert!(!looks.contains(&Look::Filter(retired)));
            assert_eq!(FilterPreset::decode(retired.key()), retired);
        }
        assert_eq!(looks.len(), 27);
    }
}

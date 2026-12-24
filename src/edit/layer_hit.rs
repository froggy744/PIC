// Editor fragment included by editor.rs. Which layer lies under a point of
// the photo: the one answer for the Text, Overlays and Draw tabs.

/// One layer over the photo, by its place in the recipe's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    Text(usize),
    Image(usize),
}

impl Layer {
    /// Its rectangle in photo coordinates; None when it is not shown.
    fn rect(self, recipe: &EditRecipe, photo: (i32, i32)) -> Option<super::model::NormRect> {
        let (width, height) = (photo.0.max(1) as f32, photo.1.max(1) as f32);
        match self {
            Self::Text(index) => {
                let text = recipe.text_layers.get(index).filter(|text| text.visible)?;
                text_norm_rect(text, width, height)
            }
            Self::Image(index) => {
                let image = recipe.overlays.get(index).filter(|image| image.visible)?;
                overlay_norm_rect(image, width, height)
            }
        }
    }

    fn anchor(self, recipe: &EditRecipe) -> OverlayAnchor {
        match self {
            Self::Text(index) => recipe.text_layers.get(index).map(|text| text.anchor),
            Self::Image(index) => recipe.overlays.get(index).map(|image| image.anchor),
        }
        .unwrap_or(OverlayAnchor::Center)
    }
}

/// The topmost text at `point`, else the topmost image. Both may reach
/// outside the photo, so the point may too.
fn layer_at(recipe: &EditRecipe, photo: (i32, i32), point: (f64, f64)) -> Option<Layer> {
    let texts = (0..recipe.text_layers.len()).rev().map(Layer::Text);
    let images = (0..recipe.overlays.len()).rev().map(Layer::Image);
    texts.chain(images).find(|layer| {
        layer.rect(recipe, photo).is_some_and(|rect| {
            point.0 >= f64::from(rect.left)
                && point.0 <= f64::from(rect.left + rect.width)
                && point.1 >= f64::from(rect.top)
                && point.1 <= f64::from(rect.top + rect.height)
        })
    })
}

/// The topmost drawing at `point`.
fn drawing_at(recipe: &EditRecipe, point: (f32, f32)) -> Option<usize> {
    recipe
        .drawings
        .iter()
        .rposition(|drawing| annotation_hit(drawing, point))
}

/// Where the item at `index` went when a list of `old` became `new` by one
/// insertion or removal (also Undo's). None when it was removed; of equal
/// items, one that is left.
fn followed_index(old: &[String], new: &[String], index: usize) -> Option<usize> {
    if index >= old.len() {
        // Chosen after the list grew.
        return (index < new.len()).then_some(index);
    }
    let same_start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if index < same_start {
        return Some(index);
    }
    let same_end = (old.iter().rev())
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let from_end = old.len() - index;
    (from_end <= same_end).then(|| new.len() - from_end)
}

#[cfg(test)]
mod layer_hit_tests {
    use super::*;

    #[test]
    fn a_selected_image_is_followed_through_adding_and_removing() {
        let list = |names: &str| names.chars().map(String::from).collect::<Vec<_>>();
        for (old, new, index, expected) in [
            ("abc", "abc", 1, Some(1)),
            ("abc", "bc", 2, Some(1)), // one below it went
            ("abc", "bc", 0, None),
            ("bc", "abc", 0, Some(1)), // Undo brought it back
            ("ab", "abc", 2, Some(2)), // the one just added
            ("ab", "a", 0, Some(0)),
            ("ab", "", 1, None),
            ("xaa", "xa", 2, Some(1)), // one of two copies went: the other
        ] {
            assert_eq!(
                followed_index(&list(old), &list(new), index),
                expected,
                "{index} of {old} in {new}"
            );
        }
    }

    #[test]
    fn the_topmost_shown_text_is_hit() {
        let mut recipe = EditRecipe {
            text_layers: vec![TextLayerSpec::new_default(), TextLayerSpec::new_default()],
            ..EditRecipe::default()
        };
        let middle = (0.5, 0.5);
        assert_eq!(layer_at(&recipe, (600, 400), middle), Some(Layer::Text(1)));
        recipe.text_layers[1].visible = false;
        assert_eq!(layer_at(&recipe, (600, 400), middle), Some(Layer::Text(0)));
        assert_eq!(layer_at(&recipe, (600, 400), (0.02, 0.02)), None);
    }
}

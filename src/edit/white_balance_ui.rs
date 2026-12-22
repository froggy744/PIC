// Editor fragment included by editor.rs: the white balance picker at the top
// of the COLOUR section. It sets Warmth and Tint.

const PICK_WHITE: &str = "Pick white balance";

fn white_balance_button() -> gtk::ToggleButton {
    pick_button(
        PICK_WHITE,
        "Click something in the photo that should be grey or white",
    )
}

/// `set` gets the Warmth and Tint that make a clicked spot neutral.
fn connect_white_balance(
    button: &gtk::ToggleButton,
    canvas: &CanvasPick,
    proxy: &ProxyFeed,
    set: impl Fn(f32, f32) + 'static,
) {
    let (loupe, proxy, set) = (canvas.loupe.clone(), proxy.clone(), Rc::new(set));
    let picker = move |point: PickPoint| {
        let (loupe, feed, set) = (loupe.clone(), proxy.clone(), set.clone());
        proxy.colour_at(PickStage::WhiteBalance, point.at, move |rgb| {
            let problem = super::white_balance::unusable(rgb);
            // Equal values are neutral.
            let [r, g, b] = rgb.map(|level| (level * 100.0).round() as i32);
            let values = format!("R {r}  G {g}  B {b}");
            loupe.show_colour(rgb, problem.unwrap_or(&values));
            if point.clicked && problem.is_none() {
                let again = feed.clone();
                feed.neutral_at(point.at, move |warmth, tint| {
                    set(warmth, tint);
                    // The same spot again, now corrected.
                    again.colour_at(PickStage::WhiteBalance, point.at, move |rgb| {
                        let [r, g, b] = rgb.map(|level| (level * 100.0).round() as i32);
                        loupe.show_colour(rgb, &format!("R {r}  G {g}  B {b}"));
                    });
                });
            }
        });
    };
    canvas.connect(button, PICK_WHITE, "Picking white balance", picker);
}

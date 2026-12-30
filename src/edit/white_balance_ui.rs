// Editor fragment included by editor.rs: Auto and Pick beside the white
// balance heading of the Colour tab. Both set Warmth and Tint.

struct WhiteBalanceButtons {
    /// Holds both buttons.
    root: gtk::Box,
    auto: gtk::Button,
    pick: gtk::ToggleButton,
}

impl WhiteBalanceButtons {
    fn new() -> Self {
        let auto = gtk::Button::with_label("Auto");
        editor_neutral_button(&auto);
        auto.add_css_class("editor-heading-button");
        auto.set_tooltip_text(Some(
            "Set Warmth and Tint from the grey and white parts of the photo",
        ));
        auto.update_property(&[gtk::accessible::Property::Label("Auto white balance")]);
        let pick = white_balance_button();
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        root.append(&auto);
        root.append(&pick);
        Self { root, auto, pick }
    }
}

/// `set` gets the Warmth and Tint that suit the light of the photo, `tell`
/// why nothing changes.
fn connect_auto_white_balance(
    button: &gtk::Button,
    proxy: &ProxyFeed,
    set: impl Fn(f32, f32) + 'static,
    tell: impl Fn(&str) + 'static,
) {
    use super::white_balance::Automatic;
    let (proxy, set, tell) = (proxy.clone(), Rc::new(set), Rc::new(tell));
    let busy = Rc::new(Cell::new(false));
    button.connect_clicked(move |_| {
        if busy.get() {
            return;
        }
        let now = |proxy: &ProxyFeed| {
            let (recipe, _) = proxy.on_screen()?;
            Some((recipe.temperature, recipe.tint))
        };
        let before = now(&proxy);
        let (feed, set, tell) = (proxy.clone(), set.clone(), tell.clone());
        let measuring = busy.clone();
        let asked = proxy.auto_white_balance(move |found| {
            measuring.set(false);
            // The user moved a slider in the meantime: that one counts.
            if now(&feed) != before {
                return;
            }
            match found {
                Some(Automatic::Found(warmth, tint)) if before == Some((warmth, tint)) => {
                    tell("The white balance is already right");
                }
                Some(Automatic::Found(warmth, tint)) => set(warmth, tint),
                Some(Automatic::NothingGrey) => {
                    tell("Auto found nothing grey or white to go by. Try Pick.");
                }
                None => tell("Auto white balance could not read the photo"),
            }
        });
        busy.set(asked);
    });
}

fn white_balance_button() -> gtk::ToggleButton {
    pick_button(
        "Pick white balance",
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
    canvas.connect(button, picker);
}

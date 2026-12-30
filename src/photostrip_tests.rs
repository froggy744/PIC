use super::*;

fn layout(ratios: &[f64]) -> StripLayout {
    StripLayout::new(64.0, ratios.iter().copied())
}

#[test]
fn thumbnails_keep_their_shape_and_never_overlap() {
    let strip = layout(&[1.5, 0.75, 20.0]);
    assert_eq!(strip.cells, [(8.0, 96.0), (110.0, 48.0), (164.0, 256.0)]);
    assert_eq!(strip.total, 164.0 + 256.0 + PADDING);

    // A photo wider than its cell is shown whole, not cropped.
    let cell = graphene::Rect::new(0.0, 8.0, 256.0, 64.0);
    let shown = contain(cell, 2000.0, 100.0);
    assert_eq!((shown.width(), shown.height()), (256.0, 12.8));
}

#[test]
fn a_click_finds_the_thumbnail_under_it() {
    let strip = layout(&[1.5, 0.75]);
    for (x, expected) in [
        (0.0, None),
        (8.0, Some(0)),
        (103.9, Some(0)),
        (105.0, None),
        (110.0, Some(1)),
        (157.9, Some(1)),
        (160.0, None),
    ] {
        assert_eq!(strip.at(x), expected, "x={x}");
    }
    assert_eq!(layout(&[]).at(10.0), None);
}

#[test]
fn only_the_thumbnails_on_screen_are_drawn() {
    let strip = layout(&vec![1.0; 5000]);
    let on_screen = strip.between(70_000.0, 71_000.0);
    // Photo 999 still shows its last 2 px.
    assert_eq!(on_screen, 999..1015);
    assert_eq!(strip.between(0.0, 1_000_000.0), 0..5000);
    assert!(layout(&[]).between(0.0, 1000.0).is_empty());
}

#[test]
fn the_current_photo_lands_in_the_middle_within_the_ends() {
    let strip = layout(&vec![1.0; 100]);
    let page = 900.0;
    assert_eq!(strip.scroll_to(0, page), 0.0);
    assert_eq!(strip.cells[50].0 + 32.0 - strip.scroll_to(50, page), 450.0);
    assert_eq!(strip.scroll_to(99, page), strip.total - page);
    // Fewer photos than fit, one photo and none do not scroll.
    assert_eq!(layout(&[1.0; 3]).scroll_to(2, page), 0.0);
    assert_eq!(layout(&[1.0]).scroll_to(0, page), 0.0);
    assert_eq!(layout(&[]).scroll_to(0, page), 0.0);
}

#[test]
fn a_thin_photo_gets_smaller_corners_not_a_pill() {
    let radius = |width, height| {
        let frame = graphene::Rect::new(0.0, 0.0, width, height);
        fitting_radius(&frame, 12.0)
    };
    assert_eq!(radius(96.0, 64.0), 12.0, "a normal photo keeps the theme's");
    assert_eq!(radius(30.0, 64.0), 6.0);
    assert_eq!(radius(15.0, 64.0), 3.0);
    assert_eq!(radius(256.0, 15.0), 3.0, "a flat panorama too");
}

#[test]
fn quick_steps_make_one_movement() {
    let frame = 1.0 / 60.0;
    let mut strip = Spring::at(0.0);
    // A key held down: another photo, 100 px on, every third frame.
    let mut moved = Vec::new();
    for index in 0..60 {
        let before = strip.value;
        strip.step(100.0 * f64::from(index / 3 + 1), frame, FOLLOW);
        moved.push(strip.value - before);
    }
    // Up to speed, each frame moves about as far as the one before it.
    for pair in moved[30..].windows(2) {
        assert!((pair[1] / pair[0] - 1.0).abs() < 0.35, "{moved:?}");
    }
    // Released, it arrives without going past.
    let frames = (0..60)
        .take_while(|_| {
            assert!(strip.value <= 2000.0);
            !strip.step(2000.0, frame, FOLLOW)
        })
        .count();
    assert!(frames < 45, "{frames} frames");
    assert_eq!(strip.value, 2000.0);
}

#[test]
fn the_mark_follows_the_pointer_and_fades() {
    let frame = 1.0 / 60.0;
    let mut pointed = Pointed::default();
    assert!(!pointed.step(None, frame, true), "nothing to do");
    assert!(pointed.step(Some(3), 0.0, true), "starts to fade in");
    assert_eq!(pointed.level(3), 0.0);
    for _ in 0..6 {
        pointed.step(Some(3), frame, true);
    }
    let halfway = pointed.level(3);
    assert!(halfway > 0.1 && halfway < 0.95, "{halfway}");
    // On to the next photo: one goes while the other comes.
    pointed.step(Some(4), frame, true);
    assert!(pointed.level(3) > 0.0 && pointed.level(4) > 0.0);
    let frames = (0..90).take_while(|_| pointed.step(Some(4), frame, true));
    assert!(frames.count() < 45);
    assert_eq!((pointed.level(3), pointed.level(4)), (0.0, 1.0));
    // Reduced motion: at once.
    assert!(!pointed.step(None, 0.0, false));
    assert_eq!(pointed.level(4), 0.0);
}

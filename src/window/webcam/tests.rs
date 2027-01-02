use super::*;

#[test]
fn each_photo_gets_a_file_of_its_own() {
    let folder = std::env::temp_dir().join(glib::uuid_string_random());
    let picture = image::RgbImage::from_pixel(64, 48, image::Rgb([200, 30, 30]));
    let first = save(&picture, &folder).unwrap();
    let second = save(&picture, &folder).unwrap();
    assert_ne!(first, second);
    let saved = image::open(&second).unwrap().to_rgb8();
    assert_eq!(saved.dimensions(), (64, 48));
    assert!(saved.get_pixel(20, 20).0[0] > 190, "its colours are kept");
    assert_eq!(
        std::fs::read_dir(&folder).unwrap().count(),
        2,
        "no leftovers"
    );
    std::fs::remove_dir_all(folder).unwrap();
}

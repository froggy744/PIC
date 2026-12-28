//! Candidate 45 gate A1: RAW output on every surface stays byte-identical to
//! a recorded baseline (issue #282, `docs/architecture/raw-development-45.md`).
//!
//! The inputs (`golden-inputs.txt`) and recorded hashes (`golden.tsv`) are
//! committed in `scripts/raw-fixtures/`, keyed by file name. The photos live
//! outside the repository in `PIC_RAW_FIXTURES` (see that folder's README).
//! `PIC_RAW_GOLDEN_RECORD=1` rewrites `golden.tsv`: only for an owner-approved
//! Legacy1 change, never to make a failure pass.

use crate::edit::render;
use crate::thumbnail::{self, SourceProvenance};

/// A representative edit: display-referred tone, WB, colour and detail.
const SAMPLE_RECIPE: &str =
    "v=1|exposure=0.3000|contrast=0.2000|temp=0.2000|tint=-0.1000|sat=0.1000|sharpen=0.3000";

fn hash(image: &image::RgbaImage, provenance: &SourceProvenance) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&image.width().to_le_bytes());
    hasher.update(&image.height().to_le_bytes());
    hasher.update(image.as_raw());
    let source = if provenance.is_camera_jpeg_fallback() {
        "camera_jpeg"
    } else {
        "decoded"
    };
    format!(
        "{}x{}\t{source}\t{}",
        image.width(),
        image.height(),
        &hasher.finalize().to_hex()[..32]
    )
}

/// Every surface a RAW reaches today, as `(surface, result)` lines.
fn surfaces(path: &str) -> Vec<(String, String)> {
    let bytes = std::fs::read(path).expect("read RAW");
    let (width, height) = thumbnail::dimensions(path, &bytes).expect("RAW dimensions");
    let mut lines = Vec::new();
    let mut record =
        |name: String,
         started: std::time::Instant,
         result: anyhow::Result<(image::RgbaImage, SourceProvenance)>| {
            let value = match result {
                Ok((image, provenance)) => hash(&image, &provenance),
                Err(error) => format!("error\t{}", error.to_string().replace(['\t', '\n'], " ")),
            };
            eprintln!(
                "RAW_GOLDEN {path} {name} {} ms",
                started.elapsed().as_millis()
            );
            lines.push((name, value));
        };
    let started = std::time::Instant::now();
    record(
        "viewer_fit".into(),
        started,
        thumbnail::decode_for_viewer_sourced(path, 1920, 1080),
    );
    // The editor asks for the photo's own size (its stored, oriented
    // dimensions), which for every decoder means native pixels.
    let started = std::time::Instant::now();
    record(
        "native_and_editor_base".into(),
        started,
        render::decode_base_for_viewer_sourced(path, 0, u32::MAX, u32::MAX),
    );
    // "v=1" is a stored, untouched Legacy1 edit. The empty recipe (an
    // unedited photo) takes the process for new edits, Scene2 since 45.7,
    // so it no longer belongs to this gate (owner decision 2026-12-06).
    for (recipe_name, recipe) in [("neutral", "v=1"), ("sample", SAMPLE_RECIPE)] {
        for (size_name, max_edge) in [("full", 0), ("1600", 1600)] {
            let started = std::time::Instant::now();
            record(
                format!("export_{size_name}_{recipe_name}"),
                started,
                render::render_for_export_sourced(
                    path,
                    0,
                    recipe,
                    width as i64,
                    height as i64,
                    max_edge,
                ),
            );
        }
    }
    lines
}

#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn raw_renders_match_the_recorded_baseline() {
    let fixtures = std::path::PathBuf::from(
        std::env::var("PIC_RAW_FIXTURES").expect("set PIC_RAW_FIXTURES to the fixture folder"),
    );
    let golden_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/raw-fixtures");
    let inputs = std::fs::read_to_string(golden_dir.join("golden-inputs.txt")).unwrap();
    let mut actual = String::new();
    for name in inputs
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let path = fixtures.join(name);
        assert!(
            path.exists(),
            "missing fixture {} (run scripts/raw-fixtures/fetch.py)",
            path.display()
        );
        for (surface, value) in surfaces(&path.to_string_lossy()) {
            actual.push_str(&format!("{name}\t{surface}\t{value}\n"));
        }
    }
    let golden = golden_dir.join("golden.tsv");
    if std::env::var_os("PIC_RAW_GOLDEN_RECORD").is_some() {
        std::fs::write(&golden, &actual).unwrap();
        eprintln!("RAW_GOLDEN recorded {}", golden.display());
        return;
    }
    let expected = std::fs::read_to_string(&golden).expect("recorded baseline");
    assert_eq!(
        expected.lines().count(),
        actual.lines().count(),
        "same inputs"
    );
    let differences: Vec<String> = expected
        .lines()
        .zip(actual.lines())
        .filter(|(e, a)| e != a)
        .map(|(e, a)| format!("expected {e}\n  actual {a}"))
        .collect();
    assert!(
        differences.is_empty(),
        "{} differences:\n{}",
        differences.len(),
        differences.join("\n")
    );
}

fn fixture(name: &str) -> String {
    std::path::PathBuf::from(
        std::env::var("PIC_RAW_FIXTURES").expect("set PIC_RAW_FIXTURES to the fixture folder"),
    )
    .join(name)
    .to_string_lossy()
    .into_owned()
}

fn export_1600(path: &str, recipe: &str) -> (image::RgbaImage, SourceProvenance) {
    let bytes = std::fs::read(path).expect("read RAW");
    let (width, height) = thumbnail::dimensions(path, &bytes).expect("RAW dimensions");
    render::render_for_export_sourced(path, 0, recipe, width as i64, height as i64, 1600)
        .expect("export")
}

/// Median scene-linear luminance and mean R/B of an 8-bit sRGB image.
fn linear_median_and_warmth(image: &image::RgbaImage) -> (f32, f32) {
    let linear = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let mut luminance: Vec<f32> = image
        .pixels()
        .map(|p| 0.2126 * linear(p[0]) + 0.7152 * linear(p[1]) + 0.0722 * linear(p[2]))
        .collect();
    luminance.sort_unstable_by(f32::total_cmp);
    let (r, b) = image.pixels().fold((0.0f64, 0.0f64), |(r, b), p| {
        (r + f64::from(p[0]), b + f64::from(p[2]))
    });
    (luminance[luminance.len() / 2], (r / b.max(1.0)) as f32)
}

/// 45.5 step b: a Scene2 recipe's Exposure and Temperature act on the sensor
/// data (scene-linear) and are not applied a second time by the display
/// stages; a Legacy1 recipe keeps today's display-referred meaning.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn a_scene2_export_develops_the_raw_settings_once() {
    let path = fixture("private/DSC_1255.NEF");
    let (base, provenance) = export_1600(&path, "v=1|rawproc=2");
    assert!(!provenance.is_camera_jpeg_fallback());
    let (brighter, _) = export_1600(&path, "v=1|exposure=1.0000|rawproc=2");
    let (legacy, _) = export_1600(&path, "v=1|exposure=1.0000");
    assert!(
        brighter.as_raw() != legacy.as_raw(),
        "Scene2 is another process"
    );
    let (base_median, base_warmth) = linear_median_and_warmth(&base);
    let (brighter_median, _) = linear_median_and_warmth(&brighter);
    // +1 EV doubles scene light; the look's shoulder may take a little off.
    // Applied again on encoded values it would be about 4.6×.
    let ratio = brighter_median / base_median;
    assert!(
        (1.5..=2.6).contains(&ratio),
        "+1 EV gave {ratio}× the mid-tone light"
    );
    let (warmer, _) = export_1600(&path, "v=1|temp=0.5000|rawproc=2");
    let (_, warmer_warmth) = linear_median_and_warmth(&warmer);
    assert!(
        warmer_warmth > base_warmth * 1.05,
        "{warmer_warmth} vs {base_warmth}"
    );
}

/// 45.5 step b: the editor's base of a Scene2 RAW already carries the RAW
/// stage, so the display stages get the recipe without it; at native size
/// it is the same picture a full-size export makes.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn a_scene2_edit_base_is_the_export_before_the_display_stages() {
    let path = fixture("private/DSC_1255.NEF");
    let encoded = "v=1|exposure=0.5000|temp=0.3000|rawproc=2";
    let recipe = crate::edit::model::EditRecipe::decode(encoded);
    let base = render::decode_edit_base(&path, 0, &recipe, u32::MAX, u32::MAX).expect("base");
    assert!(base.raw_stage_applied);
    let display = base.display_recipe(&recipe);
    assert_eq!((display.exposure, display.temperature), (0.0, 0.0));
    let bytes = std::fs::read(&path).expect("read RAW");
    let (width, height) = thumbnail::dimensions(&path, &bytes).expect("RAW dimensions");
    let (export, _) =
        render::render_for_export_sourced(&path, 0, encoded, width as i64, height as i64, 0)
            .expect("export");
    assert_eq!(base.image.dimensions(), export.dimensions());
    assert!(
        base.image.clone().into_rgba8().as_raw() == export.as_raw(),
        "editor base and export differ"
    );
}

/// 45.6, gate A12: every brand's sensor data develops at native size
/// through Scene2 (not its embedded preview), for the editor and 1:1.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn every_camera_develops_at_native_size_through_scene2() {
    let recipe = crate::edit::model::EditRecipe {
        raw_process: crate::develop::RawProcess::Scene2,
        ..Default::default()
    };
    for (name, long_edge) in [
        ("Canon_EOS_6D.CR2", 5472),
        ("Canon_EOS_RP.CR3", 6240),
        ("Sony_ILCE-7M3.ARW", 6000),
        ("Fujifilm_X-T3.RAF", 6240),
        ("Ricoh_GR_III.DNG", 6000),
        ("Panasonic_DC-G9.RW2", 5184),
    ] {
        let path = fixture(name);
        let base = render::decode_edit_base(&path, 0, &recipe, u32::MAX, u32::MAX)
            .unwrap_or_else(|error| panic!("{name}: {error:#}"));
        assert!(base.raw_stage_applied, "{name}");
        let (width, height) = base.image.dimensions();
        eprintln!("A12 {name} {width}x{height}");
        assert!(
            width.max(height) + 64 >= long_edge,
            "{name}: {width}x{height} is not the sensor's native size"
        );
        let viewer = thumbnail::decode_scene2_for_viewer_float(
            &path,
            &recipe.scene2_settings(true).unwrap(),
            false,
            u32::MAX,
            u32::MAX,
            crate::develop::DevelopIntent::Foreground,
            &|| false,
        )
        .unwrap()
        .expect("1:1 develops the sensor");
        assert!(
            viewer == base.image.clone().into_rgba32f(),
            "{name}: 1:1 and the editor differ"
        );
    }
}

#[test]
#[ignore = "requires PIC_TEST_REMOTE_RAW and PIC_TEST_EDIT_RECIPE for a supported Scene2 RAW"]
fn edited_remote_raw_fit_matches_editor() {
    let path = std::env::var("PIC_TEST_REMOTE_RAW").unwrap();
    assert!(path.contains("://"));
    let recipe = crate::edit::EditRecipe::decode(&std::env::var("PIC_TEST_EDIT_RECIPE").unwrap());
    assert!(!recipe.is_default());
    let settings = recipe.scene2_settings(true).unwrap();
    let (width, height) = (1465, 974);
    let fit = |edited| {
        thumbnail::decode_scene2_for_viewer_float(&path, &settings, edited, width, height, crate::develop::DevelopIntent::Foreground, &|| {
            false
        })
        .unwrap()
    };
    assert!(fit(false).is_none(), "keep the unedited camera preview");
    let _guard = crate::full_resolution::FullResolutionUse::acquire();
    let frame = fit(true).expect("edited remote Fit must develop the sensor");
    let viewer = render::apply_recipe(frame, &recipe.display_stage());
    let editor = render::render_for_viewer(&path, 0, &recipe, width, height).unwrap();
    assert!(viewer == editor, "Fit and editor pixels differ");
    // Synthetic cache fingerprint, as the original is a URI.
    check_gallery_fit_and_editor(path, 1, recipe);
}

/// 45.6: the viewer keeps the camera JPEG while it covers the request (no
/// engine call at Fit, A3) and develops the sensor once it does not.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn the_viewer_develops_scene2_only_where_the_camera_jpeg_falls_short() {
    let settings = crate::develop::Scene2Settings::default();
    // Z 5: a full-size camera JPEG covers a 1920×1080 Fit.
    let nikon = fixture("private/DSC_1255.NEF");
    let started = std::time::Instant::now();
    assert!(
        thumbnail::decode_scene2_for_viewer(&nikon, &settings, 1920, 1080, &|| false)
            .unwrap()
            .is_none()
    );
    // A3: what deciding "camera JPEG" costs on every Fit of a Scene2 RAW.
    eprintln!(
        "A3 scene2_fit_check_ms={:.3}",
        started.elapsed().as_secs_f64() * 1000.0
    );
    // Canon 6D: a 160×120 preview does not; the sensor fills the Fit.
    let canon = fixture("Canon_EOS_6D.CR2");
    let fit = thumbnail::decode_scene2_for_viewer(&canon, &settings, 1920, 1080, &|| false)
        .unwrap()
        .expect("Scene2 develops what the preview cannot show");
    let (width, height) = fit.dimensions();
    assert!(
        width <= 1920 && height <= 1080 && (width == 1920 || height == 1080),
        "{width}x{height}"
    );
}

/// 45.7 (owner decision 2026-12-06): an unedited RAW photo, and every new
/// edit, develops through Scene2; a stored edit without `rawproc` stays
/// Legacy1 (gate A1 above).
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn an_unedited_raw_develops_through_scene2_as_shot() {
    let path = fixture("private/DSC_1255.NEF");
    let (unedited, _) = export_1600(&path, "");
    let (scene2, _) = export_1600(&path, "v=1|rawproc=2");
    let (legacy1, _) = export_1600(&path, "v=1");
    assert!(unedited == scene2, "an unedited RAW is Scene2 as shot");
    assert!(unedited != legacy1, "and no longer Legacy1");
}

fn srgb_to_linear(v: u8) -> f64 {
    let v = f64::from(v) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f64) -> u8 {
    let v = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

/// CIEDE2000 colour difference (Sharma, Wu and Dalal 2005).
pub(super) fn delta_e2000([l1, a1, b1]: [f64; 3], [l2, a2, b2]: [f64; 3]) -> f64 {
    use std::f64::consts::PI;
    let c_bar = ((a1 * a1 + b1 * b1).sqrt() + (a2 * a2 + b2 * b2).sqrt()) / 2.0;
    let g = 0.5 * (1.0 - (c_bar.powi(7) / (c_bar.powi(7) + 25f64.powi(7))).sqrt());
    let (a1p, a2p) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (c1p, c2p) = ((a1p * a1p + b1 * b1).sqrt(), (a2p * a2p + b2 * b2).sqrt());
    let hue = |b: f64, a: f64| {
        if a == 0.0 && b == 0.0 {
            0.0
        } else {
            b.atan2(a).rem_euclid(2.0 * PI)
        }
    };
    let (h1p, h2p) = (hue(b1, a1p), hue(b2, a2p));
    let dl = l2 - l1;
    let dc = c2p - c1p;
    let dh = if c1p * c2p == 0.0 {
        0.0
    } else {
        let d = h2p - h1p;
        if d.abs() <= PI {
            d
        } else if d > PI {
            d - 2.0 * PI
        } else {
            d + 2.0 * PI
        }
    };
    let dhh = 2.0 * (c1p * c2p).sqrt() * (dh / 2.0).sin();
    let l_bar = (l1 + l2) / 2.0;
    let c_bar_p = (c1p + c2p) / 2.0;
    let h_bar = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= PI {
        (h1p + h2p) / 2.0
    } else if h1p + h2p < 2.0 * PI {
        (h1p + h2p + 2.0 * PI) / 2.0
    } else {
        (h1p + h2p - 2.0 * PI) / 2.0
    };
    let t = 1.0 - 0.17 * (h_bar - PI / 6.0).cos()
        + 0.24 * (2.0 * h_bar).cos()
        + 0.32 * (3.0 * h_bar + PI / 30.0).cos()
        - 0.20 * (4.0 * h_bar - 63.0 * PI / 180.0).cos();
    let sl = 1.0 + 0.015 * (l_bar - 50.0).powi(2) / (20.0 + (l_bar - 50.0).powi(2)).sqrt();
    let sc = 1.0 + 0.045 * c_bar_p;
    let sh = 1.0 + 0.015 * c_bar_p * t;
    let d_theta = (30.0 * PI / 180.0) * (-((h_bar * 180.0 / PI - 275.0) / 25.0).powi(2)).exp();
    let rc = 2.0 * (c_bar_p.powi(7) / (c_bar_p.powi(7) + 25f64.powi(7))).sqrt();
    let rt = -rc * (2.0 * d_theta).sin();
    ((dl / sl).powi(2) + (dc / sc).powi(2) + (dhh / sh).powi(2) + rt * (dc / sc) * (dhh / sh))
        .sqrt()
}

#[test]
fn delta_e2000_matches_the_published_test_pairs() {
    // Sharma, Wu and Dalal (2005), table 1, pairs 1, 7 and 17.
    for (first, second, expected) in [
        ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
        ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
        ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
    ] {
        let actual = delta_e2000(first, second);
        assert!((actual - expected).abs() < 1e-3, "{actual} vs {expected}");
    }
}

/// 45.8 validation on real photos: the HE★ fallback under Scene2 and the
/// DX crop at native size.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn scene2_validates_on_real_photos() {
    let settings = crate::develop::Scene2Settings::default();
    // HE★ (Z 5 II): Scene2 cannot read its sensor data, so it falls back to
    // the camera JPEG with its notice, and the edit renders exactly as it
    // would under Legacy1 (the display stages get the whole recipe).
    let he_star = fixture("private/DSC_0034.NEF");
    for (scene2, legacy1) in [
        ("", "v=1"),
        ("v=1|exposure=0.5000|rawproc=2", "v=1|exposure=0.5000"),
    ] {
        let (image, provenance) = export_1600(&he_star, scene2);
        assert!(provenance.is_camera_jpeg_fallback(), "HE★ {scene2:?}");
        let (expected, _) = export_1600(&he_star, legacy1);
        assert!(image == expected, "HE★ {scene2:?} differs from Legacy1");
    }
    assert!(
        thumbnail::decode_scene2_for_viewer(&he_star, &settings, u32::MAX, u32::MAX, &|| false)
            .unwrap()
            .is_none()
    );

    // DX crop: Scene2 at native keeps the camera's DX frame, as Legacy1 does.
    let dx = fixture("private/Z5_DX_lossless.NEF");
    let recipe = crate::edit::model::EditRecipe::default();
    let scene2 = render::decode_edit_base(&dx, 0, &recipe, u32::MAX, u32::MAX).unwrap();
    let legacy1 = render::decode_base_for_viewer(&dx, 0, u32::MAX, u32::MAX).unwrap();
    assert!(scene2.raw_stage_applied);
    let (s, l) = (scene2.image.dimensions(), legacy1.dimensions());
    eprintln!("DX scene2={}x{} legacy1={}x{}", s.0, s.1, l.0, l.1);
    assert!(
        s.0.abs_diff(l.0) <= 16 && s.1.abs_diff(l.1) <= 16,
        "DX frame {s:?} vs {l:?}"
    );
}
/// CIE L*a*b* (D65) of an 8-bit sRGB pixel, in f64.
pub(super) fn lab(p: &image::Rgba<u8>) -> [f64; 3] {
    lab_encoded([0, 1, 2].map(|c| f64::from(p[c]) / 255.0))
}

/// CIE L*a*b* (D65) of sRGB-encoded values in 0..=1, unquantised.
pub(super) fn lab_encoded(rgb: [f64; 3]) -> [f64; 3] {
    let linear = |v: f64| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (linear(rgb[0]), linear(rgb[1]), linear(rgb[2]));
    let x = (0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b) / 0.950_47;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
    let z = (0.019_333_9 * r + 0.119_192_0 * g + 0.950_304_1 * b) / 1.088_83;
    let f = |t: f64| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// 45.8, gate A8: a half-size develop is the full-size develop scaled down
/// (owner decision 2026-12-06: Bayer halves a full demosaic, as X-Trans).
/// CIEDE2000 on every 3rd pixel against Full's 2×2 averages; limit
/// mean < 1, p99 < 3.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn half_size_develop_matches_full_size_a8() {
    use crate::develop::{scene2_rgba8, DevelopSize, Scene2Settings};
    let settings = Scene2Settings::default();
    let mut failures = Vec::new();
    for name in [
        "private/DSC_1255.NEF",
        "private/DSC_1284.NEF",
        "private/Z5_DX_lossless.NEF",
        "Canon_EOS_6D.CR2",
        "Sony_ILCE-7M3.ARW",
        "Fujifilm_X-T3.RAF",
        "Ricoh_GR_III.DNG",
    ] {
        let path = fixture(name);
        let path = std::path::Path::new(&path);
        let half = scene2_rgba8(path, DevelopSize::Half, &settings, &|| false).unwrap();
        let full = scene2_rgba8(path, DevelopSize::Full, &settings, &|| false).unwrap();
        // Full scaled down by exactly 2: each 2×2 block averaged in linear
        // light (averaging gamma-encoded values darkens edges). A wider
        // resampler (Triangle) differs from this by up to 2.3 ΔE00 on its
        // own on detailed photos, which measured the filter, not the develop.
        let scaled = image::RgbaImage::from_fn(half.width(), half.height(), |x, y| {
            let p = |dx, dy| full.get_pixel(2 * x + dx, 2 * y + dy).0;
            let (a, b, c, d) = (p(0, 0), p(1, 0), p(0, 1), p(1, 1));
            image::Rgba(std::array::from_fn(|k| {
                let linear = (srgb_to_linear(a[k])
                    + srgb_to_linear(b[k])
                    + srgb_to_linear(c[k])
                    + srgb_to_linear(d[k]))
                    / 4.0;
                linear_to_srgb(linear)
            }))
        });
        let mut differences: Vec<f64> = half
            .pixels()
            .zip(scaled.pixels())
            .step_by(3)
            .map(|(a, b)| delta_e2000(lab(a), lab(b)))
            .collect();
        differences.sort_unstable_by(f64::total_cmp);
        let mean = differences.iter().sum::<f64>() / differences.len() as f64;
        let p99 = differences[differences.len() * 99 / 100];
        eprintln!(
            "A8 {name} half={}x{} mean_dE00={mean:.3} p99={p99:.3}",
            half.width(),
            half.height()
        );
        if !(mean < 1.0 && p99 < 3.0) {
            failures.push(format!("{name}: mean {mean:.3}, p99 {p99:.3}"));
        }
    }
    assert!(failures.is_empty(), "A8 fails: {failures:?}");
}

/// 45.8: releasing a slider swaps the drag draft for the final frame. The
/// draft is a lower-resolution preview, so fine detail sharpens on release
/// by design; a visible jump is a tone or colour shift over an area. Both
/// are compared over 16×16 px regions (4×4 draft blocks), averaged in
/// linear light, with the A8 limits. Per-block numbers are printed too.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn the_drag_draft_matches_the_released_frame() {
    use crate::develop::{scene2_draft_float, scene2_rgba8, DevelopSize, Scene2Settings};
    // The editor is open: developed frames are kept (`crate::full_resolution`).
    let _editor = crate::full_resolution::FullResolutionUse::acquire();
    let settings = Scene2Settings {
        exposure: 0.7,
        temperature: 0.3,
        ..Scene2Settings::default()
    };
    const STEP: u32 = 4;
    // Linear-light mean of `image` over `size`×`size` cells, as Lab.
    let cells = |image: &image::RgbaImage, size: u32, cols: u32, rows: u32| -> Vec<[f64; 3]> {
        let mut out = Vec::with_capacity((cols * rows) as usize);
        for cy in 0..rows {
            for cx in 0..cols {
                let mut sum = [0.0f64; 3];
                for y in cy * size..(cy + 1) * size {
                    for x in cx * size..(cx + 1) * size {
                        let p = image.get_pixel(x, y).0;
                        for c in 0..3 {
                            sum[c] += srgb_to_linear(p[c]);
                        }
                    }
                }
                let n = f64::from(size * size);
                out.push(lab(&image::Rgba([0, 1, 2, 3].map(|c| {
                    if c == 3 {
                        255
                    } else {
                        linear_to_srgb(sum[c] / n)
                    }
                }))));
            }
        }
        out
    };
    let stats = |a: &[[f64; 3]], b: &[[f64; 3]]| {
        let mut d: Vec<f64> = a.iter().zip(b).map(|(a, b)| delta_e2000(*a, *b)).collect();
        d.sort_unstable_by(f64::total_cmp);
        (
            d.iter().sum::<f64>() / d.len() as f64,
            d[d.len() * 99 / 100],
        )
    };
    let mut failures = Vec::new();
    for name in [
        "private/DSC_1284.NEF",
        "Nikon_D800.NEF",
        "Sony_ILCE-7M3.ARW",
        "Fujifilm_X-T3.RAF",
    ] {
        let path = fixture(name);
        let path = std::path::Path::new(&path);
        let full = scene2_rgba8(path, DevelopSize::Full, &settings, &|| false).unwrap();
        let draft = image::DynamicImage::ImageRgba32F(
            scene2_draft_float(path, &settings, STEP, &|| false)
                .unwrap()
                .unwrap()
                .image,
        )
        .into_rgba8();
        let (bw, bh) = (full.width() / STEP, full.height() / STEP);
        let (block_mean, block_p99) = stats(&cells(&full, STEP, bw, bh), &cells(&draft, 1, bw, bh));
        let (rw, rh) = (bw / 4, bh / 4);
        let (mean, p99) = stats(&cells(&full, 4 * STEP, rw, rh), &cells(&draft, 4, rw, rh));
        eprintln!("DRAFT {name} per_block mean={block_mean:.3} p99={block_p99:.3} | 16px_regions mean={mean:.3} p99={p99:.3}");
        if !(mean < 1.0 && p99 < 3.0) {
            failures.push(format!("{name}: mean {mean:.3}, p99 {p99:.3}"));
        }
    }
    assert!(failures.is_empty(), "draft jumps: {failures:?}");
}

/// Candidate 46: an edited Scene2 RAW looks the same in the gallery, at Fit
/// and in the editor. Right after Done (editor frame in memory) the gallery
/// tile comes from the stored develop, made without developing; Fit
/// develops instead of showing the camera JPEG. Each against the editor
/// frame scaled to its size: mean ΔE00 < 1, p99 < 3.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn an_edited_raw_matches_across_gallery_fit_and_editor() {
    let path = fixture("private/DSC_1255.NEF");
    let size_bytes = std::fs::metadata(&path).unwrap().len() as i64;
    let recipe = crate::edit::EditRecipe {
        exposure: 0.7,
        temperature: 0.2,
        highlights: -0.4,
        contrast: 0.2,
        ..Default::default()
    };
    check_gallery_fit_and_editor(path, size_bytes, recipe);
}

fn check_gallery_fit_and_editor(path: String, size_bytes: i64, recipe: crate::edit::EditRecipe) {
    // Keep the stored thumbnail out of the user's real cache.
    let cache = std::env::temp_dir().join(format!("pic-scene2-thumbs-{}", std::process::id()));
    std::env::set_var("XDG_CACHE_HOME", &cache);
    assert!(crate::thumbnail::cache_dir().unwrap().starts_with(&cache));
    let settings = recipe.scene2_settings(true).unwrap();
    let _editor = crate::full_resolution::FullResolutionUse::acquire();
    let base = render::decode_edit_base_raw(&path, 0, Some(settings), u32::MAX, u32::MAX).unwrap();
    assert!(base.raw_stage_applied);
    let editor = match base.image {
        render::RenderFrame::Float(image) => {
            render::apply_tone_scaled(image, &recipe.display_stage(), 1.0, || false).unwrap()
        }
        render::RenderFrame::Bytes(_) => panic!("Scene2 develops to float"),
    };
    let scaled_editor = |width: u32, height: u32| {
        image::DynamicImage::ImageRgba32F(editor.clone())
            .resize_exact(width, height, image::imageops::FilterType::Lanczos3)
            .into_rgba8()
    };
    let compare = |what: &str, shown: &image::RgbaImage| {
        let expected = scaled_editor(shown.width(), shown.height());
        let mut errors: Vec<f64> = shown
            .pixels()
            .zip(expected.pixels())
            .map(|(a, b)| delta_e2000(lab(a), lab(b)))
            .collect();
        errors.sort_unstable_by(f64::total_cmp);
        let mean = errors.iter().sum::<f64>() / errors.len() as f64;
        let p99 = errors[errors.len() * 99 / 100];
        eprintln!(
            "{what} {}x{}: mean ΔE00 {mean:.3}, p99 {p99:.3}",
            shown.width(),
            shown.height()
        );
        assert!(mean < 1.0 && p99 < 3.0, "{what}: mean {mean}, p99 {p99}");
    };

    // Gallery, right after Done.
    let started = std::time::Instant::now();
    let request = crate::thumbnail_display::request_for(
        crate::thumbnail::cache_path(&path, Some(1), Some(size_bytes))
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        path.clone(),
        1,
        size_bytes,
        0,
        recipe.encode(),
        i64::from(editor.width()),
        i64::from(editor.height()),
        true,
    );
    assert!(
        crate::thumbnail::scene2_thumbnail_ready(&path, Some(1), Some(size_bytes), &settings)
            .is_some_and(|stored| stored.starts_with(&cache))
    );
    eprintln!(
        "stored from the editor frame in {} ms",
        started.elapsed().as_millis()
    );
    let crate::thumbnail_display::DisplayOutcome::Loaded {
        width,
        height,
        pixels,
        ..
    } = crate::thumbnail_display::load_cached_display_thumbnail(&request)
    else {
        panic!("the stored thumbnail is shown");
    };
    compare(
        "gallery",
        &image::RgbaImage::from_raw(width as u32, height as u32, pixels).unwrap(),
    );

    // The develop at Fit size. The viewer shows it only where the original is
    // compared with an edit; else it recolours the camera JPEG.
    let fit =
        thumbnail::decode_scene2_for_viewer_float(&path, &settings, true, 1920, 1080, crate::develop::DevelopIntent::Foreground, &|| false)
            .unwrap()
            .expect("an edited RAW develops at Fit");
    let fit = render::apply_tone_scaled(fit, &recipe.display_stage(), 1.0, || false).unwrap();
    compare("fit", &image::DynamicImage::ImageRgba32F(fit).into_rgba8());
    let _ = std::fs::remove_dir_all(&cache);
}

/// Candidate 78: RAW files for the cache ownership tests, and the process's
/// resident memory, recorded beside each result.
fn c78_fixture(name: &str) -> String {
    let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
    fixtures.join(name).to_string_lossy().into_owned()
}

fn c78_rss_mb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let kb: u64 = status
        .lines()
        .find(|l| l.starts_with("VmRSS"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    kb / 1024
}

/// Print and export render on `workers` threads, each taking the next
/// file, like the app (Print: three).
fn c78_render_in_background(
    files: &[&str],
    max_edge: u32,
    workers: usize,
) -> std::thread::JoinHandle<()> {
    let files: std::sync::Arc<Vec<String>> =
        std::sync::Arc::new(files.iter().map(|name| c78_fixture(name)).collect());
    let next = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    std::thread::spawn(move || {
        let workers: Vec<_> = (0..workers)
            .map(|_| {
                let (files, next) = (files.clone(), next.clone());
                std::thread::spawn(move || loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(path) = files.get(index) else {
                        return;
                    };
                    render::render_for_export(path, 0, "v=1|rawproc=2", 0, 0, max_edge).unwrap();
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
    })
}

/// Candidate 78: printing other RAWs while a photo is on screen keeps
/// that photo's developed frame, and keeps none of the printed ones.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn printing_other_raws_keeps_the_viewed_frame() {
    let viewed = c78_fixture("private/DSC_1255.NEF");
    let _viewer = crate::full_resolution::FullResolutionUse::acquire();
    crate::develop::camera_image(std::path::Path::new(&viewed), &|| false).unwrap();
    let before = c78_rss_mb();
    let started = std::time::Instant::now();
    c78_render_in_background(
        &[
            "private/DSC_1284.NEF",
            "Sony_ILCE-7M3.ARW",
            "Nikon_D850.NEF",
        ],
        1754,
        3,
    )
    .join()
    .unwrap();
    let print_ms = started.elapsed().as_secs_f64() * 1e3;
    let after = c78_rss_mb();
    let kept = crate::develop::kept_develop_paths();
    let started = std::time::Instant::now();
    crate::develop::camera_image(std::path::Path::new(&viewed), &|| false).unwrap();
    eprintln!(
        "C78 print_ms={print_ms:.0} viewed_again_ms={:.1} rss_before_mb={before} rss_after_mb={after}",
        started.elapsed().as_secs_f64() * 1e3
    );
    assert_eq!(
        kept,
        vec![std::path::PathBuf::from(&viewed)],
        "only the viewed photo's frame is kept"
    );
}

/// Candidate 78: a grid export that is running when a viewer opens keeps
/// none of its frames, and the viewer's frame stays.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn a_grid_export_running_when_a_viewer_opens_keeps_only_the_viewed_frame() {
    let viewed = c78_fixture("private/DSC_1255.NEF");
    // Two workers over six files: the export goes on developing after the
    // viewer has its frame.
    let export = c78_render_in_background(
        &[
            "private/DSC_1284.NEF",
            "Sony_ILCE-7M3.ARW",
            "Nikon_D850.NEF",
            "Nikon_D800.NEF",
            "Canon_EOS_RP.CR3",
            "Fujifilm_X-T3.RAF",
        ],
        2048,
        2,
    );
    // The export's develops are under way when the viewer opens.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let _viewer = crate::full_resolution::FullResolutionUse::acquire();
    crate::develop::camera_image(std::path::Path::new(&viewed), &|| false).unwrap();
    export.join().unwrap();
    let kept = crate::develop::kept_develop_paths();
    let started = std::time::Instant::now();
    crate::develop::camera_image(std::path::Path::new(&viewed), &|| false).unwrap();
    eprintln!(
        "C78 viewed_after_export_ms={:.1} rss_mb={}",
        started.elapsed().as_secs_f64() * 1e3,
        c78_rss_mb()
    );
    assert_eq!(kept, vec![std::path::PathBuf::from(&viewed)]);
}

/// Candidate 78: a Legacy1 export with nothing open keeps no NEF frame; the
/// viewer's own native decode of the same file still does.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn a_legacy1_export_keeps_no_nef_frame() {
    let path = c78_fixture("Nikon_D800.NEF");
    let before = c78_rss_mb();
    render::render_for_export(&path, 0, "v=1|exposure=0.3000", 0, 0, 0).unwrap();
    eprintln!(
        "C78 legacy1 rss_before_mb={before} rss_after_mb={}",
        c78_rss_mb()
    );
    assert!(
        thumbnail::viewer_nef_source_paths().is_empty(),
        "the export keeps no NEF frame"
    );
    thumbnail::decode_for_viewer_sourced(&path, u32::MAX, u32::MAX).unwrap();
    assert_eq!(
        thumbnail::viewer_nef_source_paths(),
        vec![std::path::PathBuf::from(&path)],
        "the viewer's native decode still keeps it"
    );
}

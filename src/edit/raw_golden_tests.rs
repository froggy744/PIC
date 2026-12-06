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
    assert!(brighter.as_raw() != legacy.as_raw(), "Scene2 is another process");
    let (base_median, base_warmth) = linear_median_and_warmth(&base);
    let (brighter_median, _) = linear_median_and_warmth(&brighter);
    // +1 EV doubles scene light; the look's shoulder may take a little off.
    // Applied again on encoded values it would be about 4.6×.
    let ratio = brighter_median / base_median;
    assert!((1.5..=2.6).contains(&ratio), "+1 EV gave {ratio}× the mid-tone light");
    let (warmer, _) = export_1600(&path, "v=1|temp=0.5000|rawproc=2");
    let (_, warmer_warmth) = linear_median_and_warmth(&warmer);
    assert!(warmer_warmth > base_warmth * 1.05, "{warmer_warmth} vs {base_warmth}");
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
    assert!(base.image.as_raw() == export.as_raw(), "editor base and export differ");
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
        let viewer = thumbnail::decode_scene2_for_viewer(
            &path,
            &recipe.scene2_settings().unwrap(),
            u32::MAX,
            u32::MAX,
            &|| false,
        )
        .unwrap()
        .expect("1:1 develops the sensor");
        assert!(viewer == base.image, "{name}: 1:1 and the editor differ");
    }
}

/// 45.6: the viewer keeps the camera JPEG while it covers the request (no
/// engine call at Fit, A3) and develops the sensor once it does not.
#[test]
#[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
fn the_viewer_develops_scene2_only_where_the_camera_jpeg_falls_short() {
    let settings = crate::develop::Scene2Settings::default();
    // Z 5: a full-size camera JPEG covers a 1920×1080 Fit.
    let nikon = fixture("private/DSC_1255.NEF");
    assert!(thumbnail::decode_scene2_for_viewer(&nikon, &settings, 1920, 1080, &|| false)
        .unwrap()
        .is_none());
    // Canon 6D: a 160×120 preview does not; the sensor fills the Fit.
    let canon = fixture("Canon_EOS_6D.CR2");
    let fit = thumbnail::decode_scene2_for_viewer(&canon, &settings, 1920, 1080, &|| false)
        .unwrap()
        .expect("Scene2 develops what the preview cannot show");
    let (width, height) = fit.dimensions();
    assert!(width <= 1920 && height <= 1080 && (width == 1920 || height == 1080), "{width}x{height}");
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

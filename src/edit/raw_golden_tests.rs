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
    for (recipe_name, recipe) in [("neutral", ""), ("sample", SAMPLE_RECIPE)] {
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

//! RAW source: which pixels a RAW file can give, and what happens when its
//! sensor data cannot be read (candidate 44, issue #282).
//!
//! The decisions here are pure. The local and network decode adapters in
//! `thumbnail/viewer.rs` read the bytes and call them.

/// Why a RAW file's sensor data was not developed. Recognising a camera and
/// reading its compression are separate capabilities: rawler knows the
/// Nikon Z 5 II but not its High Efficiency★ codec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawFailure {
    /// The camera is known but this compression or sample layout is not.
    UnsupportedCompression(String),
    /// The camera, or this camera in this bit depth, is unknown.
    UnsupportedCameraMode {
        make: String,
        model: String,
        mode: String,
    },
    /// A decoder that supports the file found its data invalid.
    Malformed(String),
    /// Reading failed or the decoder gave up for another reason.
    DecoderFailure(String),
    Cancelled,
}

impl RawFailure {
    pub(crate) fn classify(error: &anyhow::Error) -> Self {
        for cause in error.chain() {
            match cause.downcast_ref::<rawler::RawlerError>() {
                Some(rawler::RawlerError::Unsupported {
                    what,
                    model,
                    make,
                    mode,
                }) => {
                    return if what == "Unknown camera" {
                        Self::UnsupportedCameraMode {
                            make: make.clone(),
                            model: model.clone(),
                            mode: mode.clone(),
                        }
                    } else {
                        Self::UnsupportedCompression(what.clone())
                    };
                }
                Some(rawler::RawlerError::DecoderFailed(message)) => {
                    let lower = message.to_ascii_lowercase();
                    return if lower.contains("i/o error") || lower.contains("read error") {
                        Self::DecoderFailure(message.clone())
                    } else {
                        Self::Malformed(message.clone())
                    };
                }
                None => {}
            }
        }
        let message = format!("{error:#}");
        if message.starts_with("cancelled at ") {
            Self::Cancelled
        } else {
            Self::DecoderFailure(message)
        }
    }

    /// Only an *unsupported* RAW shows its camera JPEG instead. A malformed
    /// or unreadable file stays an error, so damage never hides behind the
    /// preview.
    pub(crate) fn falls_back_to_camera_jpeg(&self, has_camera_jpeg: bool) -> bool {
        has_camera_jpeg
            && matches!(
                self,
                Self::UnsupportedCompression(_) | Self::UnsupportedCameraMode { .. }
            )
    }

    /// The reason in a few words, e.g. "Nikon High Efficiency★".
    fn reason(&self) -> String {
        match self {
            // Order matters: "HighEfficencyStar" contains "HighEfficency".
            Self::UnsupportedCompression(what) if what.contains("HighEfficencyStar") => {
                "Nikon High Efficiency★".to_owned()
            }
            Self::UnsupportedCompression(what) if what.contains("HighEfficency") => {
                "Nikon High Efficiency".to_owned()
            }
            Self::UnsupportedCameraMode { model, mode, .. } => format!("{model}, {mode}"),
            _ => "this compression".to_owned(),
        }
    }
}

/// Where a decoded image's pixels came from. It travels with the pixels
/// through the decode caches, the viewer, the editor and export, so every
/// surface says the same thing without detecting RAW files itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SourceProvenance {
    /// The pixels the format normally gives at this size: a decoded JPEG,
    /// a RAW develop, or a RAW's camera JPEG where that is the deliberate
    /// browsing source (thumbnails, Fit).
    #[default]
    Decoded,
    /// The RAW's sensor data was wanted but is unsupported, so these are its
    /// camera JPEG.
    CameraJpegFallback(RawFailure),
}

/// Where a provenance notice is shown; each surface has its own wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeSurface {
    Viewer,
    Editor,
}

impl SourceProvenance {
    pub fn is_camera_jpeg_fallback(&self) -> bool {
        matches!(self, Self::CameraJpegFallback(_))
    }

    /// The notice to show, or `None` when there is nothing to say.
    pub fn notice(&self, surface: NoticeSurface) -> Option<String> {
        let Self::CameraJpegFallback(failure) = self else {
            return None;
        };
        let why = failure.reason();
        Some(match surface {
            NoticeSurface::Viewer => {
                format!("RAW sensor data not supported ({why}) — showing the camera JPEG")
            }
            NoticeSurface::Editor => {
                format!("Editing the camera JPEG — RAW sensor data not supported ({why})")
            }
        })
    }

    /// One line for an export summary, when `fallbacks` of the exported
    /// photos came from their camera JPEG.
    pub fn export_summary(fallbacks: usize) -> Option<String> {
        match fallbacks {
            0 => None,
            1 => Some(
                "1 RAW photo exported from its camera JPEG (RAW sensor data not supported)"
                    .to_owned(),
            ),
            n => Some(format!(
                "{n} RAW photos exported from their camera JPEG (RAW sensor data not supported)"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unsupported(what: &str, mode: &str) -> anyhow::Error {
        rawler::RawlerError::Unsupported {
            what: what.into(),
            model: "NIKON Z5_2".into(),
            make: "NIKON CORPORATION".into(),
            mode: mode.into(),
        }
        .into()
    }

    #[test]
    fn rawler_errors_classify_as_unsupported_malformed_or_failed() {
        let cases: [(anyhow::Error, RawFailure); 6] = [
            (
                unsupported(
                    "NEF compression HighEfficencyStar is not supported",
                    "14bit",
                ),
                RawFailure::UnsupportedCompression(
                    "NEF compression HighEfficencyStar is not supported".into(),
                ),
            ),
            (
                unsupported("Unknown camera", "12bit"),
                RawFailure::UnsupportedCameraMode {
                    make: "NIKON CORPORATION".into(),
                    model: "NIKON Z5_2".into(),
                    mode: "12bit".into(),
                },
            ),
            (
                rawler::RawlerError::DecoderFailed(
                    "NEF: decompressed width 10 != expected 20".into(),
                )
                .into(),
                RawFailure::Malformed("NEF: decompressed width 10 != expected 20".into()),
            ),
            (
                rawler::RawlerError::DecoderFailed("I/O error in context 'x', y on file: z".into())
                    .into(),
                RawFailure::DecoderFailure("I/O error in context 'x', y on file: z".into()),
            ),
            (
                anyhow::anyhow!("cancelled at before_nef_camera_frame_decode"),
                RawFailure::Cancelled,
            ),
            (
                anyhow::Error::from(rawler::RawlerError::DecoderFailed("bad".into()))
                    .context("failed to develop"),
                RawFailure::Malformed("bad".into()),
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(RawFailure::classify(&error), expected, "{error:#}");
        }
    }

    #[test]
    fn only_an_unsupported_raw_with_a_camera_jpeg_falls_back() {
        let codec = RawFailure::UnsupportedCompression(
            "NEF compression HighEfficencyStar is not supported".into(),
        );
        let mode = RawFailure::UnsupportedCameraMode {
            make: "NIKON CORPORATION".into(),
            model: "NIKON Z5_2".into(),
            mode: "12bit".into(),
        };
        let cases = [
            (codec.clone(), true, true),
            (mode.clone(), true, true),
            (codec, false, false),
            (mode, false, false),
            (RawFailure::Malformed("truncated".into()), true, false),
            (RawFailure::DecoderFailure("I/O error".into()), true, false),
            (RawFailure::Cancelled, true, false),
        ];
        for (failure, has_camera_jpeg, falls_back) in cases {
            assert_eq!(
                failure.falls_back_to_camera_jpeg(has_camera_jpeg),
                falls_back,
                "{failure:?} with camera JPEG: {has_camera_jpeg}"
            );
        }
    }

    #[test]
    fn a_camera_jpeg_fallback_says_why_in_plain_words_on_each_surface() {
        let fallback = |failure| SourceProvenance::CameraJpegFallback(failure);
        let he_star = fallback(RawFailure::UnsupportedCompression(
            "NEF compression Some(HighEfficencyStar) is not supported".into(),
        ));
        assert_eq!(
            he_star.notice(NoticeSurface::Viewer).as_deref(),
            Some(
                "RAW sensor data not supported (Nikon High Efficiency★) — showing the camera JPEG"
            )
        );
        assert_eq!(
            he_star.notice(NoticeSurface::Editor).as_deref(),
            Some(
                "Editing the camera JPEG — RAW sensor data not supported (Nikon High Efficiency★)"
            )
        );
        let reasons = [
            (
                RawFailure::UnsupportedCompression(
                    "NEF compression Some(HighEfficency) is not supported".into(),
                ),
                "RAW sensor data not supported (Nikon High Efficiency) — showing the camera JPEG",
            ),
            (
                RawFailure::UnsupportedCompression("NEF: Don't know compression 7".into()),
                "RAW sensor data not supported (this compression) — showing the camera JPEG",
            ),
            (
                RawFailure::UnsupportedCameraMode {
                    make: "NIKON CORPORATION".into(),
                    model: "NIKON Z5_2".into(),
                    mode: "12bit".into(),
                },
                "RAW sensor data not supported (NIKON Z5_2, 12bit) — showing the camera JPEG",
            ),
        ];
        for (failure, notice) in reasons {
            assert_eq!(
                fallback(failure).notice(NoticeSurface::Viewer).as_deref(),
                Some(notice)
            );
        }
        // Supported photos, and RAW thumbnails/Fit from the camera JPEG by
        // design, say nothing: a notice clears when the next photo is decoded.
        assert_eq!(
            SourceProvenance::Decoded.notice(NoticeSurface::Viewer),
            None
        );
        assert_eq!(
            SourceProvenance::Decoded.notice(NoticeSurface::Editor),
            None
        );
    }

    #[test]
    fn export_summary_counts_camera_jpeg_fallbacks() {
        assert_eq!(SourceProvenance::export_summary(0), None);
        assert_eq!(
            SourceProvenance::export_summary(1).as_deref(),
            Some("1 RAW photo exported from its camera JPEG (RAW sensor data not supported)")
        );
        assert_eq!(
            SourceProvenance::export_summary(3).as_deref(),
            Some("3 RAW photos exported from their camera JPEG (RAW sensor data not supported)")
        );
    }

    /// A Nikon Z 5 II NEF saved with High Efficiency★ compression: rawler
    /// knows the body but not the codec, so native size must come from the
    /// full-size camera JPEG instead of failing as "corrupt".
    #[test]
    #[ignore = "requires PIC_TEST_RAW pointing to a Nikon HE/HE★ NEF; NEVER commit the test image"]
    fn unsupported_nef_codec_decodes_native_size_from_the_camera_jpeg() {
        let path = std::env::var("PIC_TEST_RAW").expect("set PIC_TEST_RAW to a Nikon HE/HE★ NEF");
        let before = std::fs::read(&path).unwrap();

        let started = std::time::Instant::now();
        let fit = super::super::decode_for_viewer(&path, 1920, 1080).expect("Fit decodes");
        let fit_ms = started.elapsed().as_millis();
        let started = std::time::Instant::now();
        let (native, provenance) =
            super::super::decode_for_viewer_sourced(&path, u32::MAX, u32::MAX)
                .expect("native size decodes from the camera JPEG");
        let native_ms = started.elapsed().as_millis();
        assert!(
            matches!(
                provenance,
                SourceProvenance::CameraJpegFallback(RawFailure::UnsupportedCompression(_))
            ),
            "{provenance:?}"
        );
        let (_, fit_provenance) =
            super::super::decode_for_viewer_sourced(&path, 1920, 1080).unwrap();
        assert_eq!(
            fit_provenance,
            SourceProvenance::Decoded,
            "Fit is the camera JPEG by design"
        );
        let (_, export_provenance) =
            crate::edit::render::render_for_export_sourced(&path, 0, "", 6048, 4032, 1600).unwrap();
        assert!(
            export_provenance.is_camera_jpeg_fallback(),
            "a small export says so too"
        );
        let (_, editor_provenance) =
            crate::edit::render::decode_base_for_viewer_sourced(&path, 0, u32::MAX, u32::MAX)
                .unwrap();
        assert!(
            editor_provenance.is_camera_jpeg_fallback(),
            "the editor base says so too"
        );
        let cancelled = super::super::decode_for_viewer_with_provenance(
            &path,
            u32::MAX,
            u32::MAX,
            None,
            None,
            crate::develop::DevelopIntent::Foreground,
            || true,
        )
        .expect_err("a cancelled decode never falls back");
        assert_eq!(RawFailure::classify(&cancelled), RawFailure::Cancelled);
        eprintln!(
            "RAW_SOURCE fit={}x{} {fit_ms} ms native={}x{} {native_ms} ms",
            fit.width(),
            fit.height(),
            native.width(),
            native.height()
        );

        assert!(
            native.width().max(native.height()) >= 6000,
            "full-size camera JPEG"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before, "original unchanged");
    }

    /// A supported NEF keeps its sensor develop; a damaged copy of it stays
    /// an error even though its camera JPEG is still readable.
    #[test]
    #[ignore = "requires PIC_TEST_RAW_SUPPORTED pointing to a supported Nikon NEF; NEVER commit the test image"]
    fn malformed_raw_never_hides_behind_its_camera_jpeg() {
        let path = std::env::var("PIC_TEST_RAW_SUPPORTED")
            .expect("set PIC_TEST_RAW_SUPPORTED to a supported Nikon NEF");
        let (_, provenance) =
            super::super::decode_for_viewer_sourced(&path, u32::MAX, u32::MAX).unwrap();
        assert_eq!(provenance, SourceProvenance::Decoded, "sensor develop");

        let bytes = std::fs::read(&path).unwrap();
        let damaged = std::env::temp_dir().join(format!(
            "pic-raw-source-truncated-{}.NEF",
            std::process::id()
        ));
        std::fs::write(&damaged, &bytes[..bytes.len() * 9 / 10]).unwrap();
        let damaged = damaged.to_string_lossy().into_owned();
        super::super::decode_for_viewer(&damaged, 640, 480)
            .expect("the camera JPEG of the damaged copy is still readable");
        let error = super::super::decode_for_viewer_sourced(&damaged, u32::MAX, u32::MAX)
            .expect_err("a truncated sensor image is an error, not a fallback");
        let failure = RawFailure::classify(&error);
        assert!(
            !failure.falls_back_to_camera_jpeg(true),
            "{failure:?}: {error:#}"
        );
        std::fs::remove_file(damaged).ok();
    }
}

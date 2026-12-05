//! RAW source: which pixels a RAW file can give, and what happens when its
//! sensor data cannot be read (candidate 44, issue #282).
//!
//! The decisions here are pure. The local and network decode adapters in
//! `thumbnail/viewer.rs` read the bytes and call them.

/// Why a RAW file's sensor data was not developed. Recognising a camera and
/// reading its compression are separate capabilities: rawler knows the
/// Nikon Z 5 II but not its High Efficiency★ codec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RawFailure {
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

    /// What the viewer says when it shows the camera JPEG for this failure.
    pub(crate) fn camera_jpeg_notice(&self) -> String {
        let why = match self {
            // Order matters: "HighEfficencyStar" contains "HighEfficency".
            Self::UnsupportedCompression(what) if what.contains("HighEfficencyStar") => {
                "Nikon High Efficiency★".to_owned()
            }
            Self::UnsupportedCompression(what) if what.contains("HighEfficency") => {
                "Nikon High Efficiency".to_owned()
            }
            Self::UnsupportedCameraMode { model, mode, .. } => format!("{model}, {mode}"),
            _ => "this compression".to_owned(),
        };
        format!("RAW sensor data not supported ({why}) — showing the camera JPEG")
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
    fn a_camera_jpeg_fallback_says_why_in_plain_words() {
        let cases = [
            (
                RawFailure::UnsupportedCompression(
                    "NEF compression Some(HighEfficencyStar) is not supported".into(),
                ),
                "RAW sensor data not supported (Nikon High Efficiency★) — showing the camera JPEG",
            ),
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
        for (failure, notice) in cases {
            assert_eq!(failure.camera_jpeg_notice(), notice);
        }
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
        let native = super::super::decode_for_viewer(&path, u32::MAX, u32::MAX)
            .expect("native size decodes from the camera JPEG");
        let native_ms = started.elapsed().as_millis();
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
}

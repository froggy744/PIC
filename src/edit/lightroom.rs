//! Lightroom develop presets (`.xmp`, and `.lrtemplate` before 2018) read as
//! a PIC style. [`read`] takes the file's text and says what it could not
//! bring over, so the import can tell the user.
//!
//! Lightroom's sliders and PIC's share names and ranges, not formulas: an
//! imported style is close to the original, not equal to it.

use std::collections::HashMap;

use super::colour_grading::{ColourGrading, Tint};
use super::colour_mixer::{Mix, MixerColour};
use super::model::EditRecipe;
use super::tone_curve::{CurveChannel, ToneCurve, MAX_POINTS, MIN_GAP};

pub struct LightroomStyle {
    /// Empty when the file has none.
    pub name: String,
    pub recipe: EditRecipe,
    /// It sets Exposure or shifts the white balance.
    pub with_light: bool,
    /// What the preset has and PIC does not, in words for the user.
    pub left_out: Vec<&'static str>,
}

/// `None`: not a Lightroom develop preset.
pub fn read(text: &str) -> Option<LightroomStyle> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let settings = if text.starts_with('<') {
        read_xmp(text)
    } else {
        read_template(text)?
    };
    (!settings.values.is_empty()).then(|| settings.style())
}

/// The settings of either format, by Lightroom's own names.
#[derive(Default)]
struct Settings {
    name: String,
    values: HashMap<String, String>,
    lists: HashMap<String, Vec<f32>>,
    /// The profile the preset selects.
    look: String,
    masks: bool,
}

impl Settings {
    fn number(&self, key: &str) -> f32 {
        self.values
            .get(key)
            .and_then(|value| value.trim().parse::<f32>().ok())
            .filter(|value| value.is_finite())
            .unwrap_or(0.0)
    }

    /// A slider of ±100 as PIC's ±1.
    fn part(&self, key: &str) -> f32 {
        (self.number(key) / 100.0).clamp(-1.0, 1.0)
    }

    /// How far a slider is above the value Lightroom gives every RAW photo.
    fn above(&self, key: &str, default: f32, max: f32) -> f32 {
        ((self.number(key) - default) / (max - default)).clamp(0.0, 1.0)
    }

    fn is_true(&self, key: &str) -> bool {
        self.values
            .get(key)
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    }

    fn any(&self, keys: &[&str]) -> bool {
        keys.iter().any(|key| self.number(key) != 0.0)
    }

    fn curve(&self, key: &str) -> ToneCurve {
        let mut points: Vec<(f32, f32)> = Vec::new();
        for pair in self.lists.get(key).map_or(&[][..], Vec::as_slice).chunks(2) {
            let &[x, y] = pair else { continue };
            let x = x / 255.0;
            // The two ends stay: they set black and white.
            if points.last().is_some_and(|last| x - last.0 < MIN_GAP) {
                if x < 1.0 || points.len() < 2 {
                    continue;
                }
                points.pop();
            }
            points.push((x, y / 255.0));
        }
        while points.len() > MAX_POINTS {
            // The point its neighbours miss the least.
            let spare = (1..points.len() - 1).min_by(|&a, &b| {
                let off = |i: usize| {
                    let (from, to) = (points[i - 1], points[i + 1]);
                    let t = (points[i].0 - from.0) / (to.0 - from.0);
                    (from.1 + (to.1 - from.1) * t - points[i].1).abs()
                };
                off(a).total_cmp(&off(b))
            });
            points.remove(spare.unwrap_or(1));
        }
        let text: Vec<String> = points.iter().map(|(x, y)| format!("{x},{y}")).collect();
        ToneCurve::decode(&text.join(";")).unwrap_or_default()
    }

    /// Its shadow, midtone and highlight tints, each with the global one.
    /// (Lightroom still stores two of them under Split Toning's names.)
    fn grading(&self) -> ColourGrading {
        let tint = |hue: &str, amount: &str| {
            let tint = Tint {
                hue: self.number(hue).rem_euclid(360.0),
                amount: self.part(amount).max(0.0),
            };
            tint.place()
        };
        let whole = tint("ColorGradeGlobalHue", "ColorGradeGlobalSat");
        let tints = [
            tint("SplitToningShadowHue", "SplitToningShadowSaturation"),
            tint("ColorGradeMidtoneHue", "ColorGradeMidtoneSat"),
            tint("SplitToningHighlightHue", "SplitToningHighlightSaturation"),
        ]
        .map(|[x, y]| Tint::at([x + whole[0], y + whole[1]]));
        ColourGrading::free(tints, self.part("SplitToningBalance"))
    }

    fn style(self) -> LightroomStyle {
        let mut left_out = Vec::new();
        let mut recipe = EditRecipe {
            exposure: self.number("Exposure2012").clamp(-2.0, 2.0),
            contrast: self.part("Contrast2012"),
            highlights: self.part("Highlights2012"),
            shadows: self.part("Shadows2012"),
            whites: self.part("Whites2012"),
            blacks: self.part("Blacks2012"),
            clarity: self.part("Clarity2012"),
            texture: self.part("Texture"),
            dehaze: self.part("Dehaze"),
            saturation: self.part("Saturation"),
            vibrance: self.part("Vibrance"),
            temperature: self.part("IncrementalTemperature"),
            tint: self.part("IncrementalTint"),
            sharpen: self.above("Sharpness", 40.0, 150.0),
            smooth: self.part("LuminanceSmoothing").max(0.0),
            colour_noise: self.above("ColorNoiseReduction", 25.0, 100.0),
            grain: self.part("GrainAmount").max(0.0),
            vignette: 0.0 - self.part("PostCropVignetteAmount"),
            grading: self.grading(),
            ..EditRecipe::default()
        };
        // Settings from before Lightroom 4 have other sliders.
        if !self.values.keys().any(|key| key.ends_with("2012"))
            && self.any(&["Exposure", "FillLight", "HighlightRecovery", "Brightness"])
        {
            recipe.exposure = self.number("Exposure").clamp(-2.0, 2.0);
            recipe.fill_light = self.part("FillLight");
            recipe.highlights = 0.0 - self.part("HighlightRecovery");
            recipe.clarity = self.part("Clarity");
            left_out.push("tone settings from before Lightroom 4");
        }

        for (channel, colour) in CurveChannel::EACH
            .into_iter()
            .zip(["", "Red", "Green", "Blue"])
        {
            *recipe.curves.get_mut(channel) = self.curve(&format!("ToneCurvePV2012{colour}"));
        }

        recipe.black_white = self.is_true("ConvertToGrayscale")
            || self.look.contains("Monochrome")
            || self.look.contains("B&W");
        for colour in MixerColour::EACH {
            let name = colour.label();
            *recipe.mixer.get_mut(colour) = if recipe.black_white {
                Mix {
                    luminance: self.part(&format!("GrayMixer{name}")),
                    ..Mix::default()
                }
            } else {
                Mix {
                    hue: self.part(&format!("HueAdjustment{name}")),
                    saturation: self.part(&format!("SaturationAdjustment{name}")),
                    luminance: self.part(&format!("LuminanceAdjustment{name}")),
                }
            };
        }

        let mut leave = |found: bool, what| {
            if found {
                left_out.push(what);
            }
        };
        leave(self.masks, "masks");
        leave(
            self.any(&[
                "ColorGradeShadowLum",
                "ColorGradeMidtoneLum",
                "ColorGradeHighlightLum",
                "ColorGradeGlobalLum",
            ]),
            "the brightness part of colour grading",
        );
        leave(
            self.any(&[
                "ParametricShadows",
                "ParametricDarks",
                "ParametricLights",
                "ParametricHighlights",
            ]),
            "the parametric curve",
        );
        leave(
            self.any(&[
                "RedHue",
                "GreenHue",
                "BlueHue",
                "RedSaturation",
                "GreenSaturation",
                "BlueSaturation",
                "ShadowTint",
            ]),
            "colour calibration",
        );
        leave(
            // -1 is Lightroom's "not set".
            self.lists
                .get("PointColors")
                .is_some_and(|values| values.iter().any(|value| *value != -1.0)),
            "point colour",
        );
        leave(
            !["", "Adobe Color", "Adobe Monochrome", "Adobe Standard"]
                .contains(&self.look.as_str()),
            "the camera profile",
        );
        leave(
            self.any(&["Temperature", "ColorTemperature"]),
            "white balance in kelvin",
        );
        leave(self.is_true("AutoTone"), "automatic tone");

        LightroomStyle {
            with_light: recipe.exposure != 0.0 || recipe.temperature != 0.0 || recipe.tint != 0.0,
            name: self.name,
            recipe,
            left_out,
        }
    }
}

/// The settings of an `.xmp` preset. Only those of the preset itself: a mask
/// or a profile inside it has settings of the same names.
fn read_xmp(text: &str) -> Settings {
    let mut settings = Settings::default();
    let mut open: Vec<&str> = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let words = rest[..start].trim();
        rest = &rest[start..];
        if !words.is_empty() {
            settings.xmp_text(&open, &unescape(words));
        }
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |end| &rest[end + 3..]);
            continue;
        }
        let Some(end) = tag_end(rest) else { break };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        if tag.starts_with(['?', '!']) {
            continue;
        }
        if tag.starts_with('/') {
            open.pop();
            continue;
        }
        let closed = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let (name, attributes) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
        settings.xmp_tag(&open, name, attributes);
        if !closed {
            open.push(name);
        }
    }
    settings
}

/// Where the tag at the start of `text` ends: a `>` may be inside a value.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    text.char_indices().find_map(|(index, c)| {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => return Some(index),
            None => {}
        }
        None
    })
}

fn attributes(mut text: &str) -> Vec<(&str, String)> {
    let mut found = Vec::new();
    while let Some((name, rest)) = text.split_once('=') {
        let rest = rest.trim_start();
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            break;
        };
        let Some((value, rest)) = rest[1..].split_once(quote) else {
            break;
        };
        found.push((name.trim(), unescape(value)));
        text = rest;
    }
    found
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

impl Settings {
    fn xmp_tag(&mut self, open: &[&str], name: &str, text: &str) {
        let inside = |what: &str| open.contains(&what);
        if name == "rdf:Description" {
            let own = open.last() == Some(&"rdf:RDF");
            for (key, value) in attributes(text) {
                let Some(key) = key.strip_prefix("crs:") else {
                    continue;
                };
                if own {
                    self.values.insert(key.into(), value);
                } else if inside("crs:Look") {
                    if key == "Name" && self.look.is_empty() {
                        self.look = value;
                    } else if key == "ConvertToGrayscale" {
                        self.values.insert(key.into(), value);
                    }
                }
            }
        } else if name == "rdf:li" && open.iter().any(|tag| tag.ends_with("Corrections")) {
            self.masks = true;
        }
    }

    fn xmp_text(&mut self, open: &[&str], text: &str) {
        // xmpmeta, RDF, Description, the setting, and a list's Seq and li.
        let Some(own) = open.iter().position(|tag| *tag == "rdf:RDF") else {
            return;
        };
        let Some(key) = open.get(own + 2).and_then(|tag| tag.strip_prefix("crs:")) else {
            return;
        };
        match open.len() - own {
            3 => {
                self.values.insert(key.into(), text.into());
            }
            5 if key == "Name" => self.name = text.into(),
            5 => self.lists.entry(key.into()).or_default().extend(
                text.split(',')
                    .filter_map(|value| value.trim().parse::<f32>().ok()),
            ),
            _ => {}
        }
    }
}

/// The settings of an `.lrtemplate`, a Lua table; `None` for the templates
/// that are no develop preset (metadata, watermarks, export).
fn read_template(text: &str) -> Option<Settings> {
    let mut settings = Settings::default();
    let mut develop = false;
    let mut path: Vec<String> = Vec::new();
    let mut key: Option<String> = None;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let word = match c {
            '{' => {
                path.push(key.take().unwrap_or_default());
                rest = &rest[1..];
                continue;
            }
            '}' => {
                path.pop();
                key = None;
                rest = &rest[1..];
                continue;
            }
            '"' => {
                let (word, after) = lua_string(&rest[1..]);
                rest = after;
                word
            }
            c if c.is_alphanumeric() || matches!(c, '_' | '-' | '+' | '.') => {
                let end = rest
                    .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '+' | '.')))
                    .unwrap_or(rest.len());
                let word = rest[..end].to_owned();
                rest = &rest[end..];
                word
            }
            c => {
                rest = &rest[c.len_utf8()..];
                continue;
            }
        };
        let after = rest.trim_start_matches(|c: char| c == ']' || c.is_whitespace());
        if let Some(after) = after.strip_prefix('=') {
            key = Some(word);
            rest = after;
            continue;
        }
        // `LOC "$$$/id=Name"`: a name Adobe translates.
        if word == "LOC" {
            continue;
        }
        let place: Vec<&str> = path.iter().map(String::as_str).collect();
        match (place.as_slice(), key.take()) {
            (["s"], Some(key)) if key == "type" => develop = word == "Develop",
            (["s"], Some(key))
                if key == "title" || (key == "internalName" && settings.name.is_empty()) =>
            {
                settings.name = match word
                    .strip_prefix("$$$/")
                    .and_then(|word| word.split_once('='))
                {
                    Some((_, name)) => name.to_owned(),
                    None => word,
                };
            }
            (["s", "value", "settings"], Some(key)) => {
                settings.values.insert(key, word);
            }
            (["s", "value", "settings", list], None) => {
                if let Ok(value) = word.parse() {
                    settings
                        .lists
                        .entry((*list).to_owned())
                        .or_default()
                        .push(value);
                }
            }
            (["s", "value", "settings", "Look"], Some(key)) if key == "Name" => {
                settings.look = word;
            }
            (["s", "value", "settings", "Look", ..], Some(key)) if key == "ConvertToGrayscale" => {
                settings.values.insert(key, word);
            }
            (["s", "value", "settings", list, _, ..], _) if list.ends_with("Corrections") => {
                settings.masks = true;
            }
            _ => {}
        }
    }
    develop.then_some(settings)
}

/// The Lua string whose text starts at `text`, and what follows it.
fn lua_string(text: &str) -> (String, &str) {
    let mut word = String::new();
    let mut chars = text.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return (word, &text[index + 1..]),
            '\\' => word.extend(chars.next().map(|(_, c)| c)),
            c => word.push(c),
        }
    }
    (word, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_xmp_preset_gives_its_own_settings_not_those_of_its_mask_or_profile() {
        let style = read(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF><!-- > -->
            <rdf:Description rdf:about="" crs:Contrast2012="+16" crs:Shadows2012="-40"
              crs:Sharpness="40" crs:ColorNoiseReduction="25" crs:HueAdjustmentRed="-22"
              crs:PostCropVignetteAmount="-30" crs:ColorGradeMidtoneSat="9"
              crs:ColorGradeMidtoneHue="30" crs:SplitToningShadowHue="210"
              crs:SplitToningShadowSaturation="20" crs:SplitToningBalance="-16"
              crs:ColorGradeShadowLum="-5">
             <crs:Name><rdf:Alt><rdf:li xml:lang="x-default">Black &amp; Tan</rdf:li></rdf:Alt></crs:Name>
             <crs:ToneCurvePV2012><rdf:Seq><rdf:li>0, 0</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq></crs:ToneCurvePV2012>
             <crs:ToneCurvePV2012Red><rdf:Seq><rdf:li>0, 51</rdf:li><rdf:li>102, 153</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq></crs:ToneCurvePV2012Red>
             <crs:Look><rdf:Description crs:Name="Adobe Color"><crs:Parameters>
              <rdf:Description crs:Contrast2012="90"><crs:ToneCurvePV2012><rdf:Seq><rdf:li>0, 99</rdf:li></rdf:Seq></crs:ToneCurvePV2012></rdf:Description>
             </crs:Parameters></rdf:Description></crs:Look>
             <crs:MaskGroupBasedCorrections><rdf:Seq><rdf:li>
              <rdf:Description crs:Contrast2012="80"/></rdf:li></rdf:Seq></crs:MaskGroupBasedCorrections>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        assert_eq!(style.name, "Black & Tan");
        let mut expected = EditRecipe {
            contrast: 0.16,
            shadows: -0.4,
            vignette: 0.3,
            ..EditRecipe::default()
        };
        expected.mixer.get_mut(MixerColour::Red).hue = -0.22;
        *expected.curves.get_mut(CurveChannel::Red) =
            ToneCurve::decode("0,0.2;0.4,0.6;1,1").unwrap();
        let [shadows, midtones, highlights] = style.recipe.grading.shown();
        assert!((shadows.hue - 210.0).abs() < 0.01 && (shadows.amount - 0.2).abs() < 0.001);
        assert!((midtones.hue - 30.0).abs() < 0.01 && (midtones.amount - 0.09).abs() < 0.001);
        assert_eq!(highlights.amount, 0.0);
        assert_eq!(style.recipe.grading.balance, -0.16);
        expected.grading = style.recipe.grading;
        assert_eq!(style.recipe, expected);
        assert!(!style.with_light);
        assert_eq!(style.left_out, ["masks", "the brightness part of colour grading"]);
    }

    #[test]
    fn an_lrtemplate_gives_its_settings_and_other_templates_are_refused() {
        let template = r#"s = { id = "1", internalName = "Old one",
            title = LOC "$$$/Presets/Old=Old \"Film\"", type = "Develop",
            value = { settings = { ConvertToGrayscale = true, Exposure2012 = 0.5,
              GrayMixerRed = -20, HueAdjustmentRed = 50, IncrementalTemperature = 12,
              ToneCurvePV2012 = { 0, 51, 255, 255, }, }, uuid = "2", }, version = 0, }"#;
        let style = read(template).unwrap();
        assert_eq!(style.name, "Old \"Film\"");
        assert!(style.recipe.black_white && style.with_light);
        assert_eq!(
            (style.recipe.exposure, style.recipe.temperature),
            (0.5, 0.12)
        );
        let red = style.recipe.mixer.get(MixerColour::Red);
        assert_eq!((red.hue, red.luminance), (0.0, -0.2));
        assert_eq!(
            style.recipe.curves.get(CurveChannel::All).points()[0].y,
            0.2
        );
        assert!(read(&template.replace("Develop", "Metadata")).is_none());
        for text in ["", "<", "s = {", "{}", "photo", "<a b=\"", "s = { \"x\\"] {
            assert!(read(text).is_none(), "{text}");
        }
    }

    #[test]
    fn a_curve_with_too_many_or_crowded_points_keeps_its_ends_and_its_shape() {
        let points: Vec<String> = (0..=51)
            .map(|i| format!("{}, {}", i * 5, (i * 5) * (i * 5) / 255))
            .chain(["255, 255".into()])
            .collect();
        let mut settings = Settings::default();
        let values = points.join(",");
        let values = values.split(',').map(|v| v.trim().parse().unwrap());
        settings.lists.insert("curve".into(), values.collect());
        let curve = settings.curve("curve");
        for x in [0.0, 0.25, 0.5, 0.75, 1.0] {
            assert!(
                (curve.eval(x) - x * x).abs() < 0.03,
                "{x}: {}",
                curve.eval(x)
            );
        }
    }
}

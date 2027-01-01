//! **Update check**: is there a newer PIC release for the package this copy
//! was installed from (#309)?
//!
//! The one place that knows how PIC's versions are ordered, which files each
//! package needs before a release counts as ready, how often to ask, and what
//! is remembered between runs. It only tells; installing stays with the user,
//! their package or their AppImage manager. No GTK here: [`notice`] runs the
//! check in the background and tells the widgets that show it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub(crate) mod notice;

/// Where every package is published.
pub(crate) const RELEASE_PAGE: &str = "https://github.com/froggy744/PIC/releases/latest";
const LATEST_RELEASE: &str = "https://api.github.com/repos/froggy744/PIC/releases/latest";
const DAY: u64 = 24 * 60 * 60;
/// The release Help's "what is new" pages are about
/// (`library_home/setup.rs`); change it when they get new content. Not PIC's
/// own version: a small fix release has no news.
const NEWS: &str = "1.10";

/// This copy's version as released: Cargo stores 1.0.7.1 as 1.0.7+1.
pub(crate) fn current_version() -> String {
    env!("CARGO_PKG_VERSION").replace('+', ".")
}

/// How this copy of PIC was installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Package {
    AppImage,
    Flatpak,
    /// The .deb, .rpm and Arch packages, installed under /opt/pic.
    System,
    /// Built from source (`cargo run`).
    Source,
}

impl Package {
    pub(crate) fn current() -> Self {
        if std::env::var_os("FLATPAK_ID").is_some() {
            Self::Flatpak
        } else if std::env::var_os("APPIMAGE").is_some() {
            Self::AppImage
        } else if std::env::var_os("APPDIR").is_some_and(|dir| dir == "/opt/pic") {
            // Set by the launcher in scripts/build-native-packages.sh.
            Self::System
        } else {
            Self::Source
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::AppImage => "AppImage",
            Self::Flatpak => "Flatpak",
            Self::System => "System package",
            Self::Source => "Native / Cargo",
        }
    }

    /// How the names end of the release files this package is updated from,
    /// on the processor `arch`.
    fn files(self, arch: &str) -> Vec<String> {
        match self {
            Self::AppImage => vec![format!("{arch}.AppImage")],
            Self::Flatpak => vec![format!("{arch}.flatpak")],
            // ARM64 has only a .deb (scripts/build-arm64-deb.sh).
            Self::System if arch == "aarch64" => vec!["_arm64.deb".into()],
            // Uploaded together; PIC does not need to know which one it is.
            Self::System => vec![
                "_amd64.deb".into(),
                format!("{arch}.rpm"),
                format!("{arch}.pkg.tar.zst"),
            ],
            Self::Source => Vec::new(),
        }
    }

    fn advice(self) -> &'static str {
        match self {
            Self::AppImage => "Download the new AppImage, or update it in your AppImage manager.",
            Self::Flatpak => "Download the new Flatpak and open it to install.",
            Self::System => "Download the new package for your system and install it.",
            Self::Source => "Update your source code and build it again.",
        }
    }
}

/// A published release: its tag and the files uploaded so far.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Release {
    tag: String,
    files: Vec<String>,
}

/// Where the latest release comes from: GitHub, or memory in tests.
pub(crate) trait ReleaseSource {
    fn latest(&self) -> anyhow::Result<Release>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    NeverChecked,
    UpToDate,
    /// Released, but this package's file is not uploaded yet.
    Publishing {
        version: String,
    },
    Available {
        version: String,
        advice: &'static str,
    },
}

/// What is remembered between runs. It belongs to the whole app, not to one
/// library, and is shared by the AppImage and the Flatpak.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    automatic: bool,
    checked_at: u64,
    release: Option<Release>,
    /// The release whose notice the user has seen.
    seen: Option<String>,
    /// The [`NEWS`] this user has been shown, or did not need.
    news: Option<String>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            automatic: true,
            checked_at: 0,
            release: None,
            seen: None,
            news: None,
        }
    }
}

pub(crate) struct UpdateCheck {
    file: Option<PathBuf>,
    package: Package,
    /// The processor this copy was built for, as Rust names it.
    arch: &'static str,
    version: String,
    saved: Saved,
}

impl UpdateCheck {
    /// `file` keeps the choice and the last answer; `None` keeps nothing.
    /// A missing or damaged file is a fresh start.
    fn open(file: Option<PathBuf>, package: Package, version: &str) -> Self {
        let saved = file
            .as_deref()
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            file,
            package,
            arch: std::env::consts::ARCH,
            version: version.into(),
            saved,
        }
    }

    pub(crate) fn automatic(&self) -> bool {
        self.saved.automatic
    }

    fn set_automatic(&mut self, automatic: bool) {
        self.saved.automatic = automatic;
        self.save();
    }

    /// Is it time to ask without the user's click? A copy built from source
    /// never asks by itself.
    fn due(&self, now: u64) -> bool {
        let since = now.checked_sub(self.saved.checked_at);
        self.saved.automatic
            && self.package != Package::Source
            && since.is_none_or(|seconds| seconds >= DAY)
    }

    fn record(&mut self, now: u64, release: Release) {
        self.saved.checked_at = now;
        self.saved.release = Some(release);
        self.save();
    }

    /// Worked out from the last answer each time, so it is right after PIC
    /// itself was updated and for each package sharing the file.
    pub(crate) fn status(&self) -> Status {
        let Some(release) = &self.saved.release else {
            return Status::NeverChecked;
        };
        // A tag that is not a version (an old "rc4") is never an update.
        if order(&release.tag).is_none_or(|latest| Some(latest) <= order(&self.version)) {
            return Status::UpToDate;
        }
        let version = release.tag.trim_start_matches(['v', 'V']).to_owned();
        let ready = self
            .package
            .files(self.arch)
            .iter()
            .all(|ending| release.files.iter().any(|file| file.ends_with(ending)));
        if ready {
            Status::Available {
                version,
                advice: self.package.advice(),
            }
        } else {
            Status::Publishing { version }
        }
    }

    /// An available release whose notice the user has not seen yet.
    fn unseen(&self) -> bool {
        matches!(self.status(), Status::Available { .. })
            && self.saved.seen.as_ref() != self.saved.release.as_ref().map(|release| &release.tag)
    }

    fn mark_seen(&mut self) {
        if self.unseen() {
            self.saved.seen = self
                .saved
                .release
                .as_ref()
                .map(|release| release.tag.clone());
            self.save();
        }
    }

    /// At a start of PIC: whether to show what is new, once after an update.
    /// PIC 1.0.9 and older left no version behind, so a library with photos
    /// tells that somebody used PIC before; a new user meets the same pages in
    /// the introduction.
    fn take_news(&mut self, library_has_photos: bool) -> bool {
        if self.saved.news.as_deref() == Some(NEWS) {
            return false;
        }
        self.saved.news = Some(NEWS.into());
        self.save();
        library_has_photos
    }

    fn save(&self) {
        if let Some(file) = &self.file {
            if let Err(error) = write(file, &self.saved) {
                eprintln!("Could not save the update check: {error:#}");
            }
        }
    }
}

fn write(file: &Path, saved: &Saved) -> anyhow::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temporary = file.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_vec_pretty(saved)?)?;
    std::fs::rename(&temporary, file)?;
    Ok(())
}

/// The sort key of a PIC version or tag: 1.0.7 < 1.0.7.1 < 1.0.8-alpha <
/// 1.0.8 = v1.0.8.0. `None` when it is not a version.
fn order(version: &str) -> Option<(Vec<u32>, bool, String)> {
    let version = version.trim_start_matches(['v', 'V']);
    let (numbers, suffix) = version.split_once('-').unwrap_or((version, ""));
    let mut numbers = numbers
        .split('.')
        .map(|number| number.parse().ok())
        .collect::<Option<Vec<u32>>>()?;
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    Some((numbers, suffix.is_empty(), suffix.to_owned()))
}

/// GitHub's latest release, pre-releases and drafts left out by GitHub. The
/// request says nothing about the user or their library.
struct GitHub;

impl ReleaseSource for GitHub {
    fn latest(&self) -> anyhow::Result<Release> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(20)))
            .https_only(true)
            .build()
            .into();
        let mut response = agent
            .get(LATEST_RELEASE)
            .header("User-Agent", "PIC update check")
            .header("Accept", "application/vnd.github+json")
            .call()?;
        parse_release(
            &response
                .body_mut()
                .with_config()
                .limit(1 << 20)
                .read_to_string()?,
        )
    }
}

fn parse_release(answer: &str) -> anyhow::Result<Release> {
    #[derive(Deserialize)]
    struct Answer {
        tag_name: String,
        assets: Vec<Asset>,
    }
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        state: String,
    }
    let answer: Answer = serde_json::from_str(answer)?;
    Ok(Release {
        tag: answer.tag_name,
        files: answer
            .assets
            .into_iter()
            .filter(|asset| asset.state == "uploaded")
            .map(|asset| asset.name)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn release(tag: &str, files: &[&str]) -> Release {
        Release {
            tag: tag.into(),
            files: files.iter().map(|file| file.to_string()).collect(),
        }
    }

    fn check(package: Package, version: &str) -> UpdateCheck {
        UpdateCheck {
            arch: "x86_64",
            ..UpdateCheck::open(None, package, version)
        }
    }

    /// What an AppImage of `version` says when `tag` is the latest release.
    fn announced(version: &str, tag: &str) -> bool {
        let mut check = check(Package::AppImage, version);
        check.record(NOW, release(tag, &["PIC-x86_64.AppImage"]));
        matches!(check.status(), Status::Available { .. })
    }

    #[test]
    fn only_a_newer_release_is_announced() {
        for (version, tag) in [
            ("1.0.7.1", "v1.0.8"),
            ("1.0.7", "v1.0.7.1"),
            ("1.0.9", "v1.0.10"),
            ("1.0.8-alpha", "v1.0.8"),
            ("1.0.8", "V1.1.0"),
        ] {
            assert!(announced(version, tag), "{version} -> {tag}");
        }
        for (version, tag) in [
            ("1.0.8", "v1.0.8"),
            ("1.0.8-alpha", "v1.0.7.1"),
            ("1.0.8", "v1.0.8-alpha"),
            ("1.0.8", "v1.0.8.0"),
            ("1.0.8", "rc4"),
        ] {
            assert!(!announced(version, tag), "{version} -> {tag}");
        }
    }

    #[test]
    fn a_release_waits_for_this_package_s_files() {
        let files = ["PIC-1.0.9-x86_64.AppImage", "pic-rs_1.0.9-1_amd64.deb"];
        for (package, ready) in [
            (Package::AppImage, true),
            (Package::Flatpak, false),
            (Package::System, false),
            (Package::Source, true),
        ] {
            let mut check = check(package, "1.0.8");
            check.record(NOW, release("v1.0.9", &files));
            let version = "1.0.9".to_owned();
            let expected = if ready {
                Status::Available {
                    version,
                    advice: package.advice(),
                }
            } else {
                Status::Publishing { version }
            };
            assert_eq!(check.status(), expected, "{package:?}");
        }
    }

    /// The names as they are uploaded, with an ARM64 .deb beside them.
    #[test]
    fn a_file_for_another_processor_does_not_count() {
        const INTEL: [&str; 5] = [
            "PIC-1.11.0-15d935ea8c-x86_64.AppImage",
            "PIC-1.11.0-15d935ea8c-x86_64.flatpak",
            "pic-rs-1.11.0-1-x86_64.pkg.tar.zst",
            "pic-rs-1.11.0-1.x86_64.rpm",
            "pic-rs_1.11.0-1_amd64.deb",
        ];
        const ARM: &str = "pic-rs_1.11.0-1_arm64.deb";
        let announced = |arch, package, files: &[&str]| {
            let mut check = UpdateCheck {
                arch,
                ..check(package, "1.10.0")
            };
            check.record(NOW, release("v1.11.0", files));
            matches!(check.status(), Status::Available { .. })
        };
        let both = [&INTEL[..], &[ARM]].concat();
        let arm_first = [&INTEL[..4], &[ARM]].concat();

        assert!(!announced("aarch64", Package::System, &INTEL));
        assert!(announced("aarch64", Package::System, &both));
        assert!(!announced("aarch64", Package::AppImage, &both));
        assert!(!announced("aarch64", Package::Flatpak, &both));

        assert!(!announced("x86_64", Package::System, &arm_first));
        for package in [Package::System, Package::AppImage, Package::Flatpak] {
            assert!(announced("x86_64", package, &INTEL), "{package:?}");
            assert!(announced("x86_64", package, &both), "{package:?}");
        }
    }

    #[test]
    fn it_asks_once_a_day_and_never_when_turned_off_or_built_from_source() {
        let mut check = check(Package::Flatpak, "1.0.8");
        assert_eq!(check.status(), Status::NeverChecked);
        assert!(check.due(NOW));
        check.record(NOW, release("v1.0.8", &[]));
        assert_eq!(check.status(), Status::UpToDate);
        assert!(!check.due(NOW + 86_399));
        assert!(check.due(NOW + 86_400));
        assert!(check.due(NOW - 10), "the clock was set back");
        check.set_automatic(false);
        assert!(!check.due(NOW + 86_400));
        assert!(!super::tests::check(Package::Source, "1.0.8").due(NOW));
    }

    #[test]
    fn choice_and_seen_notice_survive_a_restart_until_the_next_release() {
        let folder = std::env::temp_dir().join(format!("pic-update-check-{}", std::process::id()));
        let file = folder.join("updates.json");
        let open = |version| UpdateCheck::open(Some(file.clone()), Package::AppImage, version);
        let file_name = format!("PIC-{}.AppImage", std::env::consts::ARCH);
        let files = [file_name.as_str()];

        let mut first = open("1.0.8");
        assert!(first.automatic() && !first.unseen());
        first.record(NOW, release("v1.0.9", &files));
        assert!(first.unseen());
        first.mark_seen();
        first.set_automatic(false);

        let mut second = open("1.0.8");
        assert!(!second.automatic() && !second.unseen());
        assert!(matches!(second.status(), Status::Available { .. }));
        second.record(NOW, release("v1.1.0", &files));
        assert!(second.unseen());
        assert_eq!(open("1.1.0").status(), Status::UpToDate, "after updating");

        std::fs::write(&file, "not json").unwrap();
        assert!(open("1.0.8").automatic(), "a damaged file is a fresh start");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn news_is_shown_once_after_an_update_and_never_to_a_new_user() {
        let folder = std::env::temp_dir().join(format!("pic-news-{}", std::process::id()));
        let file = folder.join("updates.json");
        let open = || UpdateCheck::open(Some(file.clone()), Package::AppImage, "1.10.0");
        std::fs::create_dir_all(&folder).unwrap();

        // As PIC 1.0.9 left it.
        let old = r#"{"automatic":false,"checked_at":5,"release":null,"seen":"v1.0.9"}"#;
        std::fs::write(&file, old).unwrap();
        assert!(open().take_news(true));
        assert!(!open().take_news(true), "once");
        assert!(!open().automatic(), "the other choices stay");

        std::fs::remove_file(&file).unwrap();
        assert!(!open().take_news(false), "a new user");
        assert!(!open().take_news(true), "who has photos by now");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn github_s_answer_lists_only_finished_uploads() {
        let answer = r#"{"tag_name":"v1.0.9","draft":false,"assets":[
            {"name":"PIC-1.0.9-x86_64.AppImage","state":"uploaded","size":62626296},
            {"name":"PIC-1.0.9-x86_64.flatpak","state":"starter","size":0}]}"#;
        assert_eq!(
            parse_release(answer).unwrap(),
            release("v1.0.9", &["PIC-1.0.9-x86_64.AppImage"])
        );
        assert!(parse_release(r#"{"message":"Not Found"}"#).is_err());
    }

    /// Asks the real GitHub: run by hand, by name.
    #[test]
    #[ignore = "needs the internet"]
    fn github_answers_with_the_latest_release() {
        let latest = GitHub.latest().unwrap();
        assert!(order(&latest.tag).is_some(), "{latest:?}");
        assert!(
            latest.files.iter().any(|file| file.ends_with(".AppImage")),
            "{latest:?}"
        );
    }
}

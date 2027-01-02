//! One SQL predicate for browsing and metadata facets. Never reads original files.
use super::*;
use rusqlite::types::Value;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SETTING: &str = "photo-metadata-filters";
pub const MISSING: &str = "\u{2400}";

/// When the camera took the photo. Photos from before the expanded EXIF fields
/// have it in `taken_at` only; a file date there is written "…T…" and is no
/// capture date.
macro_rules! captured {
    () => {
        "COALESCE(m.captured_at,CASE WHEN mp.taken_at GLOB '????-??-?? *' THEN mp.taken_at END)"
    };
}
/// The capture date and time in terms of `mp` (photos) and `m`
/// (photo_metadata), for queries outside this module.
pub(super) const CAPTURED: &str = captured!();

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Field {
    Camera,
    CameraMake,
    Lens,
    LensMake,
    Iso,
    Aperture,
    Shutter,
    FocalLength,
    CaptureDate,
    /// Time of day the photo was taken, whatever the date.
    CaptureTime,
    FileType,
    /// Photos or videos.
    Kind,
    Rating,
    Files,
    Flash,
    Exposure,
    WhiteBalance,
    Width,
    Height,
    Orientation,
    Gps,
    Favorite,
    Edited,
    Metadata,
    /// The imported folder a photo belongs to, derived from `photos.folder_id`.
    SourceFolder,
    /// User-authored tags are stored in scrapbook_details for every photo.
    Tags,
    /// Clock blocks of the time of day ("09:00-09:29"), any date. Only a
    /// new Smart Album's condition, never a filter panel category: each
    /// chosen block becomes its own album (`db::plan_time_block_albums`),
    /// saved as Capture date and Capture time rules. Not in [`Field::ALL`].
    TimeBlocks,
    /// The month a photo was taken in ("01".."12"), whatever the year. A
    /// Smart Album condition only, not in [`Field::ALL`].
    CaptureMonth,
    /// The year a photo was taken in. As [`Field::CaptureMonth`].
    CaptureYear,
    /// Years that each become an album of their own. Only a new Smart
    /// Album's condition, as [`Field::TimeBlocks`]: saved as Capture year
    /// rules (`db::plan_albums`).
    YearAlbums,
    /// As [`Field::YearAlbums`], for months ("01".."12"): of each chosen year
    /// when both are used, otherwise whatever the year.
    MonthAlbums,
}
impl Field {
    pub const ALL: [Self; 26] = [
        Self::Camera,
        Self::CameraMake,
        Self::Lens,
        Self::LensMake,
        Self::Iso,
        Self::Aperture,
        Self::Shutter,
        Self::FocalLength,
        Self::CaptureDate,
        Self::CaptureTime,
        Self::FileType,
        Self::Kind,
        Self::Rating,
        Self::Files,
        Self::Flash,
        Self::Exposure,
        Self::WhiteBalance,
        Self::Width,
        Self::Height,
        Self::Orientation,
        Self::Gps,
        Self::Favorite,
        Self::Edited,
        Self::Metadata,
        Self::SourceFolder,
        Self::Tags,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => "Camera",
            Self::CameraMake => "Camera manufacturer",
            Self::Lens => "Lens",
            Self::LensMake => "Lens manufacturer",
            Self::Iso => "ISO",
            Self::Aperture => "Aperture",
            Self::Shutter => "Shutter speed",
            Self::FocalLength => "Focal length",
            Self::CaptureDate => "Capture date",
            Self::CaptureTime => "Capture time",
            Self::FileType => "File type",
            Self::Kind => "Photos or videos",
            Self::Rating => "Rating",
            Self::Files => "Files",
            Self::Flash => "Flash used",
            Self::Exposure => "Exposure compensation",
            Self::WhiteBalance => "White balance",
            Self::Width => "Width (pixels)",
            Self::Height => "Height (pixels)",
            Self::Orientation => "Orientation",
            Self::Gps => "GPS",
            Self::Favorite => "Favourite",
            Self::Edited => "Edited",
            Self::Metadata => "EXIF metadata",
            Self::SourceFolder => "Source folder",
            Self::Tags => "Tags",
            Self::TimeBlocks => "Time blocks",
            Self::CaptureMonth => "Capture month",
            Self::CaptureYear => "Capture year",
            Self::YearAlbums => "Album per year",
            Self::MonthAlbums => "Album per month",
        }
    }
    /// A condition that makes several albums and is never saved in one.
    pub fn makes_albums(self) -> bool {
        matches!(
            self,
            Self::TimeBlocks | Self::YearAlbums | Self::MonthAlbums
        )
    }
    pub fn numeric(self) -> bool {
        matches!(
            self,
            Self::Iso
                | Self::Aperture
                | Self::Shutter
                | Self::FocalLength
                | Self::Exposure
                | Self::Width
                | Self::Height
        )
    }
    pub fn expression(self) -> &'static str {
        match self {
            Self::Camera => "COALESCE(m.camera_key,NULLIF(lower(trim(mp.camera)),''))",
            Self::CameraMake => "m.camera_make_key",
            Self::Lens => "COALESCE(m.lens_key,NULLIF(lower(trim(mp.lens)),''))",
            Self::LensMake => "m.lens_make_key",
            Self::Iso => "NULLIF(mp.iso,0)",
            Self::Aperture => "NULLIF(mp.aperture,0)",
            Self::Shutter => "NULLIF(mp.shutter_speed,0)",
            Self::FocalLength => "NULLIF(mp.focal_length,0)",
            Self::CaptureDate => concat!("substr(", captured!(), ",1,10)"),
            // Values and facets are whole hours ("00".."23"); ranges compare
            // `range_expression`'s "HH:MM".
            Self::CaptureTime => concat!(
                "(SELECT CASE WHEN substr(d,12,2) GLOB '[0-2][0-9]' THEN substr(d,12,2) END FROM (SELECT ",
                captured!(),
                " AS d))"
            ),
            Self::FileType => "m.file_type",
            Self::Kind => "CASE WHEN mp.clip_ms IS NULL THEN 'photo' ELSE 'video' END",
            Self::Rating => "mp.rating",
            Self::Files => "NULL",
            Self::Flash => "m.flash",
            Self::Exposure => "mp.exposure_bias",
            Self::WhiteBalance => "m.white_balance",
            Self::Width => "NULLIF(mp.width,0)",
            Self::Height => "NULLIF(mp.height,0)",
            Self::Orientation => "CASE WHEN mp.width IS NULL OR mp.height IS NULL OR mp.width<=0 OR mp.height<=0 THEN 'Unknown' WHEN mp.width<mp.height THEN 'Portrait' WHEN mp.width>mp.height THEN 'Landscape' ELSE 'Square' END",
            Self::Gps => "m.gps",
            Self::Favorite => "mp.favorite",
            Self::Edited => "(mp.edit_recipe != '' OR mp.rotation != 0)",
            Self::Metadata => "m.has_exif",
            // Both predicate and facet builders provide this join.
            Self::SourceFolder => "sf.path",
            // Tags are a set, so clauses()/facets() must handle them using
            // json_each rather than treating the whole array as one value.
            Self::Tags => "NULL",
            Self::TimeBlocks => Self::CaptureTime.range_expression(),
            Self::CaptureMonth | Self::MonthAlbums => concat!(
                "(SELECT CASE WHEN substr(d,6,2) BETWEEN '01' AND '12' THEN substr(d,6,2) END FROM (SELECT ",
                captured!(),
                " AS d))"
            ),
            Self::CaptureYear | Self::YearAlbums => concat!(
                "(SELECT CASE WHEN substr(d,1,4) GLOB '[12][0-9][0-9][0-9]' THEN substr(d,1,4) END FROM (SELECT ",
                captured!(),
                " AS d))"
            ),
        }
    }
    /// Whether the field takes min/max bounds.
    pub fn ranged(self) -> bool {
        self.numeric() || matches!(self, Self::CaptureDate | Self::CaptureTime)
    }
    /// What min/max bounds compare against. Capture time compares "HH:MM"
    /// (EXIF times are stored as "HH-MM-SS"), every other field its value.
    fn range_expression(self) -> &'static str {
        match self {
            Self::CaptureTime => concat!(
                "(SELECT CASE WHEN substr(d,12,5) GLOB '[0-2][0-9][-:][0-5][0-9]' THEN replace(substr(d,12,5),'-',':') END FROM (SELECT ",
                captured!(),
                " AS d))"
            ),
            _ => self.expression(),
        }
    }
    pub fn display(self, value: &str) -> String {
        if value == MISSING {
            return if matches!(self, Self::Metadata | Self::Gps) {
                "Not indexed / unknown"
            } else {
                "Missing / unknown"
            }
            .into();
        }
        if self == Self::Kind {
            return if value == "video" { "Videos" } else { "Photos" }.into();
        }
        if self == Self::Rating {
            return match value {
                "0" => "Unrated".into(),
                "1" => "1 star".into(),
                "2" => "2 stars".into(),
                "3" => "3 stars".into(),
                "4" => "4 stars".into(),
                "5" => "5 stars".into(),
                _ => value.into(),
            };
        }
        if self == Self::TimeBlocks {
            return match parse_time_block(value) {
                Ok((start, end)) => format!("{start} – {end}"),
                Err(_) => value.into(),
            };
        }
        if matches!(self, Self::CaptureMonth | Self::MonthAlbums) {
            const MONTHS: [&str; 12] = [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ];
            return match value.parse::<usize>() {
                Ok(month @ 1..=12) => MONTHS[month - 1].into(),
                _ => value.into(),
            };
        }
        if self == Self::CaptureTime {
            return match value.parse::<u8>() {
                Ok(hour) if hour < 24 => format!("{hour:02}:00 – {hour:02}:59"),
                _ => value.into(),
            };
        }
        if matches!(
            self,
            Self::Flash | Self::Gps | Self::Favorite | Self::Edited | Self::Metadata
        ) {
            return match (self, value) {
                (Self::Gps | Self::Metadata, "1") => "Present",
                (Self::Gps | Self::Metadata, "0") => "Missing",
                (_, "1") => "Yes",
                (_, "0") => "No",
                _ => value,
            }
            .into();
        }
        if let Ok(number) = value.parse::<f64>() {
            return match self {
                Self::Aperture => format!("f/{number}"),
                Self::Shutter if number > 0.0 && number < 1.0 => format!("1/{:.0} s", 1.0 / number),
                Self::Shutter => format!("{number} s"),
                Self::FocalLength => format!("{number} mm"),
                Self::Exposure => format!("{number:+} EV"),
                _ => value.into(),
            };
        }
        value.into()
    }
}

/// A time-of-day bound as "HH:MM": accepts "6", "06", "6:30" or "06:30".
fn parse_time_of_day(input: &str) -> Result<String> {
    let (hour, minute) = input.split_once(':').unwrap_or((input, "0"));
    let parsed = hour
        .trim()
        .parse::<u32>()
        .ok()
        .zip(minute.trim().parse::<u32>().ok())
        .filter(|(h, m)| *h < 24 && *m < 60 && !minute.trim().is_empty());
    let (hour, minute) =
        parsed.ok_or_else(|| anyhow::anyhow!("Enter a time as HH:MM, e.g. 06:30"))?;
    Ok(format!("{hour:02}:{minute:02}"))
}

/// A Time blocks value: inclusive "HH:MM-HH:MM" start and end.
pub fn parse_time_block(value: &str) -> Result<(String, String)> {
    let (start, end) = value
        .split_once('-')
        .ok_or_else(|| anyhow::anyhow!("A time block is HH:MM-HH:MM"))?;
    let (start, end) = (parse_time_of_day(start)?, parse_time_of_day(end)?);
    anyhow::ensure!(start <= end, "A time block cannot pass midnight");
    Ok((start, end))
}

/// The clock blocks of `minutes` (30 or 60) that photos in the library were
/// taken in, any date, in time order, as Time blocks values with counts.
pub fn time_block_facets(c: &Connection, minutes: u32) -> Result<Vec<Facet>> {
    anyhow::ensure!(minutes > 0 && 1440 % minutes == 0, "Unsupported time block");
    let time = Field::CaptureTime.range_expression();
    let start = format!(
        "(CAST(substr({time},1,2) AS INTEGER)*60+CAST(substr({time},4,2) AS INTEGER))/{minutes}*{minutes}"
    );
    let mut stmt = c.prepare(&format!(
        "SELECT {start}, COUNT(*) FROM photos mp LEFT JOIN photo_metadata m ON m.photo_id=mp.id
         WHERE mp.trashed=0 AND {time} IS NOT NULL AND substr({time},1,2) < '24'
         GROUP BY 1 ORDER BY 1"
    ))?;
    let clock = |m: u32| format!("{:02}:{:02}", m / 60, m % 60);
    let rows = stmt.query_map([], |r| {
        let start = r.get::<_, u32>(0)?;
        Ok(Facet {
            value: format!("{}-{}", clock(start), clock(start + minutes - 1)),
            count: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    pub values: Vec<String>,
    pub min: Option<String>,
    pub max: Option<String>,
}
impl Selection {
    pub fn is_empty(&self) -> bool {
        self.values.is_empty() && self.min.is_none() && self.max.is_none()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Filters {
    pub categories: BTreeMap<Field, Selection>,
}
impl Filters {
    pub fn is_empty(&self) -> bool {
        self.categories.values().all(Selection::is_empty)
    }
    pub fn load(c: &Connection) -> Self {
        setting(c, SETTING)
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, c: &Connection) -> Result<()> {
        set_setting(c, SETTING, &serde_json::to_string(self)?)
    }
    pub fn toggle(&mut self, field: Field, value: String, active: bool) {
        let selection = self.categories.entry(field).or_default();
        selection.values.retain(|v| v != &value);
        if active {
            selection.values.push(value);
        }
        if selection.is_empty() {
            self.categories.remove(&field);
        }
    }
    pub fn range(&mut self, field: Field, min: &str, max: &str) -> Result<()> {
        anyhow::ensure!(field.ranged(), "This field has no range");
        let mut values = Vec::new();
        for input in [min, max] {
            let mut value = input.trim().to_owned();
            if !value.is_empty() {
                if field == Field::CaptureDate {
                    chrono::NaiveDate::parse_from_str(&value, "%Y-%m-%d")?;
                } else if field == Field::CaptureTime {
                    value = parse_time_of_day(&value)?;
                } else {
                    anyhow::ensure!(value.parse::<f64>()?.is_finite(), "Enter a finite number");
                }
            }
            values.push((!value.is_empty()).then_some(value));
        }
        // A time range may pass midnight (22:00 to 02:00); others may not.
        if let (Some(a), Some(b), false) = (&values[0], &values[1], field == Field::CaptureTime) {
            anyhow::ensure!(
                if field.numeric() {
                    a.parse::<f64>()? <= b.parse::<f64>()?
                } else {
                    a <= b
                },
                "Minimum must not exceed maximum"
            );
        }
        let selection = self.categories.entry(field).or_default();
        selection.min = values[0].clone();
        selection.max = values[1].clone();
        if selection.is_empty() {
            self.categories.remove(&field);
        }
        Ok(())
    }
    fn clauses(&self, first: usize) -> (String, Vec<Value>) {
        self.clauses_reading(first, &mut |expression| expression.to_owned())
    }
    /// The conditions with each field's expression as `read` names it, so
    /// many albums can share values worked out once ([`count_each`]).
    fn clauses_reading(
        &self,
        first: usize,
        read: &mut dyn FnMut(&'static str) -> String,
    ) -> (String, Vec<Value>) {
        let mut args = Vec::new();
        let mut and = Vec::new();
        for (field, selection) in &self.categories {
            let expr = if selection.values.is_empty() || *field == Field::Tags {
                String::new()
            } else {
                read(field.expression())
            };
            let mut or = Vec::new();
            let mut listed = Vec::new();
            for value in &selection.values {
                if *field == Field::Tags {
                    if value == MISSING {
                        or.push(
                            "NOT EXISTS (SELECT 1 FROM scrapbook_details sd
                            JOIN json_each(sd.tags) jt ON 1=1
                            WHERE sd.photo_id=mp.id)"
                                .to_string(),
                        );
                    } else {
                        let n = first + args.len();
                        args.push(Value::Text(value.clone()));
                        or.push(format!(
                            "EXISTS (SELECT 1 FROM scrapbook_details sd
                            JOIN json_each(sd.tags) jt ON 1=1
                            WHERE sd.photo_id=mp.id AND jt.value=?{n})"
                        ));
                    }
                } else if *field == Field::TimeBlocks {
                    let (start, end) = parse_time_block(value).unwrap_or_default();
                    let n = first + args.len();
                    args.push(Value::Text(start));
                    args.push(Value::Text(end));
                    or.push(format!("{expr} BETWEEN ?{n} AND ?{}", n + 1));
                } else if value == MISSING {
                    or.push(format!("{expr} IS NULL"));
                } else if *field == Field::SourceFolder {
                    let n = first + args.len();
                    args.push(Value::Text(value.clone()));
                    or.push(format!(
                        "mp.folder_id IN (WITH RECURSIVE descendants(id) AS (
                            SELECT id FROM folders WHERE path = ?{n}
                            UNION SELECT child.id FROM folders child JOIN descendants d ON child.parent_id = d.id
                        ) SELECT id FROM descendants)"
                    ));
                } else {
                    let n = first + args.len();
                    args.push(Value::Text(value.clone()));
                    listed.push(format!("?{n}"));
                }
            }
            // One list, so the expression is worked out once per photo
            // however many values are chosen.
            if !listed.is_empty() {
                or.push(format!("CAST({expr} AS TEXT) IN ({})", listed.join(",")));
            }
            if !or.is_empty() {
                and.push(format!("({})", or.join(" OR ")));
            }
            let range_expr = if selection.min.is_some() || selection.max.is_some() {
                read(field.range_expression())
            } else {
                String::new()
            };
            let mut bounds = Vec::new();
            for (value, op) in [(&selection.min, ">="), (&selection.max, "<=")] {
                if let Some(value) = value {
                    let n = first + args.len();
                    args.push(Value::Text(value.clone()));
                    let bound = if field.numeric() {
                        format!("CAST(?{n} AS REAL)")
                    } else {
                        format!("?{n}")
                    };
                    bounds.push(format!("{range_expr} {op} {bound}"));
                }
            }
            let overnight = *field == Field::CaptureTime
                && matches!((&selection.min, &selection.max), (Some(a), Some(b)) if a > b);
            if overnight {
                and.push(format!("({})", bounds.join(" OR ")));
            } else {
                and.extend(bounds);
            }
        }
        (
            if and.is_empty() {
                "1".into()
            } else {
                and.join(" AND ")
            },
            args,
        )
    }
    /// The metadata filters in terms of `p`, parameters numbered from
    /// `first`. No rating: that is the browse scope's (`BrowseScope::narrowing`)
    /// or a Smart Album's (`AlbumRules::predicate`).
    pub fn predicate(&self, first: usize) -> (String, Vec<Value>) {
        if self.is_empty() {
            return ("1".into(), vec![]);
        }
        let (sql, args) = self.clauses(first);
        (
            format!("p.id IN (SELECT mp.id {FILTERED} WHERE {sql})"),
            args,
        )
    }
    /// [`Self::predicate`] for a query about one photo: it reads that photo
    /// only. Over many photos it is about twice as slow.
    fn photo_predicate(&self, first: usize) -> (String, Vec<Value>) {
        if self.is_empty() {
            return ("1".into(), vec![]);
        }
        let (sql, args) = self.clauses(first);
        (
            format!("EXISTS (SELECT 1 {FILTERED} WHERE mp.id=p.id AND ({sql}))"),
            args,
        )
    }
}

/// The tables a filter's clauses read.
const FILTERED: &str = "FROM photos mp LEFT JOIN photo_metadata m ON m.photo_id=mp.id LEFT JOIN folders sf ON sf.id=mp.folder_id";

/// Rating choices a Smart Album can save. The Files choices
/// ([`super::FilesChoice`]) share the rating setting but are not SQL, so they
/// never are.
pub const RULE_RATINGS: [&str; 8] = ["unrated", "stars", "0", "1", "2", "3", "4", "5"];

/// The saved membership rules of a Smart Album: an independent copy of
/// supported filter state. Unlike [`Filters`], the rating choice is
/// serialized, so a saved album keeps it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AlbumRules {
    #[serde(default)]
    pub categories: BTreeMap<Field, Selection>,
    #[serde(default)]
    pub rating: String,
}

/// What [`AlbumRules::capture`] could not keep from the browsing filters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unsaved {
    /// The Files choice (Online, Offline, Missing or Corrupt photos), when one was active.
    pub files: Option<&'static str>,
}

impl AlbumRules {
    /// Copy the supported part of what is being browsed: the metadata
    /// filters and the rating the view uses (`BrowseScope::effective_rating`).
    /// The copy is independent: later browsing changes leave it alone.
    pub fn capture(scope: &super::BrowseScope) -> (Self, Unsaved) {
        let mut categories = scope.filters.categories.clone();
        categories.remove(&Field::Files);
        categories.retain(|_, selection| !selection.is_empty());
        let rating = scope.effective_rating();
        let files = rating.files_choice().map(|choice| choice.row().name);
        let rating = if RULE_RATINGS.contains(&rating.key()) {
            rating.key().to_owned()
        } else {
            String::new()
        };
        (Self { categories, rating }, Unsaved { files })
    }
    pub fn is_empty(&self) -> bool {
        self.rating.is_empty() && self.categories.values().all(Selection::is_empty)
    }
    /// A saved album needs at least one rule, and every rule must be one the
    /// filter predicate supports. Anything else is rejected rather than
    /// matched loosely, so a damaged album never shows the whole library.
    pub fn validate(&self) -> Result<()> {
        anyhow::ensure!(!self.is_empty(), "A Smart Album needs at least one rule");
        anyhow::ensure!(
            self.rating.is_empty() || RULE_RATINGS.contains(&self.rating.as_str()),
            "Unsupported rating rule"
        );
        for (field, selection) in &self.categories {
            anyhow::ensure!(
                *field != Field::Files,
                "Online, offline and corrupt photos cannot be saved in a Smart Album"
            );
            anyhow::ensure!(
                !selection.is_empty(),
                "The {} rule has no value",
                field.label()
            );
            anyhow::ensure!(
                selection
                    .values
                    .iter()
                    .all(|value| !value.trim().is_empty()),
                "The {} rule has an empty value",
                field.label()
            );
            if *field == Field::TimeBlocks {
                anyhow::ensure!(
                    selection.min.is_none() && selection.max.is_none(),
                    "Time blocks have no range"
                );
                for value in &selection.values {
                    parse_time_block(value)?;
                }
            }
            if selection.min.is_some() || selection.max.is_some() {
                let mut check = Filters::default();
                check.range(
                    *field,
                    selection.min.as_deref().unwrap_or(""),
                    selection.max.as_deref().unwrap_or(""),
                )?;
            }
        }
        Ok(())
    }
    /// Read saved rules; invalid or unsupported rules are an error.
    pub fn parse(json: &str) -> Result<Self> {
        let rules: Self = serde_json::from_str(json)?;
        rules.validate()?;
        Ok(rules)
    }
    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }
    /// The metadata part of the rules.
    pub fn to_filters(&self) -> Filters {
        Filters {
            categories: self.categories.clone(),
        }
    }
    /// The saved rating rule, typed. Saved spellings ("unrated", "stars",
    /// "0".."5") all read; "" is no rule.
    pub fn rating_filter(&self) -> super::RatingFilter {
        super::RatingFilter::from_key(&self.rating)
    }
    /// The whole library narrowed by these rules, for the rules editor.
    pub fn to_scope(&self) -> super::BrowseScope {
        super::BrowseScope::library(self.to_filters(), self.rating_filter())
    }
    /// Membership in terms of `p`, parameters numbered from `first`.
    pub fn predicate(&self, first: usize) -> (String, Vec<Value>) {
        self.with_rating(self.to_filters().predicate(first))
    }
    /// [`Self::predicate`] for a query about one photo.
    pub fn photo_predicate(&self, first: usize) -> (String, Vec<Value>) {
        self.with_rating(self.to_filters().photo_predicate(first))
    }
    fn with_rating(&self, (metadata, args): (String, Vec<Value>)) -> (String, Vec<Value>) {
        (
            format!("({metadata}) AND {}", self.rating_filter().sql("p")),
            args,
        )
    }
}

/// How many photos each of `rules` matches, narrowed by `browse` (a condition
/// over `p` whose parameters are numbered from 1). The same conditions as
/// [`AlbumRules::predicate`], but the library is read once for many albums and
/// each field's value is worked out once per photo.
pub(super) fn count_each(
    c: &Connection,
    (browse, browse_args): (&str, &[Value]),
    rules: &[AlbumRules],
) -> Result<Vec<i64>> {
    // Well within SQLite's limits on columns and parameters.
    const ALBUMS: usize = 200;
    const PARAMETERS: usize = 10_000;
    let mut counts = Vec::with_capacity(rules.len());
    while counts.len() < rules.len() {
        let mut args = browse_args.to_vec();
        let mut read: Vec<&'static str> = Vec::new();
        let mut columns = Vec::new();
        for rules in &rules[counts.len()..] {
            if columns.len() == ALBUMS || (!columns.is_empty() && args.len() > PARAMETERS) {
                break;
            }
            let (sql, values) =
                rules
                    .to_filters()
                    .clauses_reading(args.len() + 1, &mut |expression| {
                        let known = read.iter().position(|known| *known == expression);
                        let index = known.unwrap_or_else(|| {
                            read.push(expression);
                            read.len() - 1
                        });
                        format!("mp.v{index}")
                    });
            args.extend(values);
            let rating = rules.rating_filter().sql("mp");
            columns.push(format!("COUNT(CASE WHEN ({sql}) AND {rating} THEN 1 END)"));
        }
        let values: String = read
            .iter()
            .enumerate()
            .map(|(index, expression)| format!(",{expression} AS v{index}"))
            .collect();
        let sql = format!(
            "WITH valued AS {} (
                SELECT mp.id AS id,mp.folder_id AS folder_id,mp.rating AS rating{values} {FILTERED}
                WHERE mp.trashed=0 AND mp.id IN (SELECT p.id FROM photos p WHERE {browse})
             ) SELECT {} FROM valued mp",
            if columns.len() > 1 {
                "MATERIALIZED"
            } else {
                ""
            },
            columns.join(",")
        );
        let found = c.query_row(&sql, rusqlite::params_from_iter(args), |row| {
            (0..columns.len())
                .map(|column| row.get::<_, i64>(column))
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        counts.extend(found);
    }
    Ok(counts)
}

#[derive(Debug, Clone)]
pub struct Facet {
    pub value: String,
    pub count: i64,
}

/// Counts per value of `field` over what `scope` browses, ignoring the
/// scope's own selection for that field (and, for Rating, the toolbar
/// rating; a Ratings destination keeps its own).
pub fn facets(c: &Connection, scope: &super::BrowseScope, field: Field) -> Result<Vec<Facet>> {
    let mut other = scope.filters.clone();
    other.categories.remove(&field);
    let mut scope = scope.with_filters(other);
    if field == Field::Rating {
        scope.rating = super::RatingFilter::All;
    }
    let mut params = Vec::new();
    let membership = scope.predicate(c, &mut params)?;
    let expr = if field == Field::Tags {
        "NULLIF(TRIM(jt.value),'')"
    } else {
        field.expression()
    };
    let tags_join = if field == Field::Tags {
        "LEFT JOIN scrapbook_details sd ON sd.photo_id=mp.id
         LEFT JOIN json_each(CASE WHEN json_valid(sd.tags) THEN sd.tags ELSE '[]' END) jt ON 1=1"
    } else {
        ""
    };
    let sql=format!("SELECT CAST({expr} AS TEXT),COUNT(DISTINCT mp.id) FROM photos mp LEFT JOIN photo_metadata m ON m.photo_id=mp.id LEFT JOIN folders sf ON sf.id=mp.folder_id {tags_join}
        WHERE mp.trashed=0 AND mp.id IN (SELECT p.id FROM photos p WHERE {membership})
        GROUP BY {expr} ORDER BY {expr}");
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
        Ok(Facet {
            value: r
                .get::<_, Option<String>>(0)?
                .unwrap_or_else(|| MISSING.into()),
            count: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Count the photos `scope` browses, with the same predicate as the grid
/// query. A Files choice is not SQL, so under one the photos are loaded and
/// counted with the grid's check ([`super::FilesChoice::retain`]); call it off
/// the GTK thread, as Missing and Corrupt touch the disk.
pub fn count_matching(c: &Connection, scope: &super::BrowseScope) -> Result<i64> {
    if let Some(choice) = scope.files_check() {
        let mut photos = super::browse_photos(c, scope)?;
        choice.retain(&mut photos);
        return Ok(photos.len() as i64);
    }
    let mut params = Vec::new();
    let membership = scope.predicate(c, &mut params)?;
    Ok(c.query_row(
        &format!("SELECT COUNT(*) FROM photos p WHERE p.trashed=0 AND {membership}"),
        rusqlite::params_from_iter(params),
        |row| row.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn catalog() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch(
            "INSERT INTO folders(id,path) VALUES (1,'/a'),(2,'/b');
          INSERT INTO albums(id,name) VALUES (1,'Test');",
        )
        .unwrap();
        for (id, ext, camera, lens, iso) in [
            (1, "NEF", "NIKON Z 5", "NIKKOR Z 24-70mm f/4 S", 100),
            (2, "jpg", "nikon   z 5", "NIKKOR Z 24-70mm f/4 S", 800),
            (3, "png", "Canon R5", "RF 50mm", 100),
        ] {
            let m = PhotoMetadata {
                camera: Some(camera.into()),
                lens: Some(lens.into()),
                iso: Some(iso),
                searchable: metadata::SearchMetadata {
                    camera_make: Some(if id < 3 { "NIKON CORPORATION" } else { "Canon" }.into()),
                    camera_model: Some(camera.into()),
                    lens_model: Some(lens.into()),
                    has_exif: Some(true),
                    gps: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            };
            upsert_photo(
                &c,
                Path::new(&format!("/a/keep{id}.{ext}")),
                Some(if id < 3 { 1 } else { 2 }),
                &m,
            )
            .unwrap();
        }
        upsert_photo(
            &c,
            Path::new("/a/no-exif.jpg"),
            Some(1),
            &PhotoMetadata {
                searchable: metadata::SearchMetadata {
                    has_exif: Some(false),
                    gps: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap();
        c.execute_batch("INSERT INTO album_photos VALUES (1,1),(1,3); UPDATE photos SET rating=3 WHERE id=1; UPDATE photos SET favorite=1 WHERE id=2;").unwrap();
        c
    }

    #[test]
    fn album_per_year_makes_one_december_album_for_each_year() {
        use crate::db::{create_planned_albums, plan_albums, AlbumSet, TimeBlockNames};
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch(
            "INSERT INTO photos(id,path,taken_at) VALUES
                (1,'1','2018-12-24 18-00-00'),(2,'2','2019-12-01 09-00-00'),
                (3,'3','2019-12-31 09-00-00'),(4,'4','2019-11-30 09-00-00'),
                (5,'5','2020-06-01 09-00-00'),(6,'6','2021-12-26T15:06:34+02:00');",
        )
        .unwrap();
        let mut rules = AlbumRules::default();
        let mut choose = |field, values: &[&str]| {
            let selection = rules
                .categories
                .entry(field)
                .or_insert_with(Selection::default);
            selection.values = values.iter().map(|value| value.to_string()).collect();
        };
        choose(Field::CaptureMonth, &["12"]);
        choose(Field::YearAlbums, &["2018", "2019", "2020"]);
        let plan = || {
            plan_albums(&c, "Dec", &rules, TimeBlockNames::Time)
                .unwrap()
                .unwrap()
        };
        // 2020 has no December photos, so it gets no album.
        let planned: Vec<_> = plan().iter().map(|a| (a.name.clone(), a.photos)).collect();
        assert_eq!(planned, [("Dec 2018".into(), 1), ("Dec 2019".into(), 2)]);
        let set = AlbumSet {
            name: "Dec".into(),
            rules: rules.clone(),
            names: TimeBlockNames::Time,
        };
        assert_eq!(create_planned_albums(&c, &set, &plan()).unwrap(), 2);
        let saved: Vec<_> = crate::db::albums(&c)
            .unwrap()
            .into_iter()
            .filter(|album| album.is_smart())
            .map(|album| (album.name, album.photo_count))
            .collect();
        assert_eq!(saved.len(), 2);
        assert!(
            planned.iter().all(|album| saved.contains(album)),
            "{saved:?}"
        );
        // Unnamed, the dates name them.
        let unnamed = plan_albums(&c, " ", &rules, TimeBlockNames::Time)
            .unwrap()
            .unwrap();
        assert_eq!(unnamed[0].name, "2018-12 December");
        // Again: nothing new. Without the condition: one ordinary album.
        assert_eq!(create_planned_albums(&c, &set, &plan()).unwrap(), 0);
        rules.categories.remove(&Field::YearAlbums);
        let single = plan_albums(&c, "Dec", &rules, TimeBlockNames::Time).unwrap();
        assert!(single.is_none());

        // A calendar: every month of the chosen year that has photos.
        let named = |rules: &AlbumRules, name| -> Vec<_> {
            plan_albums(&c, name, rules, TimeBlockNames::Time)
                .unwrap()
                .unwrap()
                .into_iter()
                .map(|a| (a.name, count_matching(&c, &a.rules.to_scope()).unwrap()))
                .collect()
        };
        let choice = |values: &[&str]| Selection {
            values: values.iter().map(|value| value.to_string()).collect(),
            ..Default::default()
        };
        let mut rules = AlbumRules::default();
        rules
            .categories
            .insert(Field::MonthAlbums, choice(&["06", "11", "12"]));
        assert_eq!(
            named(&rules, ""),
            [
                ("June".into(), 1),
                ("November".into(), 1),
                ("December".into(), 3)
            ]
        );
        let mut yearly = AlbumRules::default();
        yearly
            .categories
            .insert(Field::YearAlbums, choice(&["2018", "2020"]));
        assert_eq!(named(&yearly, ""), [("2018".into(), 1), ("2020".into(), 1)]);
        rules
            .categories
            .insert(Field::YearAlbums, choice(&["2019"]));
        assert_eq!(
            named(&rules, "Photos"),
            [
                ("Photos 2019-11 November".into(), 1),
                ("Photos 2019-12 December".into(), 2)
            ]
        );
    }

    #[test]
    fn videos_are_a_destination_a_filter_and_a_smart_album() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch(
            "INSERT INTO photos(id,path,clip_ms,trashed) VALUES
                (1,'/a.jpg',NULL,0),(2,'/b.mp4',0,0),(3,'/c.mov',9000,0),(4,'/d.mov',9000,1);",
        )
        .unwrap();
        let mut rules = AlbumRules::default();
        let chosen = rules.categories.entry(Field::Kind).or_default();
        chosen.values.push("video".into());
        let saved = AlbumRules::parse(&rules.to_json().unwrap()).unwrap();
        assert_eq!(count_matching(&c, &saved.to_scope()).unwrap(), 2);
        assert_eq!(crate::db::sidebar_counts(&c).unwrap().videos, 2);
        let values: Vec<_> = facets(&c, &BrowseScope::default(), Field::Kind)
            .unwrap()
            .iter()
            .map(|facet| (Field::Kind.display(&facet.value), facet.count))
            .collect();
        assert_eq!(values, [("Photos".to_owned(), 1), ("Videos".to_owned(), 2)]);
        assert_eq!(crate::db::without_videos(&c, vec![3, 1, 2]), [1]);
    }

    #[test]
    fn a_smart_album_takes_a_month_of_every_year_or_of_one() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for (id, taken) in [
            (1, Some("2001-12-24T18-00-00")),
            (2, Some("2019-12-01")),
            (3, Some("2019-11-30T10-00-00")),
            (4, None),
            (5, Some("0000-00-00")),
        ] {
            c.execute(
                "INSERT INTO photos(id,path) VALUES(?1,?1)",
                rusqlite::params![id],
            )
            .unwrap();
            c.execute(
                "INSERT INTO photo_metadata(photo_id,captured_at) VALUES(?1,?2)",
                rusqlite::params![id, taken],
            )
            .unwrap();
        }
        // Not read again since the older import: only `taken_at` has the
        // camera date (6), or a file date, which is no capture date (7).
        c.execute_batch(
            "INSERT INTO photos(id,path,taken_at) VALUES
                (6,'6','2004-12-25 09-00-00'),(7,'7','2025-12-26T15:06:34+02:00');",
        )
        .unwrap();
        let count = |chosen: &[(Field, &str)]| {
            let mut rules = AlbumRules::default();
            for (field, value) in chosen {
                let selection = rules.categories.entry(*field).or_default();
                selection.values.push((*value).to_owned());
            }
            let saved = AlbumRules::parse(&rules.to_json().unwrap()).unwrap();
            count_matching(&c, &saved.to_scope()).unwrap()
        };
        let (month, year) = (Field::CaptureMonth, Field::CaptureYear);
        assert_eq!(count(&[(month, "12")]), 3);
        assert_eq!(count(&[(month, "12"), (year, "2004")]), 1);
        assert_eq!(count(&[(month, "12"), (year, "2019")]), 1);
        assert_eq!(count(&[(month, "11"), (month, "12"), (year, "2019")]), 2);
        assert_eq!(count(&[(month, MISSING)]), 3);
        // Capture date and time find the older import's photo too.
        assert_eq!(count(&[(Field::CaptureDate, "2004-12-25")]), 1);
        assert_eq!(count(&[(Field::CaptureDate, "2025-12-26")]), 0);
        assert_eq!(count(&[(Field::CaptureTime, "09")]), 1);
        let mut blocks = AlbumRules::default();
        let block = blocks.categories.entry(Field::TimeBlocks).or_default();
        block.values.push("09:00-09:59".into());
        let albums =
            crate::db::plan_time_block_albums(&c, "", &blocks, crate::db::TimeBlockNames::Time)
                .unwrap();
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].photos, 1);
        assert_eq!(count_matching(&c, &albums[0].rules.to_scope()).unwrap(), 1);
        let values: Vec<_> = facets(&c, &BrowseScope::default(), month)
            .unwrap()
            .iter()
            .map(|facet| (month.display(&facet.value), facet.count))
            .collect();
        assert_eq!(
            values,
            [
                ("Missing / unknown".to_owned(), 3),
                ("November".to_owned(), 1),
                ("December".to_owned(), 3)
            ]
        );
    }

    #[test]
    fn tags_are_globally_filterable_and_faceted_per_photo_not_per_json_array() {
        let c = catalog();
        scrapbook_add_tag(&c, 1, "Family").unwrap();
        scrapbook_add_tag(&c, 1, "Holiday").unwrap();
        scrapbook_add_tag(&c, 2, "Family").unwrap();
        let rows = facets(&c, &BrowseScope::default(), Field::Tags).unwrap();
        assert!(rows
            .iter()
            .any(|row| row.value == "Family" && row.count == 2));
        assert!(rows
            .iter()
            .any(|row| row.value == "Holiday" && row.count == 1));
        let mut f = Filters::default();
        f.toggle(Field::Tags, "Family".into(), true);
        assert_eq!(ids(&c, &f), vec![1, 2]);
        f.toggle(Field::Tags, "Holiday".into(), true);
        assert_eq!(ids(&c, &f), vec![1, 2]);
        f.toggle(Field::Tags, "Family".into(), false);
        assert_eq!(ids(&c, &f), vec![1]);
        assert_eq!(
            count_matching(&c, &BrowseScope::default().with_filters(f.clone())).unwrap(),
            1
        );
    }

    #[test]
    fn capture_time_filters_by_hour_and_time_range_across_midnight() {
        let c = catalog();
        c.execute_batch(
            "UPDATE photo_metadata SET captured_at='2025-06-12 06-15-00' WHERE photo_id=1;
             UPDATE photo_metadata SET captured_at='2024-01-03 08-59-59' WHERE photo_id=2;
             UPDATE photo_metadata SET captured_at='2026-11-30 23-30-10' WHERE photo_id=3;",
        )
        .unwrap();
        let rows = facets(&c, &BrowseScope::default(), Field::CaptureTime).unwrap();
        let hours: Vec<_> = rows.iter().map(|r| (r.value.as_str(), r.count)).collect();
        for hour in [("06", 1), ("08", 1), ("23", 1)] {
            assert!(hours.contains(&hour), "{hours:?}");
        }
        assert_eq!(Field::CaptureTime.display("06"), "06:00 – 06:59");

        let mut f = Filters::default();
        f.toggle(Field::CaptureTime, "08".into(), true);
        assert_eq!(ids(&c, &f), vec![2]);

        // Inclusive "HH:MM" bounds, any date; "6" reads as 06:00.
        let mut f = Filters::default();
        f.range(Field::CaptureTime, "6", "08:59").unwrap();
        assert_eq!(
            f.categories[&Field::CaptureTime].min.as_deref(),
            Some("06:00")
        );
        assert_eq!(ids(&c, &f), vec![1, 2]);
        f.range(Field::CaptureTime, "08:00", "").unwrap();
        assert_eq!(ids(&c, &f), vec![2, 3]);
        // Overnight: 22:00 to 07:00 wraps past midnight.
        f.range(Field::CaptureTime, "22:00", "07:00").unwrap();
        assert_eq!(ids(&c, &f), vec![1, 3]);
        assert!(f.range(Field::CaptureTime, "24:00", "").is_err());
        assert!(f.range(Field::CaptureTime, "6:75", "").is_err());

        // Smart Album rules keep it, combined with a capture date.
        let mut rules = AlbumRules::default();
        rules.categories.insert(
            Field::CaptureTime,
            Selection {
                min: Some("06:00".into()),
                max: Some("09:00".into()),
                ..Default::default()
            },
        );
        rules.categories.insert(
            Field::CaptureDate,
            Selection {
                min: Some("2025-01-01".into()),
                ..Default::default()
            },
        );
        let rules = AlbumRules::parse(&rules.to_json().unwrap()).unwrap();
        assert_eq!(ids(&c, &rules.to_filters()), vec![1]);
    }

    #[test]
    fn rating_column_lists_all_ratings_even_when_toolbar_rating_is_active() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO folders(id,path) VALUES (1,'/a');
             INSERT INTO photos(id,path,folder_id,rating) VALUES
                (101,'/a/unrated.jpg',1,0),
                (102,'/a/three.jpg',1,3),
                (103,'/a/five.jpg',1,5);",
            )
            .unwrap();
        let scope = BrowseScope {
            rating: RatingFilter::Three,
            ..BrowseScope::default()
        };
        let rows = facets(&connection, &scope, Field::Rating).unwrap();
        assert_eq!(
            rows.iter()
                .map(|row| (row.value.as_str(), row.count))
                .collect::<Vec<_>>(),
            [("0", 1), ("3", 1), ("5", 1)]
        );
    }
    fn ids(c: &Connection, f: &Filters) -> Vec<i64> {
        let mut ids = browse_photos(c, &BrowseScope::default().with_filters(f.clone()))
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect::<Vec<_>>();
        ids.sort();
        ids
    }
    #[test]
    fn count_matches_grid_filters_and_scope() {
        let c = catalog();
        let mut filters = Filters::default();
        filters.toggle(Field::Iso, "100".into(), true);
        let scope = BrowseScope::default().with_filters(filters.clone());
        assert_eq!(count_matching(&c, &scope).unwrap(), 2);

        let folder_scope = BrowseScope {
            destination: Destination::Folder(1),
            ..scope.clone()
        };
        assert_eq!(count_matching(&c, &folder_scope).unwrap(), 1);

        let mut album_scope = BrowseScope {
            destination: Destination::Album(1),
            ..scope.clone()
        };
        assert_eq!(count_matching(&c, &album_scope).unwrap(), 2);

        album_scope.rating = RatingFilter::Three;
        assert_eq!(count_matching(&c, &album_scope).unwrap(), 1);
    }
    #[test]
    fn count_applies_the_files_choice_like_the_grid() {
        // Seen in the app: "10 photos" while Files → Missing showed 2.
        let directory =
            std::env::temp_dir().join(format!("pic-files-count-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let present = directory.join("present.jpg");
        std::fs::write(&present, [0xff, 0xd8, 0xff, 0xe0]).unwrap();
        let gone = directory.join("gone.jpg");
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch("INSERT INTO folders(id,path) VALUES (1,'/online'),(2,'/offline');")
            .unwrap();
        for (id, folder, path) in [
            (1, 1, present.to_str().unwrap()),
            (2, 1, gone.to_str().unwrap()),
            (3, 2, "/offline/away.jpg"),
        ] {
            c.execute(
                "INSERT INTO photos(id,folder_id,path) VALUES (?1,?2,?3)",
                rusqlite::params![id, folder, path],
            )
            .unwrap();
        }
        crate::source::replace_folder_availability(std::collections::HashMap::from([
            (1, true),
            (2, false),
        ]));
        let count = |rating| {
            count_matching(
                &c,
                &BrowseScope {
                    rating,
                    ..BrowseScope::default()
                },
            )
            .unwrap()
        };
        let counts = [
            count(RatingFilter::All),
            count(RatingFilter::Files(super::super::FilesChoice::Missing)),
            count(RatingFilter::Files(super::super::FilesChoice::Offline)),
            count(RatingFilter::Files(super::super::FilesChoice::Online)),
        ];
        crate::source::replace_folder_availability(std::collections::HashMap::new());
        std::fs::remove_dir_all(directory).unwrap();
        assert_eq!(counts, [3, 1, 1, 2]);
    }
    #[test]
    fn metadata_single_combined_or_clear_and_empty() {
        let c = catalog();
        let mut f = Filters::default();
        f.toggle(Field::Camera, "nikon z 5".into(), true);
        assert_eq!(ids(&c, &f), vec![1, 2]);
        f.toggle(Field::Lens, "nikkor z 24-70mm f/4 s".into(), true);
        f.range(Field::Iso, "50", "200").unwrap();
        assert_eq!(ids(&c, &f), vec![1]);
        f.categories.remove(&Field::Iso);
        f.toggle(Field::FileType, "RAW".into(), true);
        assert_eq!(ids(&c, &f), vec![1]);
        f.toggle(Field::FileType, "JPEG".into(), true);
        assert_eq!(ids(&c, &f), vec![1, 2]);
        f.range(Field::Iso, "900", "1000").unwrap();
        assert!(ids(&c, &f).is_empty());
        f.categories.clear();
        assert_eq!(ids(&c, &f), vec![1, 2, 3, 4]);
    }
    #[test]
    fn metadata_missing_is_distinct_from_pending() {
        let c = catalog();
        c.execute("INSERT INTO photos(path) VALUES ('/pending.jpg')", [])
            .unwrap();
        let mut f = Filters::default();
        f.toggle(Field::Metadata, "0".into(), true);
        assert_eq!(ids(&c, &f), vec![4]);
        f.categories.clear();
        f.toggle(Field::Metadata, MISSING.into(), true);
        assert_eq!(ids(&c, &f), vec![5]);
        f.categories.clear();
        f.toggle(Field::Iso, MISSING.into(), true);
        assert_eq!(ids(&c, &f), vec![4, 5]);
    }
    #[test]
    fn source_folder_facets_and_selection_include_only_descendants() {
        let c = catalog();
        c.execute_batch(
            "INSERT INTO folders(id,path,name,parent_id) VALUES (3,'/a/child','child',1);
             INSERT INTO photos(id,path,folder_id) VALUES
                 (6,'/a/child/photo.jpg',3), (7,'/no-folder.jpg',NULL),
                 (8,'/unknown-folder.jpg',999);",
        )
        .unwrap();

        let facets = facets(&c, &BrowseScope::default(), Field::SourceFolder)
            .unwrap()
            .into_iter()
            .map(|facet| (facet.value, facet.count))
            .collect::<Vec<_>>();
        assert_eq!(
            facets,
            vec![
                (MISSING.into(), 2),
                ("/a".into(), 3),
                ("/a/child".into(), 1),
                ("/b".into(), 1),
            ]
        );

        let mut filters = Filters::default();
        filters.toggle(Field::SourceFolder, "/a".into(), true);
        assert_eq!(ids(&c, &filters), vec![1, 2, 4, 6]);

        filters.categories.clear();
        filters.toggle(Field::SourceFolder, "/a/child".into(), true);
        assert_eq!(ids(&c, &filters), vec![6]);

        filters.toggle(Field::SourceFolder, "/b".into(), true);
        assert_eq!(ids(&c, &filters), vec![3, 6]);

        filters.categories.clear();
        filters.toggle(Field::SourceFolder, MISSING.into(), true);
        assert_eq!(ids(&c, &filters), vec![7, 8]);

        filters.categories.clear();
        filters.toggle(Field::SourceFolder, "/removed".into(), true);
        assert!(ids(&c, &filters).is_empty());
    }
    #[test]
    fn metadata_folder_album_search_and_existing_rating() {
        let c = catalog();
        let mut f = Filters::default();
        f.toggle(Field::Camera, "nikon z 5".into(), true);
        let scope = |destination, search: &str| BrowseScope {
            destination,
            search: search.into(),
            filters: f.clone(),
            ..BrowseScope::default()
        };
        assert_eq!(
            browse_photos(&c, &scope(Destination::Folder(2), ""))
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            browse_photos(&c, &scope(Destination::Album(1), ""))
                .unwrap()
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>(),
            vec![1]
        );
        assert_eq!(
            browse_photos(&c, &scope(Destination::AllPhotos, "keep2")).unwrap()[0].id,
            2
        );
        f.save(&c).unwrap();
        set_setting(&c, "photo-rating-filter", "3").unwrap();
        assert_eq!(
            browse_photos(&c, &BrowseScope::load(&c, Destination::AllPhotos, ""))
                .unwrap()
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>(),
            vec![1]
        );
        // Bulk operations still see the full unfiltered set.
        assert_eq!(photos(&c, None, false, None).unwrap().len(), 4);
    }
    #[test]
    fn metadata_facets_scope_and_disjunctive_counts() {
        let c = catalog();
        let mut f = Filters::default();
        f.toggle(Field::Camera, "nikon z 5".into(), true);
        let album = BrowseScope {
            destination: Destination::Album(1),
            filters: f.clone(),
            ..BrowseScope::default()
        };
        let rows = facets(&c, &album, Field::Camera).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.count == 1));
        let rows = facets(
            &c,
            &BrowseScope::default().with_filters(f.clone()),
            Field::Iso,
        )
        .unwrap();
        assert_eq!(rows.len(), 2);
    }
    #[test]
    fn metadata_ranges_validate_and_injection_is_data() {
        let c = catalog();
        let mut f = Filters::default();
        assert!(f.range(Field::Iso, "NaN", "").is_err());
        assert!(f.range(Field::Iso, "100", "1").is_err());
        assert!(f.range(Field::CaptureDate, "2026-02-30", "").is_err());
        f.toggle(Field::Camera, "' OR 1=1 --".into(), true);
        assert!(ids(&c, &f).is_empty());
    }
    #[test]
    fn metadata_normalization_retains_originals_and_edits() {
        let c = catalog();
        assert_eq!(
            metadata::model_key(Some("NIKON CORPORATION"), Some("NIKON Z 5"), None).as_deref(),
            Some("nikon z 5")
        );
        assert_eq!(
            metadata::model_key(None, None, Some("NIKON CORPORATION NIKON Z 5")).as_deref(),
            Some("nikon z 5")
        );
        let original: String = c
            .query_row(
                "SELECT camera_model FROM photo_metadata WHERE photo_id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(original, "NIKON Z 5");
        c.execute(
            "UPDATE photos SET edit_recipe='saved',rotation=90,mtime=10,size_bytes=20 WHERE id=1",
            [],
        )
        .unwrap();
        let m = PhotoMetadata {
            iso: Some(1600),
            ..Default::default()
        };
        assert!(!metadata::apply_backfill(&c, 1, "/a/keep1.NEF", Some(9), Some(20), &m).unwrap());
        assert!(metadata::apply_backfill(&c, 1, "/a/keep1.NEF", Some(10), Some(20), &m).unwrap());
        let p = photo(&c, 1).unwrap().unwrap();
        assert_eq!(p.edit_recipe, "saved");
        assert_eq!(p.rotation, 90);
        assert_eq!(p.mtime, Some(10));
    }
    #[test]
    fn metadata_additive_schema_preserves_existing_library() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE photos(id INTEGER PRIMARY KEY,path TEXT UNIQUE NOT NULL,folder_id INTEGER,taken_at TEXT,camera TEXT,aperture REAL,width INTEGER,height INTEGER,size_bytes INTEGER,mtime INTEGER,rotation INTEGER DEFAULT 0,favorite INTEGER DEFAULT 0,trashed INTEGER DEFAULT 0);
            INSERT INTO photos(id,path,camera) VALUES (42,'/old.nef','NIKON CORPORATION NIKON Z 5');").unwrap();
        c.execute_batch(SCHEMA).unwrap();
        super::super::migrate_photo_schema(&c).unwrap();
        c.execute_batch(SCHEMA).unwrap();
        super::super::migrate_photo_schema(&c).unwrap();
        assert_eq!(photos(&c, None, false, None).unwrap()[0].id, 42);
        metadata::seed_existing(&c).unwrap();
        metadata::seed_existing(&c).unwrap();
        let seeded: (String, String, i64) = c
            .query_row(
                "SELECT camera_key,file_type,version FROM photo_metadata WHERE photo_id=42",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(seeded, ("nikon z 5".into(), "RAW".into(), 0));

        assert_eq!(
            c.query_row("SELECT count(*) FROM photo_metadata", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    #[test]
    fn metadata_large_catalog_query() {
        let mut c = catalog();
        let tx = c.transaction().unwrap();
        tx.execute_batch("WITH RECURSIVE n(x) AS (VALUES(10) UNION ALL SELECT x+1 FROM n WHERE x<100009)
          INSERT INTO photos(id,path,iso,rating) SELECT x,'/offline/'||x||'.NEF',100*(1+x%8),x%6 FROM n;
          INSERT INTO photo_metadata(photo_id,camera_key,lens_key,file_type,has_exif,version)
          SELECT id,'nikon z 5','nikkor z 24-70mm f/4 s','RAW',1,1 FROM photos WHERE id>=10;").unwrap();
        tx.commit().unwrap();
        let mut f = Filters::default();
        f.toggle(Field::Camera, "nikon z 5".into(), true);
        f.range(Field::Iso, "100", "200").unwrap();
        let start = std::time::Instant::now();
        let result = ids(&c, &f);
        let elapsed = start.elapsed();
        assert_eq!(result.len(), 25001);
        eprintln!(
            "PIC_METADATA_BENCH photos=100004 matches={} elapsed_ms={}",
            result.len(),
            elapsed.as_millis()
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "100k SQL query exceeded 5s: {elapsed:?}"
        );
    }
}

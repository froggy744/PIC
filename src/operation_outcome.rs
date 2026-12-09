//! The stored meaning of one file result in a background operation.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileOutcome {
    Imported,
    Updated,
    Skipped,
    Created,
    Exported,
    Copied,
    Failed,
    Other(String),
}

impl FileOutcome {
    pub(crate) const COMPLETED_KEYS_SQL: &'static str =
        "'imported','updated','created','exported','copied'";
    pub(crate) const FILTER_LABELS: &'static [&'static str] = &[
        "All results",
        "Imported",
        "Updated",
        "Skipped",
        "Created",
        "Exported",
        "Failed",
    ];

    pub(crate) fn filter_at(index: u32) -> Option<Self> {
        match index {
            1 => Some(Self::Imported),
            2 => Some(Self::Updated),
            3 => Some(Self::Skipped),
            4 => Some(Self::Created),
            5 => Some(Self::Exported),
            6 => Some(Self::Failed),
            _ => None,
        }
    }

    pub(crate) fn key(&self) -> &str {
        match self {
            Self::Imported => "imported",
            Self::Updated => "updated",
            Self::Skipped => "skipped",
            Self::Created => "created",
            Self::Exported => "exported",
            Self::Copied => "copied",
            Self::Failed => "failed",
            Self::Other(key) => key,
        }
    }

    pub(crate) fn from_key(key: &str) -> Self {
        match key {
            "imported" => Self::Imported,
            "updated" => Self::Updated,
            "skipped" => Self::Skipped,
            "created" => Self::Created,
            "exported" => Self::Exported,
            "copied" => Self::Copied,
            "failed" => Self::Failed,
            other => Self::Other(other.to_owned()),
        }
    }

    pub(crate) fn is_failed(&self) -> bool {
        matches!(self, Self::Failed)
    }

    #[cfg(test)]
    pub(crate) fn is_completed(&self) -> bool {
        matches!(
            self,
            Self::Imported | Self::Updated | Self::Created | Self::Exported | Self::Copied
        )
    }
}

#[cfg(test)]
mod tests {
    use super::FileOutcome;

    #[test]
    fn stored_outcomes_keep_counts_and_keys_in_step() {
        for outcome in [
            FileOutcome::Imported,
            FileOutcome::Updated,
            FileOutcome::Skipped,
            FileOutcome::Created,
            FileOutcome::Exported,
            FileOutcome::Copied,
            FileOutcome::Failed,
        ] {
            assert_eq!(FileOutcome::from_key(outcome.key()), outcome);
            assert_eq!(
                FileOutcome::COMPLETED_KEYS_SQL.contains(&format!("'{}'", outcome.key())),
                outcome.is_completed()
            );
        }
        assert_eq!(
            FileOutcome::from_key("future"),
            FileOutcome::Other("future".into())
        );
    }
}

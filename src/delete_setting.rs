//! **Delete setting**: where Delete may remove photos (Settings > Folders).
//!
//! Photos on this computer go to the system Trash, so Delete is on there
//! until the user turns it off. SMB/NFS shares have no Trash: Delete erases
//! for good, so it is off there until the user turns it on.

use rusqlite::Connection;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Computer,
    Network,
}

impl Place {
    /// Where the photo at `path` is kept.
    pub(crate) fn of(path: &str) -> Self {
        #[cfg(target_os = "linux")]
        if crate::network_shares::private(path) {
            return Self::Network;
        }
        let _ = path;
        Self::Computer
    }

    fn key(self) -> &'static str {
        match self {
            Self::Computer => "delete-on-computer",
            Self::Network => "delete-on-network",
        }
    }

    pub(crate) fn delete_allowed(self, connection: &Connection) -> bool {
        crate::settings::saved_bool(connection, self.key()).unwrap_or(self == Self::Computer)
    }

    pub(crate) fn allow_delete(self, connection: &Connection, allowed: bool) -> anyhow::Result<()> {
        crate::db::set_setting(connection, self.key(), &allowed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_place_has_its_own_switch() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let allowed =
            || [Place::Computer, Place::Network].map(|place| place.delete_allowed(&connection));
        assert_eq!(allowed(), [true, false], "a new library");
        Place::Network.allow_delete(&connection, true).unwrap();
        assert_eq!(allowed(), [true, true]);
        Place::Computer.allow_delete(&connection, false).unwrap();
        assert_eq!(allowed(), [false, true]);
        #[cfg(target_os = "linux")]
        assert_eq!(Place::of("smb://nas/photos/a.jpg"), Place::Network);
        assert_eq!(Place::of("/home/me/a.jpg"), Place::Computer);
    }
}

//! Settings > Interface > Index page (issue #327): whether Library Home shows
//! its photos as a honeycomb or in blocks, and how round the hexagons are
//! (the gallery's Honeycomb roundness). Home reads [`now`] and rearranges
//! itself (`arrange.rs`). The Scrapbook theme has its own Home.

use std::cell::Cell;

use rusqlite::Connection;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndexPage {
    Honeycomb,
    Blocks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Look {
    pub page: IndexPage,
    /// Percent, as in `grid::honeycomb::HexEdge`.
    pub roundness: u32,
}

const KEY: &str = "index-page";
const BLOCKS: &str = "blocks";
const HONEYCOMB: &str = "honeycomb";

thread_local! {
    static NOW: Cell<Look> = const {
        Cell::new(Look { page: IndexPage::Honeycomb, roundness: 18 })
    };
}

/// The library's saved choice; the honeycomb when none is saved.
pub(crate) fn saved(connection: &Connection) -> IndexPage {
    match crate::db::setting(connection, KEY)
        .ok()
        .flatten()
        .as_deref()
    {
        Some(BLOCKS) => IndexPage::Blocks,
        _ => IndexPage::Honeycomb,
    }
}

pub(crate) fn save(connection: &Connection, page: IndexPage) -> anyhow::Result<()> {
    let value = match page {
        IndexPage::Honeycomb => HONEYCOMB,
        IndexPage::Blocks => BLOCKS,
    };
    crate::db::set_setting(connection, KEY, value)?;
    apply(page);
    Ok(())
}

/// Use `page` from now on, without saving.
pub(crate) fn apply(page: IndexPage) {
    NOW.set(Look { page, ..NOW.get() });
}

pub(crate) fn apply_roundness(roundness: u32) {
    NOW.set(Look {
        roundness,
        ..NOW.get()
    });
}

pub(super) fn now() -> Look {
    NOW.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honeycomb_until_the_user_chooses_blocks() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        assert_eq!(saved(&connection), IndexPage::Honeycomb);
        save(&connection, IndexPage::Blocks).unwrap();
        assert_eq!(saved(&connection), IndexPage::Blocks);
        assert_eq!(now().page, IndexPage::Blocks);
        save(&connection, IndexPage::Honeycomb).unwrap();
        assert_eq!(saved(&connection), IndexPage::Honeycomb);
        apply_roundness(60);
        assert_eq!((now().page, now().roundness), (IndexPage::Honeycomb, 60));
        apply_roundness(18);
    }
}

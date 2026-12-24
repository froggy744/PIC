/// Folder scope: the one rule for "this path is inside that folder", in Rust
/// and in SQL. It is exact: capitals count, `_` and `%` are ordinary
/// characters, and `/p/trip2` is not inside `/p/trip`. A folder is not inside
/// itself. SQL `LIKE path || '/%'` ignores capitals and treats `_` and `%` as
/// wildcards, so never use it for this.
pub fn path_is_inside(path: &str, folder: &str) -> bool {
    path.trim_end_matches('/')
        .strip_prefix(folder.trim_end_matches('/'))
        .is_some_and(|tail| tail.starts_with('/'))
}

/// [`path_is_inside`] as an SQL condition on two text expressions.
pub fn inside_sql(path: &str, folder: &str) -> String {
    format!(
        "(substr(rtrim({path}, '/'), 1, length(rtrim({folder}, '/')) + 1)
          = rtrim({folder}, '/') || '/')"
    )
}

#[cfg(test)]
mod folder_scope_tests {
    use super::*;

    #[test]
    fn rust_and_sql_agree_on_what_is_inside_a_folder() {
        let connection = Connection::open_in_memory().unwrap();
        for (path, folder, inside) in [
            ("/p/trip/a.jpg", "/p/trip", true),
            ("/p/trip/day/a.jpg", "/p/trip/", true),
            ("/p/trip", "/p/trip", false),
            ("/p/trip/", "/p/trip", false),
            ("/p/trip2/a.jpg", "/p/trip", false),
            ("/p/my-photos/a.jpg", "/p/my_photos", false),
            ("/p/50 more/a.jpg", "/p/50%", false),
            ("/p/photos/a.jpg", "/p/Photos", false),
            ("/p/Één/a.jpg", "/p/Één", true),
            ("/p", "/", true),
            ("/", "/", false),
            ("smb://nas/share/a.jpg", "smb://nas/share", true),
        ] {
            assert_eq!(path_is_inside(path, folder), inside, "{path} in {folder}");
            let sql: bool = connection
                .query_row(
                    &format!("SELECT {}", inside_sql("?1", "?2")),
                    params![path, folder],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(sql, inside, "SQL: {path} in {folder}");
        }
    }
}

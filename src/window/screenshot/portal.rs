//! Interactive XDG Screenshot request on the GTK main context.
use crate::window::portal;
use anyhow::{ensure, Context, Result};
use gio::prelude::*;

pub(super) async fn capture() -> Result<Option<String>> {
    let proxy = portal::proxy("org.freedesktop.portal.Screenshot").await?;
    ensure!(
        proxy.name_owner().is_some(),
        "Screenshot portal unavailable"
    );
    ensure!(
        proxy
            .cached_property("version")
            .and_then(|v| v.get::<u32>())
            .unwrap_or(0)
            >= 2,
        "Interactive screenshots are unavailable on this desktop"
    );
    // Hidden windows have no exportable Wayland surface.
    let parent = vec!["".to_variant()];
    let options = [("interactive", true.to_variant())];
    let Some(answer) = portal::request(&proxy, "Screenshot", parent, &options).await? else {
        return Ok(None);
    };
    Ok(Some(
        answer
            .get("uri")
            .and_then(|v| v.get::<String>())
            .context("The desktop returned no screenshot")?,
    ))
}

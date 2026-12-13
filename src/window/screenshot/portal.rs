//! Interactive XDG Screenshot request on the GTK main context.
use anyhow::{ensure, Context, Result};
use gio::prelude::*;
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";

fn response(value: &glib::Variant) -> Result<Option<String>> {
    let (status, results) = value
        .get::<(u32, HashMap<String, glib::Variant>)>()
        .context("Invalid screenshot response")?;
    match status {
        0 => Ok(Some(
            results
                .get("uri")
                .and_then(|v| v.get::<String>())
                .context("The desktop returned no screenshot")?,
        )),
        1 => Ok(None),
        _ => anyhow::bail!("The desktop could not take a screenshot"),
    }
}

pub(super) async fn capture() -> Result<Option<String>> {
    let proxy = gio::DBusProxy::for_bus_future(
        gio::BusType::Session,
        gio::DBusProxyFlags::NONE,
        None,
        DESKTOP,
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Screenshot",
    )
    .await?;
    let owner = proxy
        .name_owner()
        .context("Screenshot portal unavailable")?;
    ensure!(
        proxy
            .cached_property("version")
            .and_then(|v| v.get::<u32>())
            .unwrap_or(0)
            >= 2,
        "Interactive screenshots are unavailable on this desktop"
    );
    let bus = proxy.connection();
    let sender = bus.unique_name().context("Session bus disconnected")?;
    let token = format!("pic_{}", glib::uuid_string_random().replace('-', ""));
    let path = format!(
        "/org/freedesktop/portal/desktop/request/{}/{}",
        sender.trim_start_matches(':').replace('.', "_"),
        token
    );
    // Subscribe before calling Screenshot. A fast backend may respond before
    // the method reply. The subscription drops on every return path.
    let reply = Rc::new(RefCell::new(None));
    let ready = gio::Cancellable::new();
    let _subscription = bus.subscribe_to_signal(
        Some(&owner),
        Some(REQUEST),
        Some("Response"),
        Some(&path),
        None,
        gio::DBusSignalFlags::NONE,
        {
            let reply = reply.clone();
            let ready = ready.clone();
            move |signal| {
                reply.replace(Some(signal.parameters.clone()));
                ready.cancel();
            }
        },
    );
    proxy.connect_g_name_owner_notify({
        let ready = ready.clone();
        move |_| ready.cancel()
    });
    let options = glib::VariantDict::new(None);
    options.insert("handle_token", token);
    options.insert("interactive", true);
    // Hidden windows have no exportable Wayland surface.
    let args = glib::Variant::tuple_from_iter(["".to_variant(), options.end()]);
    let handle = proxy
        .call_future("Screenshot", Some(&args), gio::DBusCallFlags::NONE, 30000)
        .await?;
    ensure!(
        handle.try_child_value(0).as_ref().and_then(|v| v.str()) == Some(path.as_str()),
        "Unexpected screenshot request handle"
    );
    if glib::future_with_timeout(Duration::from_secs(300), ready.future())
        .await
        .is_err()
    {
        bus.call(
            Some(&owner),
            &path,
            REQUEST,
            "Close",
            None,
            None,
            gio::DBusCallFlags::NONE,
            1000,
            gio::Cancellable::NONE,
            |_| {},
        );
        anyhow::bail!("Screenshot request timed out");
    }
    let value = reply.take().context("Screenshot portal disconnected")?;
    response(&value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_user_cancellation_is_silent() {
        let reply = |status: u32| (status, HashMap::<String, glib::Variant>::new()).to_variant();
        assert_eq!(response(&reply(1)).unwrap(), None);
        assert!(response(&reply(2)).is_err());
        assert!(response(&reply(0)).is_err());
        assert!(response(&"invalid".to_variant()).is_err());
    }
}

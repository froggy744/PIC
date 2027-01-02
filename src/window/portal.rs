//! A request to the desktop portal and the answer it sends later, on the GTK
//! main context.
use anyhow::{ensure, Context, Result};
use gio::prelude::*;
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

pub(super) const DESKTOP: &str = "org.freedesktop.portal.Desktop";
pub(super) const PATH: &str = "/org/freedesktop/portal/desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";

pub(super) type Answer = HashMap<String, glib::Variant>;

/// None when the user said no.
fn response(value: &glib::Variant) -> Result<Option<Answer>> {
    let (status, results) = value
        .get::<(u32, Answer)>()
        .context("Invalid answer of the desktop")?;
    match status {
        0 => Ok(Some(results)),
        1 => Ok(None),
        _ => anyhow::bail!("The desktop could not do this"),
    }
}

pub(super) async fn proxy(interface: &str) -> Result<gio::DBusProxy> {
    Ok(gio::DBusProxy::for_bus_future(
        gio::BusType::Session,
        gio::DBusProxyFlags::NONE,
        None,
        DESKTOP,
        PATH,
        interface,
    )
    .await?)
}

/// Call `method` and wait for its answer. `leading` are the arguments before
/// the options.
pub(super) async fn request(
    proxy: &gio::DBusProxy,
    method: &str,
    leading: Vec<glib::Variant>,
    options: &[(&str, glib::Variant)],
) -> Result<Option<Answer>> {
    let owner = proxy
        .name_owner()
        .context("The desktop portal is unavailable")?;
    let bus = proxy.connection();
    let sender = bus.unique_name().context("Session bus disconnected")?;
    let token = format!("pic_{}", glib::uuid_string_random().replace('-', ""));
    let path = format!(
        "{PATH}/request/{}/{}",
        sender.trim_start_matches(':').replace('.', "_"),
        token
    );
    // Subscribe before the call. A fast backend may respond before the method
    // reply. The subscription drops on every return path.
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
    let all = glib::VariantDict::new(None);
    all.insert("handle_token", token);
    for (name, value) in options {
        all.insert_value(name, value);
    }
    let args = glib::Variant::tuple_from_iter(leading.into_iter().chain([all.end()]));
    let handle = proxy
        .call_future(method, Some(&args), gio::DBusCallFlags::NONE, 30000)
        .await?;
    ensure!(
        handle.try_child_value(0).as_ref().and_then(|v| v.str()) == Some(path.as_str()),
        "Unexpected request handle of the desktop"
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
        anyhow::bail!("The desktop did not answer");
    }
    let value = reply.take().context("The desktop portal disconnected")?;
    response(&value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_user_cancellation_is_silent() {
        let reply = |status: u32| (status, Answer::new()).to_variant();
        assert!(response(&reply(0)).unwrap().is_some());
        assert!(response(&reply(1)).unwrap().is_none());
        assert!(response(&reply(2)).is_err());
        assert!(response(&"invalid".to_variant()).is_err());
    }
}

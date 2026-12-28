//! Notifications of the desktop.

use crate::error::{Error, Result};

/// Shows a notification. Can wait for the desktop, so not for the thread of
/// the window.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn show(title: &str, text: &str) -> Result<()> {
    use std::collections::HashMap;
    use zbus::zvariant::Value;
    let error = |e: zbus::Error| Error::msg(e.to_string());
    let bus = zbus::blocking::Connection::session().map_err(error)?;
    // The text may be read as markup.
    let text = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let actions: [&str; 0] = [];
    let hints = HashMap::from([("desktop-entry", Value::from("zinrustin"))]);
    bus.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "ZinRustin",
            0u32,
            "zinrustin",
            title,
            text.as_str(),
            &actions[..],
            hints,
            -1i32,
        ),
    )
    .map_err(error)?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn show(title: &str, text: &str) -> Result<()> {
    // The texts are arguments, never part of the script.
    let status = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", "on run argv"])
        .args([
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv)",
        ])
        .args(["-e", "end run", "--", title, text])
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::msg(format!("osascript: {status}")))
    }
}

/// The name Windows knows the program by.
#[cfg(windows)]
pub const APP_ID: &str = "KrisnaAnggara.ZinRustin";

#[cfg(windows)]
pub fn show(title: &str, text: &str) -> Result<()> {
    // Programs without an installer make themselves known in the registry.
    let path = format!(r"Software\Classes\AppUserModelId\{APP_ID}");
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .create_subkey(path)?
        .0
        .set_value("DisplayName", &"ZinRustin")?;
    tauri_winrt_notification::Toast::new(APP_ID)
        .title(title)
        .text1(text)
        .show()
        .map_err(|e| Error::msg(e.to_string()))
}

#[cfg(test)]
mod tests {
    /// Shows a real notification: `cargo test notify -- --ignored`.
    #[test]
    #[ignore = "needs a desktop"]
    fn shows() {
        super::show("ZinRustin", "Test \"1\" <b>&</b> 'é'").unwrap();
    }

    /// A header field or flag from a newer D-Bus must be ignored: refusing the
    /// message stops the connection being read (RUSTSEC-2026-0724).
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn unknown_parts_of_dbus_messages_are_ignored() {
        use zbus::zvariant::{serialized, Endian};
        // A little-endian method call with an unknown flag (0x80).
        let mut bytes = vec![b'l', 1, 0x80, 1, 0, 0, 0, 0, 1, 0, 0, 0, 42, 0, 0, 0];
        // Field 10, which does not exist, then the member and the path.
        bytes.extend(b"\x0a\x01s\0\x01\0\0\0x\0\0\0\0\0\0\0");
        bytes.extend(b"\x03\x01s\0\x04\0\0\0Ping\0\0\0\0");
        bytes.extend(b"\x01\x01o\0\x01\0\0\0/\0\0\0\0\0\0\0");
        let context = serialized::Context::new_dbus(Endian::Little, 0);
        let data = serialized::Data::new(bytes, context);
        // SAFETY: the bytes above are one whole message without file handles.
        let message = unsafe { zbus::message::Message::from_bytes(data) }.unwrap();
        assert_eq!(message.header().member().unwrap(), "Ping");
    }
}

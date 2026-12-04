//! Where the GUI keeps small settings files between starts.

use std::path::PathBuf;

/// `usb-i2c` under `$XDG_CONFIG_HOME` or `~/.config`;
/// `%APPDATA%\USB-I2C` on Windows;
/// `~/Library/Application Support/USB-I2C` on macOS.
pub fn dir() -> Option<PathBuf> {
    let dir = if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?).join("USB-I2C")
    } else if cfg!(target_os = "macos") {
        std::env::home_dir()?.join("Library/Application Support/USB-I2C")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::home_dir().map(|h| h.join(".config")))?
            .join("usb-i2c")
    };
    Some(dir)
}

/// Write `text` to `path`, creating its directory. Errors are dropped: the
/// setting still holds until the window closes.
pub fn write(path: &std::path::Path, text: &str) {
    let _ = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, text));
}

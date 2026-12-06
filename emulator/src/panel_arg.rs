//! The `--panel WxH` command-line option: which panel face the emulator
//! renders. Core takes width/height at runtime; this only chooses them.

/// Panel sizes the emulator accepts, `(width, height)`.
pub const SUPPORTED_PANELS: [(u32, u32); 2] = [(240, 240), (320, 240)];

/// Default panel (Waveshare Pico-LCD-1.3), used when no `--panel` is given.
pub const DEFAULT_PANEL: (u32, u32) = (240, 240);

/// Parses a `WxH` value (e.g. `320x240`) and checks it is a supported panel.
///
/// # Errors
///
/// Returns a message if the value is malformed or not a supported size.
pub fn parse_panel(value: &str) -> Result<(u32, u32), String> {
    let (w, h) = value
        .split_once('x')
        .ok_or_else(|| format!("invalid --panel '{value}': expected WxH, e.g. 320x240"))?;
    let w: u32 = w.parse().map_err(|_| format!("invalid --panel width in '{value}'"))?;
    let h: u32 = h.parse().map_err(|_| format!("invalid --panel height in '{value}'"))?;
    if SUPPORTED_PANELS.contains(&(w, h)) {
        Ok((w, h))
    } else {
        Err(format!("unsupported --panel {w}x{h}: supported are 240x240, 320x240"))
    }
}

/// Extracts the panel from raw args (`--panel WxH` or `--panel=WxH`);
/// [`DEFAULT_PANEL`] if absent.
///
/// # Errors
///
/// Returns a message if `--panel` has a missing, malformed or unsupported value.
pub fn panel_from_args(args: &[String]) -> Result<(u32, u32), String> {
    for (i, a) in args.iter().enumerate() {
        if let Some(v) = a.strip_prefix("--panel=") {
            return parse_panel(v);
        }
        if a == "--panel" {
            return match args.get(i + 1) {
                Some(v) => parse_panel(v),
                None => Err("--panel requires a value, e.g. --panel 320x240".to_string()),
            };
        }
    }
    Ok(DEFAULT_PANEL)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn default_is_240() {
        assert_eq!(panel_from_args(&v(&["desktop", "--headless"])), Ok((240, 240)));
    }

    #[test]
    fn parses_both_forms() {
        assert_eq!(panel_from_args(&v(&["d", "--panel", "320x240"])), Ok((320, 240)));
        assert_eq!(panel_from_args(&v(&["d", "--panel=240x240"])), Ok((240, 240)));
    }

    #[test]
    fn rejects_bad_values() {
        assert!(panel_from_args(&v(&["d", "--panel"])).is_err());
        assert!(panel_from_args(&v(&["d", "--panel", "320"])).is_err());
        assert!(panel_from_args(&v(&["d", "--panel", "axb"])).is_err());
        assert!(panel_from_args(&v(&["d", "--panel", "100x100"])).is_err());
    }
}

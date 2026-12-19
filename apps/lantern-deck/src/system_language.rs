/// Use the locale inherited at launch, or ask the platform for the desktop UI language
/// when a launcher has supplied no locale environment.
pub(crate) fn preferred_languages() -> Vec<String> {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.trim().is_empty());
    if let Some(locale) = &locale
        && matches!(locale.split('.').next(), Some("C" | "POSIX"))
    {
        return vec![locale.clone()];
    }
    let preferred = std::env::var("LANGUAGE").unwrap_or_default();
    let tags: Vec<_> = preferred
        .split(':')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .chain(locale)
        .collect();
    if tags.is_empty() { desktop_languages() } else { tags }
}

#[cfg(target_os = "windows")]
fn desktop_languages() -> Vec<String> {
    use std::os::windows::process::CommandExt as _;

    let Some(root) = std::env::var_os("SystemRoot") else { return Vec::new() };
    let powershell = std::path::PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    // CREATE_NO_WINDOW keeps the locale query from opening a console during GUI startup.
    let output = std::process::Command::new(powershell)
        .creation_flags(0x0800_0000)
        .args(["-NoProfile", "-NonInteractive", "-Command", "(Get-UICulture).Name"])
        .output();
    match output {
        Ok(output) if output.status.success() => vec![String::from_utf8_lossy(&output.stdout).trim().to_owned()],
        _ => Vec::new(),
    }
}

#[cfg(target_os = "macos")]
fn desktop_languages() -> Vec<String> {
    let output = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output();
    match output {
        Ok(output) if output.status.success() => String::from_utf8_lossy(&output.stdout)
            .split([',', '(', ')', '"'])
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn desktop_languages() -> Vec<String> {
    Vec::new()
}

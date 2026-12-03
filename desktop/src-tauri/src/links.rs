//! Opens one of RCount's own web pages in the user's default browser.
//!
//! The webview can only name a page from this fixed list; it can never pass a
//! URL. The app itself makes no connection: the system browser does.

use std::process::Command;

/// Pages the app may open, by name.
pub fn url(name: &str) -> Option<&'static str> {
    Some(match name {
        "coffee" => "https://buymeacoffee.com/whiteavocado",
        "repo" => "https://github.com/WhiteAvocad0/rcount",
        "site" => "https://rcount.app",
        "crosscheck" => "https://github.com/WhiteAvocad0/rcount/issues/new?template=cross-check.yml",
        "problem" => "https://github.com/WhiteAvocad0/rcount/issues/new?template=desktop-problem.yml",
        _ => return None,
    })
}

/// Hands a listed page to the OS. Unknown names are refused.
pub fn open(name: &str) -> Result<(), String> {
    let url = url(name).ok_or_else(|| "unknown link".to_string())?;
    #[cfg(target_os = "macos")]
    let status = Command::new("/usr/bin/open").arg(url).status();
    #[cfg(windows)]
    let status = Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status();
    #[cfg(not(any(target_os = "macos", windows)))]
    let status = Command::new("xdg-open").arg(url).status();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(_) | Err(_) => Err("the browser could not be opened".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_pages() {
        assert!(url("coffee").unwrap().starts_with("https://buymeacoffee.com/"));
        assert_eq!(url("problem"), Some("https://github.com/WhiteAvocad0/rcount/issues/new?template=desktop-problem.yml"));
        assert!(url("problem?body=x").is_none());
        assert!(url("https://example.com").is_none());
        assert!(url("").is_none());
        assert!(open("file:///etc/passwd").is_err());
    }
}

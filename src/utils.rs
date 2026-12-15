pub(crate) fn get_os() -> &'static str {
    match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "osx",
        "linux" => "linux",
        other => other,
    }
}

pub(crate) fn get_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86" => "x86",
        "x86_64" => "x86_64",
        "aarch64" => "arm64",
        other => other,
    }
}

pub(crate) fn classpath_separator() -> &'static str {
    if cfg!(windows) { ";" } else { ":" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_is_one_of_known_values() {
        let os = get_os();
        assert!(
            matches!(os, "windows" | "osx" | "linux"),
            "unexpected OS: {os}"
        );
    }

    #[test]
    fn classpath_sep_is_colon_or_semicolon() {
        let sep = classpath_separator();
        assert!(sep == ":" || sep == ";");
    }
}

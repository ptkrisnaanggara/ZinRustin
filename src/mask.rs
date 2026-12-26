//! File masks with `*` and `?`, as WinRAR reads them.

/// Matches without regard to case. A mask without a folder is compared with
/// the file name alone, one ending in `/` with every folder of the path.
pub fn matches(mask: &str, path: &str) -> bool {
    let mask = mask.trim().replace('\\', "/").to_lowercase();
    let path = path.replace('\\', "/").to_lowercase();
    if mask.is_empty() {
        return false;
    }
    if let Some(dir) = mask.strip_suffix('/') {
        let parts: Vec<&str> = path.split('/').collect();
        return if dir.contains('/') {
            (1..=parts.len()).any(|n| glob(dir, &parts[..n].join("/")))
        } else {
            parts.iter().any(|part| glob(dir, part))
        };
    }
    // `*.*` means every file, also one without a dot.
    if mask == "*" || mask == "*.*" {
        return true;
    }
    if mask.contains('/') {
        return glob(&mask, &path) || path.starts_with(&format!("{mask}/"));
    }
    glob(&mask, path.rsplit('/').next().unwrap_or(&path))
}

pub fn any(masks: &[String], path: &str) -> bool {
    masks.iter().any(|mask| matches(mask, path))
}

pub fn glob(mask: &str, text: &str) -> bool {
    let mask: Vec<char> = mask.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut m, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if m < mask.len() && mask[m] == '*' {
            star = Some((m, t));
            m += 1;
        } else if m < mask.len() && (mask[m] == '?' || mask[m] == text[t]) {
            m += 1;
            t += 1;
        } else if let Some((sm, st)) = star {
            m = sm + 1;
            t = st + 1;
            star = Some((sm, st + 1));
        } else {
            return false;
        }
    }
    mask[m..].iter().all(|c| *c == '*')
}

/// Splits a list of masks typed into one field.
pub fn split(text: &str) -> Vec<String> {
    text.split([';', '\n'])
        .flat_map(|part| {
            // Spaces separate masks too, unless quotes hold them together.
            let part = part.trim();
            if part.contains('"') {
                part.split('"')
                    .map(|s| s.trim().to_string())
                    .collect::<Vec<_>>()
            } else {
                part.split_whitespace().map(str::to_string).collect()
            }
        })
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_follow_winrar() {
        assert!(matches("*.TXT", "dir/a.txt"));
        assert!(!matches("*.txt", "dir/a.txt.bak"));
        assert!(matches("*.*", "README"));
        assert!(matches("a?c*", "x/abcdef"));
        assert!(matches("node_modules/", "p/node_modules/x/y.js"));
        assert!(!matches("node/", "p/node_modules/x"));
        assert!(matches("p\\*.js", "p/a.js"));
        assert!(matches("docs", "x/docs"));
        assert!(!matches("", "a"));
        assert!(glob("*a*b", "xxaxxab"));
        assert_eq!(split("*.bak;*.tmp \"a b\""), vec!["*.bak", "*.tmp", "a b"]);
    }
}

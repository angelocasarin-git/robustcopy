use crate::config::{AgeLimit, AttrFlags, Config};
use std::fs::Metadata;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Glob matcher supporting `*` (any sequence of chars) and `?` (single char).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_match_chars(&p, &t)
}

fn glob_match_chars(p: &[char], t: &[char]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}

pub fn matches_any_file_pattern(patterns: &[String], file_name: &str, full_path: &Path) -> bool {
    let full_str = full_path.to_string_lossy();
    patterns.iter().any(|pat| {
        if pat.contains('/') {
            glob_match(pat, &full_str)
        } else {
            glob_match(pat, file_name)
        }
    })
}

pub fn matches_include_files(cfg: &Config, file_name: &str, full_path: &Path) -> bool {
    if cfg.include_files.is_empty() {
        return true;
    }
    matches_any_file_pattern(&cfg.include_files, file_name, full_path)
}

pub fn is_excluded_file(cfg: &Config, file_name: &str, full_path: &Path) -> bool {
    if cfg.exclude_files.is_empty() {
        return false;
    }
    matches_any_file_pattern(&cfg.exclude_files, file_name, full_path)
}

pub fn is_excluded_dir(cfg: &Config, dir_name: &str, full_path: &Path, rel_path: &Path) -> bool {
    if cfg.exclude_dirs.is_empty() {
        return false;
    }
    let full_str = full_path.to_string_lossy();
    let full_norm = full_str.trim_end_matches('/');
    let rel_str = rel_path.to_string_lossy();
    let rel_norm = rel_str.trim_end_matches('/');

    cfg.exclude_dirs.iter().any(|pat| {
        let pat_norm = pat.trim_end_matches('/');
        if pat_norm.starts_with('/') {
            glob_match(pat_norm, full_norm)
        } else if pat_norm.contains('/') {
            glob_match(pat_norm, rel_norm) || glob_match(pat_norm, full_norm)
        } else {
            glob_match(pat_norm, dir_name)
        }
    })
}

pub fn system_time_to_epoch_nanos(st: SystemTime) -> (i64, i64) {
    match st.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_nanos() as i64),
        Err(e) => {
            let d = e.duration();
            let secs = d.as_secs() as i64;
            let nanos = d.subsec_nanos() as i64;
            if nanos == 0 {
                (-secs, 0)
            } else {
                (-secs - 1, 1_000_000_000 - nanos)
            }
        }
    }
}

/// Evaluates `/MIN`, `/MAX`, `/MAXAGE`, `/MINAGE`, `/MAXLAD`, `/MINLAD`, `/IA`, `/XA`.
pub fn passes_file_filters(
    cfg: &Config,
    file_name: &str,
    meta: &Metadata,
    now_epoch_secs: i64,
) -> bool {
    let size = meta.len();
    if let Some(min_sz) = cfg.min_size
        && size < min_sz
    {
        return false;
    }
    if let Some(max_sz) = cfg.max_size
        && size > max_sz
    {
        return false;
    }

    if let Ok(mtime) = meta.modified() {
        let (mtime_secs, _) = system_time_to_epoch_nanos(mtime);
        if let Some(limit) = cfg.max_age
            && is_older_than(mtime_secs, limit, now_epoch_secs)
        {
            return false;
        }
        if let Some(limit) = cfg.min_age
            && is_newer_than(mtime_secs, limit, now_epoch_secs)
        {
            return false;
        }
    }

    if let Ok(atime) = meta.accessed() {
        let (atime_secs, _) = system_time_to_epoch_nanos(atime);
        if let Some(limit) = cfg.max_lad
            && is_older_than(atime_secs, limit, now_epoch_secs)
        {
            return false;
        }
        if let Some(limit) = cfg.min_lad
            && is_newer_than(atime_secs, limit, now_epoch_secs)
        {
            return false;
        }
    }

    if let Some(ref ia) = cfg.include_attrs
        && !ia.is_empty()
        && !matches_any_attr(ia, file_name, meta)
    {
        return false;
    }

    if let Some(ref xa) = cfg.exclude_attrs
        && !xa.is_empty()
        && matches_any_attr(xa, file_name, meta)
    {
        return false;
    }

    true
}

fn age_threshold_epoch(limit: AgeLimit, now_epoch_secs: i64) -> i64 {
    match limit {
        AgeLimit::Days(days) | AgeLimit::Raw(days) => {
            now_epoch_secs.saturating_sub((days as i64).saturating_mul(86_400))
        }
        AgeLimit::DateEpochSecs(epoch) => epoch,
    }
}

fn is_older_than(file_secs: i64, limit: AgeLimit, now_epoch_secs: i64) -> bool {
    let cutoff = age_threshold_epoch(limit, now_epoch_secs);
    file_secs < cutoff
}

fn is_newer_than(file_secs: i64, limit: AgeLimit, now_epoch_secs: i64) -> bool {
    let cutoff = age_threshold_epoch(limit, now_epoch_secs);
    file_secs > cutoff
}

fn matches_any_attr(flags: &AttrFlags, file_name: &str, meta: &Metadata) -> bool {
    let mode = meta.permissions().mode();
    let is_hidden = file_name.starts_with('.') && file_name != "." && file_name != "..";
    let is_readonly = (mode & 0o200) == 0;
    let is_exec = (mode & 0o111) != 0;

    (flags.hidden && is_hidden)
        || (flags.readonly && is_readonly)
        || (flags.executable && is_exec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn glob_matching() {
        assert!(glob_match("*.rs", "main.rs"));
        assert!(glob_match("foo?bar.*", "fooxbar.txt"));
        assert!(!glob_match("foo?bar.*", "foobar.txt"));
        assert!(glob_match("*", "anything.log"));
        assert!(glob_match("a*b*c", "axxxbyyyc"));
    }

    #[test]
    fn excludes_files_and_dirs_by_name_or_full_path() {
        let cfg = Config {
            exclude_files: vec!["*.tmp".into(), "/src/secret.txt".into()],
            exclude_dirs: vec!["target".into(), "/src/build".into()],
            ..Default::default()
        };

        assert!(is_excluded_file(&cfg, "a.tmp", Path::new("/src/a.tmp")));
        assert!(is_excluded_file(&cfg, "secret.txt", Path::new("/src/secret.txt")));
        assert!(!is_excluded_file(&cfg, "main.rs", Path::new("/src/main.rs")));

        assert!(is_excluded_dir(
            &cfg,
            "target",
            Path::new("/src/target"),
            Path::new("target")
        ));
        assert!(is_excluded_dir(
            &cfg,
            "build",
            Path::new("/src/build"),
            Path::new("build")
        ));
        assert!(!is_excluded_dir(
            &cfg,
            "other",
            Path::new("/src/other"),
            Path::new("other")
        ));
    }

    #[test]
    fn size_and_attr_filters() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(".hidden_exec");
        std::fs::write(&p, b"hello world").unwrap();
        let mut perms = std::fs::metadata(&p).unwrap().permissions();
        perms.set_mode(0o555);
        std::fs::set_permissions(&p, perms).unwrap();

        let meta = File::open(&p).unwrap().metadata().unwrap();
        let mut cfg = Config {
            min_size: Some(5),
            max_size: Some(20),
            include_attrs: Some(AttrFlags::from_str_flags("H").unwrap()),
            ..Default::default()
        };
        assert!(passes_file_filters(&cfg, ".hidden_exec", &meta, 2_000_000_000));

        cfg.exclude_attrs = Some(AttrFlags::from_str_flags("R").unwrap());
        assert!(!passes_file_filters(&cfg, ".hidden_exec", &meta, 2_000_000_000));

        // Restore write bit so tempdir cleanup succeeds.
        let mut restore = meta.permissions();
        restore.set_mode(0o644);
        std::fs::set_permissions(&p, restore).unwrap();
    }
}

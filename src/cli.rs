use crate::config::{AgeLimit, AttrFlags, Config, CopyFlags, DirCopyFlags, LogTarget};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseOutcome {
    Run(Config),
    Help,
    Version,
    Quit(Config),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListMode {
    None,
    IncludeFiles,
    ExcludeFiles,
    ExcludeDirs,
}

const KNOWN_SWITCHES: &[&str] = &[
    "?", "S", "E", "LEV", "Z", "PURGE", "MIR", "MOV", "MOVE", "CREATE", "SL", "COPY", "COPYALL",
    "NOCOPY", "DCOPY", "NODCOPY", "TIMFIX", "J", "SPARSE", "FFT", "DST", "XJ", "XJD", "XJF",
    "MT", "IPG", "IOMAXSIZE", "IORATE", "THRESHOLD", "IF", "XF", "XD", "XC", "XN", "XO", "XL",
    "XX", "IS", "IT", "MAX", "MIN", "MAXAGE", "MINAGE", "MAXLAD", "MINLAD", "IA", "XA", "R", "W",
    "RH", "PF", "MON", "MOT", "L", "V", "X", "TS", "FP", "BYTES", "NS", "NC", "NFL", "NDL", "NP",
    "ETA", "NJH", "NJS", "TEE", "LOG", "LOG+", "UNILOG", "UNILOG+", "JOB", "SAVE", "QUIT", "NOSD",
    "NODD", "SD", "DD",
];

/// Returns true only when `tok` looks like a Robocopy `/SWITCH` rather than a Linux path.
/// A Linux path like `/tmp/foo/bar` contains a second `/` in the key part and is never mistaken
/// for a switch. A top-level Linux path like `/tmp` has no second `/`, so we only treat it as
/// a switch if its uppercase key matches `KNOWN_SWITCHES`.
pub fn is_known_switch(tok: &str) -> bool {
    if !tok.starts_with('/') || tok.len() < 2 {
        return false;
    }
    let after_slash = &tok[1..];
    let key = match after_slash.split_once(':') {
        Some((k, _)) => k,
        None => after_slash,
    };
    if key.contains('/') || key.is_empty() {
        return false;
    }
    let upper = key.to_ascii_uppercase();
    KNOWN_SWITCHES.contains(&upper.as_str())
}

pub fn parse_args(args: &[String]) -> Result<ParseOutcome, String> {
    if args.is_empty() {
        return Ok(ParseOutcome::Help);
    }

    for a in args {
        if a == "--" {
            break;
        }
        if a == "/?" || a == "-?" || a == "-h" || a == "--help" {
            return Ok(ParseOutcome::Help);
        }
        if a == "--version" || a == "-V" {
            return Ok(ParseOutcome::Version);
        }
    }

    let mut cfg = Config::default();
    let mut list_mode = ListMode::None;
    let mut job_depth = 0usize;

    parse_tokens(args, &mut cfg, &mut list_mode, &mut job_depth)?;

    // Validate mutual exclusions and required arguments
    if cfg.mt_threads.is_some() && cfg.ipg_ms.is_some() {
        return Err("Invalid Parameter Combination : /MT and /IPG cannot be used together".to_string());
    }

    if let Some(ref save_path) = cfg.save_job {
        write_job_file(save_path, &cfg)?;
    }

    if cfg.quit_after_parse {
        return Ok(ParseOutcome::Quit(cfg));
    }

    if cfg.source.is_none() || cfg.destination.is_none() {
        return Err("Source or destination directory not specified".to_string());
    }

    Ok(ParseOutcome::Run(cfg))
}

fn map_long_flag(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "s" | "subdirs" => Some("S"),
        "e" | "empty-subdirs" => Some("E"),
        "lev" | "max-depth" => Some("LEV"),
        "z" | "restartable" => Some("Z"),
        "purge" => Some("PURGE"),
        "mir" | "mirror" => Some("MIR"),
        "mov" | "move-files" => Some("MOV"),
        "move" => Some("MOVE"),
        "create" => Some("CREATE"),
        "sl" | "symlinks" | "copy-links" => Some("SL"),
        "copy" => Some("COPY"),
        "copyall" | "copy-all" => Some("COPYALL"),
        "nocopy" | "no-copy" => Some("NOCOPY"),
        "dcopy" | "dir-copy" => Some("DCOPY"),
        "nodcopy" | "no-dcopy" => Some("NODCOPY"),
        "timfix" => Some("TIMFIX"),
        "j" | "unbuffered" => Some("J"),
        "sparse" => Some("SPARSE"),
        "fft" | "fat-times" => Some("FFT"),
        "dst" => Some("DST"),
        "xj" | "exclude-symlinks" => Some("XJ"),
        "xjd" | "exclude-dir-symlinks" => Some("XJD"),
        "xjf" | "exclude-file-symlinks" => Some("XJF"),
        "mt" | "threads" => Some("MT"),
        "ipg" => Some("IPG"),
        "iomaxsize" | "io-max-size" => Some("IOMAXSIZE"),
        "iorate" | "io-rate" => Some("IORATE"),
        "threshold" | "io-threshold" => Some("THRESHOLD"),
        "if" | "include" => Some("IF"),
        "xf" | "exclude" => Some("XF"),
        "xd" | "exclude-dir" => Some("XD"),
        "xc" | "exclude-changed" => Some("XC"),
        "xn" | "exclude-newer" => Some("XN"),
        "xo" | "exclude-older" => Some("XO"),
        "xl" | "exclude-lonely" => Some("XL"),
        "xx" | "exclude-extra" => Some("XX"),
        "is" | "include-same" => Some("IS"),
        "it" | "include-tweaked" => Some("IT"),
        "max" | "max-size" => Some("MAX"),
        "min" | "min-size" => Some("MIN"),
        "maxage" | "max-age" => Some("MAXAGE"),
        "minage" | "min-age" => Some("MINAGE"),
        "maxlad" | "max-lad" => Some("MAXLAD"),
        "minlad" | "min-lad" => Some("MINLAD"),
        "ia" | "include-attrs" => Some("IA"),
        "xa" | "exclude-attrs" => Some("XA"),
        "r" | "retries" | "retry" => Some("R"),
        "w" | "wait" => Some("W"),
        "rh" | "run-hours" => Some("RH"),
        "pf" | "per-file" => Some("PF"),
        "mon" | "monitor-changes" => Some("MON"),
        "mot" | "monitor-time" => Some("MOT"),
        "l" | "list-only" | "dry-run" => Some("L"),
        "v" | "verbose" => Some("V"),
        "x" | "report-extra" => Some("X"),
        "ts" | "timestamps" => Some("TS"),
        "fp" | "full-path" => Some("FP"),
        "bytes" => Some("BYTES"),
        "ns" | "no-size" => Some("NS"),
        "nc" | "no-class" => Some("NC"),
        "nfl" | "no-file-list" => Some("NFL"),
        "ndl" | "no-dir-list" => Some("NDL"),
        "np" | "no-progress" => Some("NP"),
        "eta" => Some("ETA"),
        "njh" | "no-job-header" => Some("NJH"),
        "njs" | "no-job-summary" => Some("NJS"),
        "tee" => Some("TEE"),
        "log" => Some("LOG"),
        "log+" | "log-append" => Some("LOG+"),
        "unilog" => Some("UNILOG"),
        "unilog+" | "unilog-append" => Some("UNILOG+"),
        "job" => Some("JOB"),
        "save" => Some("SAVE"),
        "quit" => Some("QUIT"),
        "nosd" => Some("NOSD"),
        "nodd" => Some("NODD"),
        "sd" | "source" => Some("SD"),
        "dd" | "dest" | "destination" => Some("DD"),
        _ => None,
    }
}

fn map_short_flag(ch: char) -> Option<&'static str> {
    match ch {
        's' => Some("S"),
        'e' => Some("E"),
        'z' => Some("Z"),
        'l' | 'n' => Some("L"),
        'v' => Some("V"),
        'x' => Some("X"),
        'r' => Some("R"),
        'w' => Some("W"),
        'j' => Some("MT"),
        _ => None,
    }
}

fn switch_requires_value(key: &str) -> bool {
    matches!(
        key,
        "LEV"
            | "COPY"
            | "DCOPY"
            | "SPARSE"
            | "IPG"
            | "IOMAXSIZE"
            | "IORATE"
            | "THRESHOLD"
            | "MAX"
            | "MIN"
            | "MAXAGE"
            | "MINAGE"
            | "MAXLAD"
            | "MINLAD"
            | "IA"
            | "XA"
            | "R"
            | "W"
            | "RH"
            | "MON"
            | "MOT"
            | "LOG"
            | "LOG+"
            | "UNILOG"
            | "UNILOG+"
            | "JOB"
            | "SAVE"
            | "SD"
            | "DD"
    )
}

fn parse_tokens(
    tokens: &[String],
    cfg: &mut Config,
    list_mode: &mut ListMode,
    job_depth: &mut usize,
) -> Result<(), String> {
    let mut i = 0usize;
    let mut end_of_options = false;
    while i < tokens.len() {
        let tok = &tokens[i];

        if !end_of_options && tok == "--" {
            *list_mode = ListMode::None;
            end_of_options = true;
            i += 1;
            continue;
        }

        if !end_of_options && is_known_switch(tok) {
            *list_mode = ListMode::None;
            let after_slash = &tok[1..];
            let (raw_key, raw_val) = match after_slash.split_once(':') {
                Some((k, v)) => (k, Some(v)),
                None => (after_slash, None),
            };
            apply_switch_key(tok, &raw_key.to_ascii_uppercase(), raw_val, cfg, list_mode, job_depth)?;
            i += 1;
            continue;
        }

        if !end_of_options && tok.starts_with("--") && tok.len() > 2 {
            *list_mode = ListMode::None;
            let body = &tok[2..];
            let (raw_name, inline_val) = if let Some((k, v)) = body.split_once('=') {
                (k, Some(v))
            } else if let Some((k, v)) = body.split_once(':') {
                (k, Some(v))
            } else {
                (body, None)
            };
            let key = map_long_flag(raw_name)
                .ok_or_else(|| format!("Invalid Parameter : \"{tok}\""))?;
            let mut val_owned: Option<String> = inline_val.map(|s| s.to_string());
            if val_owned.is_none()
                && (switch_requires_value(key) || raw_name.eq_ignore_ascii_case("threads"))
            {
                if i + 1 >= tokens.len() {
                    return Err(format!("Invalid Parameter : \"{tok}\" (missing value for --{raw_name})"));
                }
                i += 1;
                val_owned = Some(tokens[i].clone());
            }
            apply_switch_key(tok, key, val_owned.as_deref(), cfg, list_mode, job_depth)?;
            i += 1;
            continue;
        }

        if !end_of_options && tok.starts_with('-') && tok.len() > 1 {
            *list_mode = ListMode::None;
            let body = &tok[1..];
            let (flag_part, inline_val) = if let Some((k, v)) = body.split_once('=') {
                (k, Some(v))
            } else if let Some((k, v)) = body.split_once(':') {
                (k, Some(v))
            } else {
                (body, None)
            };
            let chars: Vec<char> = flag_part.chars().collect();
            if chars.len() == 1 {
                let ch = chars[0];
                let key = map_short_flag(ch)
                    .ok_or_else(|| format!("Invalid Parameter : \"{tok}\""))?;
                let mut val_owned: Option<String> = inline_val.map(|s| s.to_string());
                if val_owned.is_none() && (switch_requires_value(key) || key == "MT") {
                    if i + 1 >= tokens.len() {
                        return Err(format!("Invalid Parameter : \"{tok}\" (missing value for -{ch})"));
                    }
                    i += 1;
                    val_owned = Some(tokens[i].clone());
                }
                apply_switch_key(tok, key, val_owned.as_deref(), cfg, list_mode, job_depth)?;
                i += 1;
                continue;
            } else if inline_val.is_none() {
                for ch in chars {
                    let key = map_short_flag(ch)
                        .ok_or_else(|| format!("Invalid Parameter : \"{tok}\""))?;
                    if switch_requires_value(key) || key == "MT" {
                        return Err(format!("Invalid Parameter : \"{tok}\""));
                    }
                    apply_switch_key(tok, key, None, cfg, list_mode, job_depth)?;
                }
                i += 1;
                continue;
            } else {
                return Err(format!("Invalid Parameter : \"{tok}\""));
            }
        }

        match *list_mode {
            ListMode::IncludeFiles => {
                cfg.include_files.push(tok.clone());
                i += 1;
                continue;
            }
            ListMode::ExcludeFiles => {
                cfg.exclude_files.push(tok.clone());
                i += 1;
                continue;
            }
            ListMode::ExcludeDirs => {
                cfg.exclude_dirs.push(tok.clone());
                i += 1;
                continue;
            }
            ListMode::None => {}
        }

        if cfg.source.is_none() && !cfg.nosd {
            cfg.source = Some(PathBuf::from(tok));
        } else if cfg.destination.is_none() && !cfg.nodd {
            cfg.destination = Some(PathBuf::from(tok));
        } else if !end_of_options && tok.starts_with('/') && !tok[1..].contains('/') {
            // Single-slash unknown switch typo (e.g. `/MIRR`) rather than a nested Linux path.
            return Err(format!("Invalid Parameter : \"{tok}\""));
        } else {
            cfg.include_files.push(tok.clone());
        }
        i += 1;
    }
    Ok(())
}

fn apply_switch_key(
    tok: &str,
    key: &str,
    raw_val: Option<&str>,
    cfg: &mut Config,
    list_mode: &mut ListMode,
    job_depth: &mut usize,
) -> Result<(), String> {
    let require_val = |k: &str| -> Result<&str, String> {
        raw_val
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("Invalid Parameter : \"{tok}\" (missing value for /{k})"))
    };

    let forbid_val = || -> Result<(), String> {
        if raw_val.is_some() {
            Err(format!("Invalid Parameter : \"{tok}\""))
        } else {
            Ok(())
        }
    };

    match key {
        "S" => {
            forbid_val()?;
            cfg.subdirs = true;
        }
        "E" => {
            forbid_val()?;
            cfg.empty_subdirs = true;
        }
        "LEV" => {
            let v = require_val("LEV")?;
            let n: usize = v
                .parse()
                .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?;
            cfg.max_level = Some(n);
        }
        "Z" => {
            forbid_val()?;
            cfg.restartable = true;
        }
        "PURGE" => {
            forbid_val()?;
            cfg.purge = true;
        }
        "MIR" => {
            forbid_val()?;
            cfg.mirror = true;
            cfg.empty_subdirs = true;
            cfg.purge = true;
        }
        "MOV" => {
            forbid_val()?;
            cfg.mov_files = true;
        }
        "MOVE" => {
            forbid_val()?;
            cfg.move_all = true;
        }
        "CREATE" => {
            forbid_val()?;
            cfg.create_zero_byte = true;
        }
        "SL" => {
            forbid_val()?;
            cfg.copy_symlinks = true;
        }
        "COPY" => {
            let v = require_val("COPY")?;
            cfg.copy_flags = CopyFlags::from_str_flags(v)
                .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?;
        }
        "COPYALL" => {
            forbid_val()?;
            cfg.copy_flags = CopyFlags::all();
        }
        "NOCOPY" => {
            forbid_val()?;
            cfg.copy_flags = CopyFlags::none();
        }
        "DCOPY" => {
            let v = require_val("DCOPY")?;
            cfg.dcopy_flags = DirCopyFlags::from_str_flags(v)
                .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?;
        }
        "NODCOPY" => {
            forbid_val()?;
            cfg.dcopy_flags = DirCopyFlags::none();
        }
        "TIMFIX" => {
            forbid_val()?;
            cfg.timfix = true;
        }
        "J" => {
            forbid_val()?;
            cfg.unbuffered = true;
        }
        "SPARSE" => {
            let v = require_val("SPARSE")?;
            match v.to_ascii_uppercase().as_str() {
                "YES" | "Y" | "1" | "TRUE" => cfg.sparse = Some(true),
                "NO" | "N" | "0" | "FALSE" => cfg.sparse = Some(false),
                _ => return Err(format!("Invalid Parameter : \"{tok}\" (/SPARSE expects YES or NO)")),
            }
        }
        "FFT" => {
            forbid_val()?;
            cfg.fat_times = true;
        }
        "DST" => {
            forbid_val()?;
            cfg.dst_adjust = true;
        }
        "XJ" => {
            forbid_val()?;
            cfg.exclude_junctions = true;
        }
        "XJD" => {
            forbid_val()?;
            cfg.exclude_dir_junctions = true;
        }
        "XJF" => {
            forbid_val()?;
            cfg.exclude_file_junctions = true;
        }
        "MT" => {
            let n = match raw_val {
                Some(v) => {
                    let parsed: usize = v
                        .parse()
                        .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?;
                    if !(1..=128).contains(&parsed) {
                        return Err(format!("Invalid Parameter : \"{tok}\" (/MT must be 1..128)"));
                    }
                    parsed
                }
                None => 8,
            };
            cfg.mt_threads = Some(n);
        }
        "IPG" => {
            let v = require_val("IPG")?;
            let ms: u64 = v
                .parse()
                .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?;
            cfg.ipg_ms = Some(ms);
        }
        "IOMAXSIZE" => {
            let v = require_val("IOMAXSIZE")?;
            let sz = parse_byte_size(v).map_err(|_| format!("Invalid Parameter : \"{tok}\""))?;
            if sz == 0 {
                return Err(format!("Invalid Parameter : \"{tok}\" (/IOMAXSIZE must be > 0)"));
            }
            cfg.io_max_size = Some(sz);
        }
        "IORATE" => {
            let v = require_val("IORATE")?;
            let rate = parse_byte_size(v).map_err(|_| format!("Invalid Parameter : \"{tok}\""))?;
            if rate == 0 {
                return Err(format!("Invalid Parameter : \"{tok}\" (/IORATE must be > 0)"));
            }
            cfg.io_rate = Some(rate);
        }
        "THRESHOLD" => {
            let v = require_val("THRESHOLD")?;
            cfg.io_threshold =
                Some(parse_byte_size(v).map_err(|_| format!("Invalid Parameter : \"{tok}\""))?);
        }
        "IF" => {
            forbid_val()?;
            *list_mode = ListMode::IncludeFiles;
        }
        "XF" => {
            forbid_val()?;
            *list_mode = ListMode::ExcludeFiles;
        }
        "XD" => {
            forbid_val()?;
            *list_mode = ListMode::ExcludeDirs;
        }
        "XC" => {
            forbid_val()?;
            cfg.exclude_changed = true;
        }
        "XN" => {
            forbid_val()?;
            cfg.exclude_newer = true;
        }
        "XO" => {
            forbid_val()?;
            cfg.exclude_older = true;
        }
        "XL" => {
            forbid_val()?;
            cfg.exclude_lonely = true;
        }
        "XX" => {
            forbid_val()?;
            cfg.exclude_extra = true;
        }
        "IS" => {
            forbid_val()?;
            cfg.include_same = true;
        }
        "IT" => {
            forbid_val()?;
            cfg.include_tweaked = true;
        }
        "MAX" => {
            let v = require_val("MAX")?;
            cfg.max_size =
                Some(parse_byte_size(v).map_err(|_| format!("Invalid Parameter : \"{tok}\""))?);
        }
        "MIN" => {
            let v = require_val("MIN")?;
            cfg.min_size =
                Some(parse_byte_size(v).map_err(|_| format!("Invalid Parameter : \"{tok}\""))?);
        }
        "MAXAGE" => {
            let v = require_val("MAXAGE")?;
            cfg.max_age =
                Some(parse_age_limit(v).map_err(|_| format!("Invalid Parameter : \"{tok}\""))?);
        }
        "MINAGE" => {
            let v = require_val("MINAGE")?;
            cfg.min_age =
                Some(parse_age_limit(v).map_err(|_| format!("Invalid Parameter : \"{tok}\""))?);
        }
        "MAXLAD" => {
            let v = require_val("MAXLAD")?;
            cfg.max_lad =
                Some(parse_age_limit(v).map_err(|_| format!("Invalid Parameter : \"{tok}\""))?);
        }
        "MINLAD" => {
            let v = require_val("MINLAD")?;
            cfg.min_lad =
                Some(parse_age_limit(v).map_err(|_| format!("Invalid Parameter : \"{tok}\""))?);
        }
        "IA" => {
            let v = require_val("IA")?;
            cfg.include_attrs = Some(
                AttrFlags::from_str_flags(v)
                    .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?,
            );
        }
        "XA" => {
            let v = require_val("XA")?;
            cfg.exclude_attrs = Some(
                AttrFlags::from_str_flags(v)
                    .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?,
            );
        }
        "R" => {
            let v = require_val("R")?;
            cfg.retries = v
                .parse()
                .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?;
        }
        "W" => {
            let v = require_val("W")?;
            cfg.wait_secs = v
                .parse()
                .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?;
        }
        "RH" => {
            let v = require_val("RH")?;
            cfg.run_hours =
                Some(parse_run_hours(v).map_err(|_| format!("Invalid Parameter : \"{tok}\""))?);
        }
        "PF" => {
            forbid_val()?;
            cfg.per_file = true;
        }
        "MON" => {
            let v = require_val("MON")?;
            cfg.mon_changes = Some(
                v.parse()
                    .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?,
            );
        }
        "MOT" => {
            let v = require_val("MOT")?;
            cfg.mot_minutes = Some(
                v.parse()
                    .map_err(|_| format!("Invalid Parameter : \"{tok}\""))?,
            );
        }
        "L" => {
            forbid_val()?;
            cfg.list_only = true;
        }
        "V" => {
            forbid_val()?;
            cfg.verbose = true;
        }
        "X" => {
            forbid_val()?;
            cfg.report_extra = true;
        }
        "TS" => {
            forbid_val()?;
            cfg.timestamps = true;
        }
        "FP" => {
            forbid_val()?;
            cfg.full_path = true;
        }
        "BYTES" => {
            forbid_val()?;
            cfg.bytes = true;
        }
        "NS" => {
            forbid_val()?;
            cfg.no_size = true;
        }
        "NC" => {
            forbid_val()?;
            cfg.no_class = true;
        }
        "NFL" => {
            forbid_val()?;
            cfg.no_file_list = true;
        }
        "NDL" => {
            forbid_val()?;
            cfg.no_dir_list = true;
        }
        "NP" => {
            forbid_val()?;
            cfg.no_progress = true;
        }
        "ETA" => {
            forbid_val()?;
            cfg.eta = true;
        }
        "NJH" => {
            forbid_val()?;
            cfg.no_job_header = true;
        }
        "NJS" => {
            forbid_val()?;
            cfg.no_job_summary = true;
        }
        "TEE" => {
            forbid_val()?;
            cfg.tee = true;
        }
        "LOG" => {
            let v = require_val("LOG")?;
            cfg.log_target = Some(LogTarget {
                path: PathBuf::from(v),
                append: false,
                unicode: false,
            });
        }
        "LOG+" => {
            let v = require_val("LOG+")?;
            cfg.log_target = Some(LogTarget {
                path: PathBuf::from(v),
                append: true,
                unicode: false,
            });
        }
        "UNILOG" => {
            let v = require_val("UNILOG")?;
            cfg.log_target = Some(LogTarget {
                path: PathBuf::from(v),
                append: false,
                unicode: true,
            });
        }
        "UNILOG+" => {
            let v = require_val("UNILOG+")?;
            cfg.log_target = Some(LogTarget {
                path: PathBuf::from(v),
                append: true,
                unicode: true,
            });
        }
        "NOSD" => {
            forbid_val()?;
            cfg.nosd = true;
            cfg.source = None;
        }
        "NODD" => {
            forbid_val()?;
            cfg.nodd = true;
            cfg.destination = None;
        }
        "SD" => {
            let v = require_val("SD")?;
            cfg.source = Some(PathBuf::from(v));
        }
        "DD" => {
            let v = require_val("DD")?;
            cfg.destination = Some(PathBuf::from(v));
        }
        "QUIT" => {
            forbid_val()?;
            cfg.quit_after_parse = true;
        }
        "SAVE" => {
            let v = require_val("SAVE")?;
            cfg.save_job = Some(resolve_save_job_path(v));
        }
        "JOB" => {
            let v = require_val("JOB")?;
            if *job_depth >= 8 {
                return Err(format!("Circular or deeply nested /JOB reference: \"{v}\""));
            }
            let job_path = resolve_read_job_path(v)?;
            let job_tokens = load_job_tokens(&job_path)?;
            cfg.loaded_jobs.push(job_path);
            *job_depth += 1;
            let mut inner_mode = ListMode::None;
            parse_tokens(&job_tokens, cfg, &mut inner_mode, job_depth)?;
            *job_depth -= 1;
        }
        _ => return Err(format!("Invalid Parameter : \"{tok}\"")),
    }

    if !matches!(key, "IF" | "XF" | "XD" | "SD" | "DD" | "JOB" | "SAVE") {
        let summary_tok = if let Some(v) = raw_val {
            if tok.starts_with('/') {
                tok.to_string()
            } else {
                format!("/{key}:{v}")
            }
        } else if tok.starts_with('/') {
            tok.to_string()
        } else {
            format!("/{key}")
        };
        cfg.raw_options_summary.push(summary_tok);
    }

    Ok(())
}

pub fn parse_run_hours(s: &str) -> Result<(u16, u16), String> {
    let (a, b) = s
        .trim()
        .split_once('-')
        .ok_or_else(|| "Expected HHMM-HHMM".to_string())?;
    let parse_hhmm = |part: &str| -> Result<u16, String> {
        if part.len() != 4 || !part.chars().all(|c| c.is_ascii_digit()) {
            return Err("Expected 4-digit HHMM".to_string());
        }
        let hh: u16 = part[..2].parse().map_err(|_| "Bad hour".to_string())?;
        let mm: u16 = part[2..].parse().map_err(|_| "Bad minute".to_string())?;
        if hh > 23 || mm > 59 {
            return Err("Hour or minute out of range".to_string());
        }
        Ok(hh * 60 + mm)
    };
    let start = parse_hhmm(a)?;
    let end = parse_hhmm(b)?;
    if start == end {
        return Err("Start and end run hours cannot be equal".to_string());
    }
    Ok((start, end))
}

pub fn parse_byte_size(s: &str) -> Result<u64, String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err("Empty byte size".to_string());
    }
    let last = trimmed.chars().last().unwrap();
    let (num_part, mult) = match last.to_ascii_uppercase() {
        'K' => (&trimmed[..trimmed.len() - 1], 1024u64),
        'M' => (&trimmed[..trimmed.len() - 1], 1024u64 * 1024),
        'G' => (&trimmed[..trimmed.len() - 1], 1024u64 * 1024 * 1024),
        'T' => (&trimmed[..trimmed.len() - 1], 1024u64 * 1024 * 1024 * 1024),
        _ => (trimmed, 1u64),
    };
    let n: u64 = num_part.parse().map_err(|_| format!("Invalid size: {s}"))?;
    n.checked_mul(mult)
        .ok_or_else(|| format!("Size overflow: {s}"))
}

pub fn parse_age_limit(s: &str) -> Result<AgeLimit, String> {
    let trimmed = s.trim();
    let n: u64 = trimmed.parse().map_err(|_| format!("Invalid age: {s}"))?;
    if trimmed.len() == 8 && n >= 19_000_101 {
        let year = (n / 10_000) as i32;
        let month = ((n / 100) % 100) as i32;
        let day = (n % 100) as i32;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return Err(format!("Invalid YYYYMMDD date: {s}"));
        }
        let epoch = ymd_to_local_epoch(year, month, day)?;
        Ok(AgeLimit::DateEpochSecs(epoch))
    } else if n < 1900 {
        Ok(AgeLimit::Days(n))
    } else {
        Ok(AgeLimit::Raw(n))
    }
}

fn ymd_to_local_epoch(year: i32, month: i32, day: i32) -> Result<i64, String> {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = year - 1900;
    tm.tm_mon = month - 1;
    tm.tm_mday = day;
    tm.tm_hour = 0;
    tm.tm_min = 0;
    tm.tm_sec = 0;
    tm.tm_isdst = -1;
    let t = unsafe { libc::mktime(&mut tm) };
    if t == -1 {
        Err(format!("Failed to convert date {year:04}-{month:02}-{day:02}"))
    } else {
        Ok(t as i64)
    }
}

fn resolve_save_job_path(name: &str) -> PathBuf {
    let p = Path::new(name);
    if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("rcj")) == Some(true)
    {
        p.to_path_buf()
    } else {
        PathBuf::from(format!("{name}.rcj"))
    }
}

fn resolve_read_job_path(name: &str) -> Result<PathBuf, String> {
    let direct = PathBuf::from(name);
    if direct.exists() {
        return Ok(direct);
    }
    let with_ext = resolve_save_job_path(name);
    if with_ext.exists() {
        return Ok(with_ext);
    }
    Err(format!("Cannot find job file \"{name}\""))
}

fn load_job_tokens(path: &Path) -> Result<Vec<String>, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("Cannot read job file \"{}\": {e}", path.display()))?;
    let mut tokens = Vec::new();
    for line in content.lines() {
        let stripped = strip_rcj_comment(line);
        tokenize_rcj_line(stripped, &mut tokens)?;
    }
    Ok(tokens)
}

fn strip_rcj_comment(line: &str) -> &str {
    // Strip `::` comments outside double quotes.
    let mut in_quotes = false;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => in_quotes = !in_quotes,
            b':' if !in_quotes && i + 1 < bytes.len() && bytes[i + 1] == b':' => {
                return &line[..i];
            }
            _ => {}
        }
        i += 1;
    }
    line
}

fn tokenize_rcj_line(line: &str, out: &mut Vec<String>) -> Result<(), String> {
    let mut current = String::new();
    let mut in_quotes = false;
    let mut has_token = false;

    for ch in line.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    out.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if in_quotes {
        return Err("Unterminated quote in job file".to_string());
    }
    if has_token {
        out.push(current);
    }
    Ok(())
}

fn quote_if_needed(s: &str) -> String {
    if s.chars().any(char::is_whitespace) || s.contains("::") {
        format!("\"{s}\"")
    } else {
        s.to_string()
    }
}

pub fn write_job_file(path: &Path, cfg: &Config) -> Result<(), String> {
    let mut out = String::new();
    out.push_str("::\n");
    out.push_str(":: RobustCopy Job\n");
    out.push_str("::\n\n");

    if let Some(ref sd) = cfg.source {
        out.push_str(&format!("::\n:: Source Directory :\n::\n\t/SD:{}\n\n", quote_if_needed(&sd.display().to_string())));
    } else if cfg.nosd {
        out.push_str("\t/NOSD\n\n");
    }

    if let Some(ref dd) = cfg.destination {
        out.push_str(&format!("::\n:: Destination Directory :\n::\n\t/DD:{}\n\n", quote_if_needed(&dd.display().to_string())));
    } else if cfg.nodd {
        out.push_str("\t/NODD\n\n");
    }

    out.push_str("::\n:: Include These Files :\n::\n\t/IF\n");
    if cfg.include_files.is_empty() {
        out.push_str("\t\t*\n");
    } else {
        for f in &cfg.include_files {
            out.push_str(&format!("\t\t{}\n", quote_if_needed(f)));
        }
    }
    out.push('\n');

    if !cfg.exclude_dirs.is_empty() {
        out.push_str("::\n:: Exclude These Directories :\n::\n\t/XD\n");
        for d in &cfg.exclude_dirs {
            out.push_str(&format!("\t\t{}\n", quote_if_needed(d)));
        }
        out.push('\n');
    }

    if !cfg.exclude_files.is_empty() {
        out.push_str("::\n:: Exclude These Files :\n::\n\t/XF\n");
        for f in &cfg.exclude_files {
            out.push_str(&format!("\t\t{}\n", quote_if_needed(f)));
        }
        out.push('\n');
    }

    out.push_str("::\n:: Copy Options :\n::\n");
    if cfg.mirror {
        out.push_str("\t/MIR\n");
    } else {
        if cfg.empty_subdirs {
            out.push_str("\t/E\n");
        } else if cfg.subdirs {
            out.push_str("\t/S\n");
        }
        if cfg.purge {
            out.push_str("\t/PURGE\n");
        }
    }
    if let Some(lev) = cfg.max_level {
        out.push_str(&format!("\t/LEV:{lev}\n"));
    }
    if cfg.restartable {
        out.push_str("\t/Z\n");
    }
    if cfg.mov_files {
        out.push_str("\t/MOV\n");
    }
    if cfg.move_all {
        out.push_str("\t/MOVE\n");
    }
    if cfg.create_zero_byte {
        out.push_str("\t/CREATE\n");
    }
    if cfg.copy_symlinks {
        out.push_str("\t/SL\n");
    }
    out.push_str(&format!("\t/COPY:{}\n", cfg.copy_flags.to_flag_string()));
    out.push_str(&format!("\t/DCOPY:{}\n", cfg.dcopy_flags.to_flag_string()));
    if cfg.fat_times {
        out.push_str("\t/FFT\n");
    }
    if cfg.dst_adjust {
        out.push_str("\t/DST\n");
    }
    if cfg.exclude_junctions {
        out.push_str("\t/XJ\n");
    }
    if cfg.exclude_dir_junctions {
        out.push_str("\t/XJD\n");
    }
    if cfg.exclude_file_junctions {
        out.push_str("\t/XJF\n");
    }
    if let Some(mt) = cfg.mt_threads {
        out.push_str(&format!("\t/MT:{mt}\n"));
    }
    if let Some(ipg) = cfg.ipg_ms {
        out.push_str(&format!("\t/IPG:{ipg}\n"));
    }

    out.push_str("\n::\n:: File Selection Options :\n::\n");
    if cfg.exclude_changed {
        out.push_str("\t/XC\n");
    }
    if cfg.exclude_newer {
        out.push_str("\t/XN\n");
    }
    if cfg.exclude_older {
        out.push_str("\t/XO\n");
    }
    if cfg.exclude_lonely {
        out.push_str("\t/XL\n");
    }
    if cfg.exclude_extra {
        out.push_str("\t/XX\n");
    }
    if cfg.include_same {
        out.push_str("\t/IS\n");
    }
    if cfg.include_tweaked {
        out.push_str("\t/IT\n");
    }
    if let Some(min) = cfg.min_size {
        out.push_str(&format!("\t/MIN:{min}\n"));
    }
    if let Some(max) = cfg.max_size {
        out.push_str(&format!("\t/MAX:{max}\n"));
    }
    if let Some(ref ia) = cfg.include_attrs {
        out.push_str(&format!("\t/IA:{}\n", ia.to_flag_string()));
    }
    if let Some(ref xa) = cfg.exclude_attrs {
        out.push_str(&format!("\t/XA:{}\n", xa.to_flag_string()));
    }

    out.push_str("\n::\n:: Retry Options :\n::\n");
    out.push_str(&format!("\t/R:{}\n", cfg.retries));
    out.push_str(&format!("\t/W:{}\n", cfg.wait_secs));

    if cfg.mon_changes.is_some() || cfg.mot_minutes.is_some() {
        out.push_str("\n::\n:: Monitoring Options :\n::\n");
        if let Some(mon) = cfg.mon_changes {
            out.push_str(&format!("\t/MON:{mon}\n"));
        }
        if let Some(mot) = cfg.mot_minutes {
            out.push_str(&format!("\t/MOT:{mot}\n"));
        }
    }

    out.push_str("\n::\n:: Logging Options :\n::\n");
    if cfg.list_only {
        out.push_str("\t/L\n");
    }
    if cfg.verbose {
        out.push_str("\t/V\n");
    }
    if cfg.report_extra {
        out.push_str("\t/X\n");
    }
    if cfg.timestamps {
        out.push_str("\t/TS\n");
    }
    if cfg.full_path {
        out.push_str("\t/FP\n");
    }
    if cfg.bytes {
        out.push_str("\t/BYTES\n");
    }
    if cfg.no_size {
        out.push_str("\t/NS\n");
    }
    if cfg.no_class {
        out.push_str("\t/NC\n");
    }
    if cfg.no_file_list {
        out.push_str("\t/NFL\n");
    }
    if cfg.no_dir_list {
        out.push_str("\t/NDL\n");
    }
    if cfg.no_progress {
        out.push_str("\t/NP\n");
    }
    if cfg.no_job_header {
        out.push_str("\t/NJH\n");
    }
    if cfg.no_job_summary {
        out.push_str("\t/NJS\n");
    }
    if cfg.tee {
        out.push_str("\t/TEE\n");
    }
    if let Some(ref log) = cfg.log_target {
        let sw = match (log.unicode, log.append) {
            (false, false) => "/LOG",
            (false, true) => "/LOG+",
            (true, false) => "/UNILOG",
            (true, true) => "/UNILOG+",
        };
        out.push_str(&format!("\t{sw}:{}\n", quote_if_needed(&log.path.display().to_string())));
    }

    fs::write(path, out).map_err(|e| format!("Cannot save job file \"{}\": {e}", path.display()))
}

pub fn help_text() -> &'static str {
    r#"-------------------------------------------------------------------------------
   ROBUSTCOPY :: Robust File Copy for Linux (Rust Robocopy)
-------------------------------------------------------------------------------

  Usage :: robustcopy source destination [file [file]...] [options]

        source :: Source Directory (/path/to/src or ./src).
   destination :: Destination Dir  (/path/to/dst or ./dst).
          file :: File(s) to copy  (names/wildcards: default is "*").

  Both Robocopy /SWITCH syntax and Unix/Linux -short / --long flags are
  supported and can be mixed freely (use `--` to end option parsing).

  Common Unix/Linux aliases:
    -s / --subdirs (/S), -e / --empty-subdirs (/E), --lev / --max-depth N,
    -z / --restartable (/Z), --mir / --mirror (/MIR), --purge (/PURGE),
    -n / -l / --dry-run / --list-only (/L), -v / --verbose (/V),
    -x / --report-extra (/X), -j N / --threads N / --mt[=N] (/MT[:N]),
    -r N / --retries N (/R:N), -w N / --wait N (/W:N),
    --exclude / --xf, --exclude-dir / --xd, --include / --if,
    --log FILE, --log-append FILE, --tee, -h / --help, -V / --version.

::
:: Copy options :
::
                 /S :: copy Subdirectories, but not empty ones.
                 /E :: copy subdirectories, including Empty ones.
             /LEV:n :: only copy the top n LEVels of the source directory tree.

                 /Z :: copy files in restartable mode (resumes .part files).
            /CREATE :: CREATE directory tree and zero-length files only.
                /SL :: copy symbolic links versus the target.

       /COPY:flags  :: what to COPY for files (default is /COPY:DAT).
                       (flags : D=Data, A=Attributes/mode, T=Timestamps,
                        S=Security/mode, O=Owner, U=Auditing).
      /DCOPY:flags  :: what to COPY for directories (default is /DCOPY:DA).
                       (flags : D=Data, A=Attributes/mode, T=Timestamps).
           /COPYALL :: COPY ALL file info (equivalent to /COPY:DATSOU).
            /NOCOPY :: COPY NO file info (useful with /PURGE).
           /NODCOPY :: COPY NO directory info (overrides /DCOPY).
            /TIMFIX :: FIX file TIMes on all files, even skipped ones.
                 /J :: copy using unbuffered I/O (O_DIRECT when supported).
     /SPARSE:YES|NO :: copy sparse files (YES) or write zero-filled (NO).

             /PURGE :: delete dest files/dirs that no longer exist in source.
               /MIR :: MIRror a directory tree (equivalent to /E plus /PURGE).

               /MOV :: MOVe files (delete from source after copying).
              /MOVE :: MOVE files AND dirs (delete from source after copying).

               /FFT :: assume FAT File Times (2-second granularity).
               /DST :: compensate for one-hour DST time differences.

                /XJ :: eXclude Junction points / symbolic links (both).
               /XJD :: eXclude Junction points / symlinks for Directories.
               /XJF :: eXclude Junction points / symlinks for Files.

             /MT[:n]:: Do multi-threaded copies with n threads (default 8).
                       n must be at least 1 and not greater than 128.
                       This option is incompatible with /IPG.
             /IPG:n :: Inter-Packet Gap (ms), to free bandwidth on slow lines.
       /IOMAXSIZE:n :: requested max I/O size per read/write cycle (K/M/G).
          /IORATE:n :: requested I/O rate in bytes/sec (supports K/M/G).
       /THRESHOLD:n :: file size threshold for /IORATE & /IOMAXSIZE (K/M/G).

::
:: File Selection Options :
::
                /IF :: Include the following Files (names/wildcards).
      /XF file [...]:: eXclude Files matching given names/paths/wildcards.
      /XD dirs [...]:: eXclude Directories matching given names/paths.

                /XC :: eXclude Changed files.
                /XN :: eXclude Newer files.
                /XO :: eXclude Older files.
                /XL :: eXclude Lonely files and directories.
                /XX :: eXclude eXtra files and directories.
                /IS :: Include Same files.
                /IT :: Include Tweaked files.

             /MAX:n :: MAXimum file size - exclude files bigger than n bytes.
             /MIN:n :: MINimum file size - exclude files smaller than n bytes.
                       (optional K, M, G, T suffix, e.g. /MAX:10M).

          /MAXAGE:n :: MAXimum file AGE - exclude files older than n days/date.
          /MINAGE:n :: MINimum file AGE - exclude files newer than n days/date.
          /MAXLAD:n :: MAXimum Last Access Date - exclude unused since n.
          /MINLAD:n :: MINimum Last Access Date - exclude used since n.
                       (If n < 1900 then n = days, else n = YYYYMMDD date).

     /IA:[H][R][X]  :: Include only files with any of the given Attributes set.
     /XA:[H][R][X]  :: eXclude files with any of the given Attributes set.
                       (Linux mapping: H=dotfile, R=read-only, X=executable).

::
:: Retry Options :
::
               /R:n :: number of Retries on failed copies: default 1 million.
               /W:n :: Wait time between retries: default is 30 seconds.
      /RH:hhmm-hhmm :: Run Hours - times when new copies may be started.
                /PF :: check run hours on a Per File (not per pass) basis.

::
:: Monitoring Options :
::
             /MON:n :: MONitor source; run again when more than n changes seen.
             /MOT:m :: MOnitor source; run again in m minutes Time, if changed.

::
:: Logging Options :
::
                 /L :: List only - don't copy, timestamp or delete any files.
                 /X :: report all eXtra files, not just those selected.
                 /V :: produce Verbose output, showing skipped files.
                /TS :: include source file Time Stamps in the output.
                /FP :: include Full Pathname of files in the output.
             /BYTES :: Print sizes as bytes.

                /NS :: No Size - don't log file sizes.
                /NC :: No Class - don't log file classes.
               /NFL :: No File List - don't log file names.
               /NDL :: No Directory List - don't log directory names.
                /NP :: No Progress - don't display percentage copied.
               /ETA :: show Estimated Time of Arrival of copied files.

          /LOG:file :: output status to LOG file (overwrite existing log).
         /LOG+:file :: output status to LOG file (append to existing log).
       /UNILOG:file :: output status to LOG file as UTF-8 (overwrite).
      /UNILOG+:file :: output status to LOG file as UTF-8 (append).
               /TEE :: output to console window, as well as the log file.

               /NJH :: No Job Header.
               /NJS :: No Job Summary.

::
:: Job Options :
::
      /JOB:jobname  :: take parameters from the named JOB file (.rcj).
     /SAVE:jobname  :: SAVE parameters to the named job file (.rcj).
              /QUIT :: QUIT after processing command line (to view parameters).
              /NOSD :: NO Source Directory is specified.
              /NODD :: NO Destination Directory is specified.
           /SD:path :: Source Directory.
           /DD:path :: Destination Directory.

::
:: Exit Codes (bitmapped) :
::
       0 :: No files were copied. No failure was encountered.
       1 :: One or more files were copied successfully.
       2 :: Some Extra files or directories were detected.
       4 :: Some Mismatched files or directories were detected.
       8 :: Some files or directories could not be copied (retry limit exceeded).
      16 :: Serious error. Robocopy did not copy any files (usage/fatal error).
"#
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn disambiguates_linux_paths_and_switches() {
        let out = parse_args(&s(&[
            "/tmp/src/data",
            "/var/tmp/dst",
            "*.rs",
            "/mir",
            "/Mt:4",
            "/xd",
            "/tmp/src/data/target",
            "node_modules",
            "/xf",
            "/tmp/src/data/secret.key",
            "*.tmp",
            "/log+:/tmp/robocopy.log",
        ]))
        .unwrap();

        let ParseOutcome::Run(cfg) = out else {
            panic!("expected Run");
        };
        assert_eq!(cfg.source, Some(PathBuf::from("/tmp/src/data")));
        assert_eq!(cfg.destination, Some(PathBuf::from("/var/tmp/dst")));
        assert_eq!(cfg.include_files, vec!["*.rs"]);
        assert!(cfg.mirror && cfg.empty_subdirs && cfg.purge);
        assert_eq!(cfg.mt_threads, Some(4));
        assert_eq!(
            cfg.exclude_dirs,
            vec!["/tmp/src/data/target", "node_modules"]
        );
        assert_eq!(
            cfg.exclude_files,
            vec!["/tmp/src/data/secret.key", "*.tmp"]
        );
        assert_eq!(
            cfg.log_target,
            Some(LogTarget {
                path: PathBuf::from("/tmp/robocopy.log"),
                append: true,
                unicode: false,
            })
        );
    }

    #[test]
    fn rejects_unknown_switch_and_mt_ipg_conflict() {
        let err = parse_args(&s(&["/tmp/a", "/tmp/b", "/MIRR"])).unwrap_err();
        assert!(err.contains("/MIRR"));

        let err2 = parse_args(&s(&["/tmp/a", "/tmp/b", "/MT:4", "/IPG:10"])).unwrap_err();
        assert!(err2.contains("/MT") && err2.contains("/IPG"));
    }

    #[test]
    fn handles_top_level_linux_paths_not_matching_switches() {
        assert!(!is_known_switch("/tmp"));
        assert!(!is_known_switch("/home/angelo/Work"));
        assert!(is_known_switch("/mir"));
        assert!(is_known_switch("/MT:16"));
        assert!(is_known_switch("/log+:/tmp/a.log"));
    }

    #[test]
    fn parses_byte_sizes_and_ages() {
        assert_eq!(parse_byte_size("1024").unwrap(), 1024);
        assert_eq!(parse_byte_size("2K").unwrap(), 2048);
        assert_eq!(parse_byte_size("5m").unwrap(), 5 * 1024 * 1024);
        assert_eq!(parse_byte_size("1G").unwrap(), 1024 * 1024 * 1024);
        assert_eq!(parse_age_limit("7").unwrap(), AgeLimit::Days(7));
        assert!(matches!(
            parse_age_limit("20260115").unwrap(),
            AgeLimit::DateEpochSecs(_)
        ));
    }

    #[test]
    fn save_and_reload_job_file() {
        let dir = tempfile::tempdir().unwrap();
        let job_base = dir.path().join("backup");
        let out = parse_args(&s(&[
            "/tmp/src with space",
            "/tmp/dst",
            "*.txt",
            "/E",
            "/XF",
            "*.log",
            "/R:2",
            "/W:1",
            &format!("/SAVE:{}", job_base.display()),
            "/QUIT",
        ]))
        .unwrap();
        assert!(matches!(out, ParseOutcome::Quit(_)));

        let rcj = dir.path().join("backup.rcj");
        assert!(rcj.exists());

        let loaded = parse_args(&s(&[&format!("/JOB:{}", job_base.display())])).unwrap();
        let ParseOutcome::Run(cfg) = loaded else {
            panic!("expected Run");
        };
        assert_eq!(cfg.source, Some(PathBuf::from("/tmp/src with space")));
        assert_eq!(cfg.destination, Some(PathBuf::from("/tmp/dst")));
        assert_eq!(cfg.include_files, vec!["*.txt"]);
        assert_eq!(cfg.exclude_files, vec!["*.log"]);
        assert!(cfg.empty_subdirs);
        assert_eq!(cfg.retries, 2);
        assert_eq!(cfg.wait_secs, 1);
    }

    #[test]
    fn parses_unix_and_hybrid_flags() {
        let out = parse_args(&s(&[
            "/tmp/src",
            "/tmp/dst",
            "--mirror",
            "--dry-run",
            "-v",
            "-r",
            "3",
            "-w",
            "2",
            "--threads",
            "6",
            "--exclude-dir",
            "target",
            "node_modules",
            "--exclude",
            "*.tmp",
            "--log-append",
            "/tmp/hybrid.log",
            "/TEE",
        ]))
        .unwrap();

        let ParseOutcome::Run(cfg) = out else {
            panic!("expected Run");
        };
        assert!(cfg.mirror && cfg.empty_subdirs && cfg.purge);
        assert!(cfg.list_only && cfg.verbose && cfg.tee);
        assert_eq!(cfg.retries, 3);
        assert_eq!(cfg.wait_secs, 2);
        assert_eq!(cfg.mt_threads, Some(6));
        assert_eq!(cfg.exclude_dirs, vec!["target", "node_modules"]);
        assert_eq!(cfg.exclude_files, vec!["*.tmp"]);
        assert_eq!(
            cfg.log_target,
            Some(LogTarget {
                path: PathBuf::from("/tmp/hybrid.log"),
                append: true,
                unicode: false,
            })
        );
    }

    #[test]
    fn supports_bundled_short_flags_end_of_options_and_rejects_unknown_unix_flags() {
        let out = parse_args(&s(&["-ezv", "-j", "4", "--", "-src", "/tmp/dst"])).unwrap();
        let ParseOutcome::Run(cfg) = out else {
            panic!("expected Run");
        };
        assert!(cfg.empty_subdirs && cfg.restartable && cfg.verbose);
        assert_eq!(cfg.mt_threads, Some(4));
        assert_eq!(cfg.source, Some(PathBuf::from("-src")));
        assert_eq!(cfg.destination, Some(PathBuf::from("/tmp/dst")));

        let err = parse_args(&s(&["/tmp/a", "/tmp/b", "--nonexistent"])).unwrap_err();
        assert!(err.contains("--nonexistent"));

        let err_short = parse_args(&s(&["/tmp/a", "/tmp/b", "-q"])).unwrap_err();
        assert!(err_short.contains("-q"));
    }

    #[test]
    fn parses_v02_io_sparse_timfix_nodcopy_eta_and_run_hours() {
        let out = parse_args(&s(&[
            "/tmp/src",
            "/tmp/dst",
            "/DCOPY:DAT",
            "/NODCOPY",
            "/TIMFIX",
            "/J",
            "/SPARSE:YES",
            "/ETA",
            "/IOMAXSIZE:128K",
            "/IORATE:10M",
            "/THRESHOLD:1M",
            "/RH:2200-0600",
            "/PF",
        ]))
        .unwrap();

        let ParseOutcome::Run(cfg) = out else {
            panic!("expected Run");
        };
        assert_eq!(cfg.dcopy_flags, DirCopyFlags::none());
        assert!(cfg.timfix && cfg.unbuffered && cfg.eta && cfg.per_file);
        assert_eq!(cfg.sparse, Some(true));
        assert_eq!(cfg.io_max_size, Some(128 * 1024));
        assert_eq!(cfg.io_rate, Some(10 * 1024 * 1024));
        assert_eq!(cfg.io_threshold, Some(1024 * 1024));
        assert_eq!(cfg.run_hours, Some((22 * 60, 6 * 60)));

        // Unix aliases + contraprova for invalid /RH and /SPARSE
        let out2 = parse_args(&s(&[
            "/tmp/src",
            "/tmp/dst",
            "--no-dcopy",
            "--timfix",
            "--unbuffered",
            "--sparse",
            "no",
            "--eta",
            "--io-max-size",
            "64K",
            "--io-rate",
            "2M",
            "--io-threshold",
            "512K",
            "--run-hours",
            "0830-1745",
            "--per-file",
        ]))
        .unwrap();
        let ParseOutcome::Run(cfg2) = out2 else {
            panic!("expected Run");
        };
        assert_eq!(cfg2.sparse, Some(false));
        assert_eq!(cfg2.run_hours, Some((8 * 60 + 30, 17 * 60 + 45)));

        assert!(parse_args(&s(&["/tmp/a", "/tmp/b", "/RH:2500-0600"])).is_err());
        assert!(parse_args(&s(&["/tmp/a", "/tmp/b", "/RH:1200-1200"])).is_err());
        assert!(parse_args(&s(&["/tmp/a", "/tmp/b", "/SPARSE:MAYBE"])).is_err());
    }
}

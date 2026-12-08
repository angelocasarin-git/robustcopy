use crate::config::Config;
use crate::filter::system_time_to_epoch_nanos;
use std::cmp::Ordering;
use std::fs::Metadata;
use std::os::unix::fs::PermissionsExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileClass {
    NewFile,
    Newer,
    Older,
    Changed,
    Same,
    Tweaked,
    ExtraFile,
    ExtraDir,
    Mismatch,
}

impl FileClass {
    pub fn label(self) -> &'static str {
        match self {
            FileClass::NewFile => "New File",
            FileClass::Newer => "Newer",
            FileClass::Older => "Older",
            FileClass::Changed => "Changed",
            FileClass::Same => "same",
            FileClass::Tweaked => "Tweaked",
            FileClass::ExtraFile => "*EXTRA File",
            FileClass::ExtraDir => "*EXTRA Dir",
            FileClass::Mismatch => "Mismatch",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDecision {
    Copy,
    Skip,
    Mismatch,
}

pub fn compare_timestamps(
    src_secs: i64,
    src_nanos: i64,
    dst_secs: i64,
    dst_nanos: i64,
    fat_times: bool,
    dst_adjust: bool,
) -> Ordering {
    let diff_ns: i128 = ((src_secs as i128 - dst_secs as i128) * 1_000_000_000)
        + (src_nanos as i128 - dst_nanos as i128);
    let tolerance_ns: i128 = if fat_times { 2_000_000_000 } else { 0 };

    if diff_ns.abs() <= tolerance_ns {
        return Ordering::Equal;
    }

    if dst_adjust {
        const ONE_HOUR_NS: i128 = 3_600_000_000_000;
        if (diff_ns.abs() - ONE_HOUR_NS).abs() <= tolerance_ns {
            return Ordering::Equal;
        }
    }

    if diff_ns > 0 {
        Ordering::Greater
    } else {
        Ordering::Less
    }
}

pub fn classify_file(
    cfg: &Config,
    src_meta: &Metadata,
    dst_meta: Option<&Metadata>,
) -> (FileClass, FileDecision) {
    let Some(dst) = dst_meta else {
        let decision = if cfg.exclude_lonely {
            FileDecision::Skip
        } else {
            FileDecision::Copy
        };
        return (FileClass::NewFile, decision);
    };

    if dst.is_dir() {
        return (FileClass::Mismatch, FileDecision::Mismatch);
    }

    let (src_s, src_ns) = src_meta
        .modified()
        .map(system_time_to_epoch_nanos)
        .unwrap_or((0, 0));
    let (dst_s, dst_ns) = dst
        .modified()
        .map(system_time_to_epoch_nanos)
        .unwrap_or((0, 0));

    let time_ord = compare_timestamps(src_s, src_ns, dst_s, dst_ns, cfg.fat_times, cfg.dst_adjust);
    let src_size = src_meta.len();
    let dst_size = dst.len();

    match time_ord {
        Ordering::Greater => {
            let decision = if cfg.exclude_newer {
                FileDecision::Skip
            } else {
                FileDecision::Copy
            };
            (FileClass::Newer, decision)
        }
        Ordering::Less => {
            let decision = if cfg.exclude_older {
                FileDecision::Skip
            } else {
                FileDecision::Copy
            };
            (FileClass::Older, decision)
        }
        Ordering::Equal => {
            if src_size != dst_size {
                let decision = if cfg.exclude_changed {
                    FileDecision::Skip
                } else {
                    FileDecision::Copy
                };
                (FileClass::Changed, decision)
            } else {
                let mode_differs = cfg.copy_flags.checks_mode()
                    && (src_meta.permissions().mode() & 0o7777)
                        != (dst.permissions().mode() & 0o7777);
                if mode_differs {
                    let decision = if cfg.include_tweaked || cfg.include_same {
                        FileDecision::Copy
                    } else {
                        FileDecision::Skip
                    };
                    (FileClass::Tweaked, decision)
                } else {
                    let decision = if cfg.include_same {
                        FileDecision::Copy
                    } else {
                        FileDecision::Skip
                    };
                    (FileClass::Same, decision)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn timestamp_comparison_with_fft_and_dst() {
        assert_eq!(
            compare_timestamps(1000, 0, 1000, 0, false, false),
            Ordering::Equal
        );
        assert_eq!(
            compare_timestamps(1002, 0, 1000, 0, true, false),
            Ordering::Equal
        );
        assert_eq!(
            compare_timestamps(1003, 0, 1000, 0, true, false),
            Ordering::Greater
        );
        assert_eq!(
            compare_timestamps(4600, 0, 1000, 0, false, true),
            Ordering::Equal
        );
        assert_eq!(
            compare_timestamps(4602, 0, 1000, 0, true, true),
            Ordering::Equal
        );
    }

    #[test]
    fn tweaked_vs_same_classification() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.txt");
        let dst = dir.path().join("dst.txt");
        std::fs::write(&src, b"abc").unwrap();
        std::fs::write(&dst, b"abc").unwrap();

        // Force identical mtime using filetimes via Metadata? Actually set dst mtime = src mtime via libc::utimensat.
        let src_meta = std::fs::metadata(&src).unwrap();
        let (s, ns) = system_time_to_epoch_nanos(src_meta.modified().unwrap());
        set_mtime(&dst, s, ns);

        let mut perms = std::fs::metadata(&src).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&src, perms).unwrap();
        let mut perms_d = std::fs::metadata(&dst).unwrap().permissions();
        perms_d.set_mode(0o644);
        std::fs::set_permissions(&dst, perms_d).unwrap();

        let src_meta = std::fs::metadata(&src).unwrap();
        let dst_meta = std::fs::metadata(&dst).unwrap();

        let mut cfg = Config::default();
        let (cls, dec) = classify_file(&cfg, &src_meta, Some(&dst_meta));
        assert_eq!(cls, FileClass::Tweaked);
        assert_eq!(dec, FileDecision::Skip);

        cfg.include_tweaked = true;
        let (cls2, dec2) = classify_file(&cfg, &src_meta, Some(&dst_meta));
        assert_eq!(cls2, FileClass::Tweaked);
        assert_eq!(dec2, FileDecision::Copy);
    }

    fn set_mtime(path: &std::path::Path, secs: i64, nanos: i64) {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let cpath = CString::new(path.as_os_str().as_bytes()).unwrap();
        let times = [
            libc::timespec {
                tv_sec: secs,
                tv_nsec: nanos,
            },
            libc::timespec {
                tv_sec: secs,
                tv_nsec: nanos,
            },
        ];
        unsafe {
            libc::utimensat(libc::AT_FDCWD, cpath.as_ptr(), times.as_ptr(), 0);
        }
    }
}

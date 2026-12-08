use crate::config::{Config, CopyFlags, DirCopyFlags};
use crate::filter::system_time_to_epoch_nanos;
use std::ffi::CString;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

pub const PART_SUFFIX: &str = ".roborustcopy.part";
pub const META_SUFFIX: &str = ".roborustcopy.part.meta";

pub fn is_restart_temp_name(name: &str) -> bool {
    name.ends_with(PART_SUFFIX) || name.ends_with(META_SUFFIX)
}

pub fn part_paths_for(dst: &Path) -> (PathBuf, PathBuf) {
    let file_name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let parent = dst.parent().unwrap_or_else(|| Path::new("."));
    let part = parent.join(format!(".{file_name}{PART_SUFFIX}"));
    let meta = parent.join(format!(".{file_name}{META_SUFFIX}"));
    (part, meta)
}

pub fn copy_file_with_options(
    src: &Path,
    dst: &Path,
    src_meta: &Metadata,
    cfg: &Config,
    interrupted: &AtomicBool,
) -> io::Result<()> {
    if cfg.create_zero_byte {
        File::create(dst)?;
        apply_file_metadata(dst, src_meta, cfg.copy_flags, false)?;
        return Ok(());
    }

    if cfg.copy_symlinks && fs::symlink_metadata(src)?.file_type().is_symlink() {
        let target = fs::read_link(src)?;
        if let Ok(existing) = fs::symlink_metadata(dst)
            && (existing.file_type().is_symlink() || existing.is_file())
        {
            fs::remove_file(dst)?;
        }
        symlink(&target, dst)?;
        apply_file_metadata(dst, src_meta, cfg.copy_flags, true)?;
        return Ok(());
    }

    if !cfg.copy_flags.data {
        if !dst.exists() {
            File::create(dst)?;
        }
        apply_file_metadata(dst, src_meta, cfg.copy_flags, false)?;
        return Ok(());
    }

    if cfg.restartable {
        copy_restartable(src, dst, src_meta, cfg.ipg_ms, interrupted)?;
    } else {
        copy_streaming(src, dst, cfg.ipg_ms, interrupted)?;
    }

    apply_file_metadata(dst, src_meta, cfg.copy_flags, false)?;
    Ok(())
}

fn copy_streaming(
    src: &Path,
    dst: &Path,
    ipg_ms: Option<u64>,
    interrupted: &AtomicBool,
) -> io::Result<()> {
    let mut reader = File::open(src)?;
    let mut writer = File::create(dst)?;
    let mut buf = vec![0u8; 64 * 1024];

    loop {
        if interrupted.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Interrupted by user"));
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        if let Some(ms) = ipg_ms
            && ms > 0
        {
            thread::sleep(Duration::from_millis(ms));
        }
    }
    writer.flush()?;
    Ok(())
}

fn copy_restartable(
    src: &Path,
    dst: &Path,
    src_meta: &Metadata,
    ipg_ms: Option<u64>,
    interrupted: &AtomicBool,
) -> io::Result<()> {
    let (part_path, meta_path) = part_paths_for(dst);
    let src_size = src_meta.len();
    let (src_s, src_ns) = src_meta
        .modified()
        .map(system_time_to_epoch_nanos)
        .unwrap_or((0, 0));
    let expected_sig = format!("{src_size} {src_s} {src_ns}");

    let mut resume_offset = 0u64;
    if part_path.exists()
        && meta_path.exists()
        && let Ok(sig) = fs::read_to_string(&meta_path)
        && sig.trim() == expected_sig
        && let Ok(part_meta) = fs::metadata(&part_path)
        && part_meta.len() <= src_size
    {
        resume_offset = part_meta.len();
    }

    let mut reader = File::open(src)?;
    let mut writer = if resume_offset > 0 {
        let mut f = OpenOptions::new().write(true).open(&part_path)?;
        reader.seek(SeekFrom::Start(resume_offset))?;
        f.seek(SeekFrom::Start(resume_offset))?;
        f
    } else {
        fs::write(&meta_path, format!("{expected_sig}\n"))?;
        File::create(&part_path)?
    };

    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if interrupted.load(Ordering::Relaxed) {
            let _ = writer.flush();
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Interrupted by user"));
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        if let Some(ms) = ipg_ms
            && ms > 0
        {
            thread::sleep(Duration::from_millis(ms));
        }
    }

    writer.flush()?;
    drop(writer);

    fs::rename(&part_path, dst)?;
    let _ = fs::remove_file(&meta_path);
    Ok(())
}

pub fn apply_file_metadata(
    dst: &Path,
    src_meta: &Metadata,
    flags: CopyFlags,
    is_symlink: bool,
) -> io::Result<()> {
    if !is_symlink && (flags.attributes || flags.security) {
        let mode = src_meta.permissions().mode() & 0o7777;
        let perms = fs::Permissions::from_mode(mode);
        fs::set_permissions(dst, perms)?;
    }

    if flags.owner {
        apply_owner(dst, src_meta.uid(), src_meta.gid(), is_symlink)?;
    }

    if flags.timestamps {
        apply_timestamps(dst, src_meta, is_symlink)?;
    }

    Ok(())
}

pub fn apply_dir_metadata(dst_dir: &Path, src_meta: &Metadata, flags: DirCopyFlags) -> io::Result<()> {
    if flags.attributes {
        let mode = src_meta.permissions().mode() & 0o7777;
        let perms = fs::Permissions::from_mode(mode);
        fs::set_permissions(dst_dir, perms)?;
    }
    if flags.timestamps {
        apply_timestamps(dst_dir, src_meta, false)?;
    }
    Ok(())
}

pub fn apply_timestamps(path: &Path, src_meta: &Metadata, is_symlink: bool) -> io::Result<()> {
    let (a_s, a_ns) = src_meta
        .accessed()
        .map(system_time_to_epoch_nanos)
        .unwrap_or((0, 0));
    let (m_s, m_ns) = src_meta
        .modified()
        .map(system_time_to_epoch_nanos)
        .unwrap_or((0, 0));

    let cpath = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL byte in path"))?;
    let times = [
        libc::timespec {
            tv_sec: a_s as libc::time_t,
            tv_nsec: a_ns as libc::c_long,
        },
        libc::timespec {
            tv_sec: m_s as libc::time_t,
            tv_nsec: m_ns as libc::c_long,
        },
    ];
    let flags = if is_symlink { libc::AT_SYMLINK_NOFOLLOW } else { 0 };
    let rc = unsafe { libc::utimensat(libc::AT_FDCWD, cpath.as_ptr(), times.as_ptr(), flags) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn apply_owner(path: &Path, uid: u32, gid: u32, is_symlink: bool) -> io::Result<()> {
    let cpath = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL byte in path"))?;
    let rc = unsafe {
        if is_symlink {
            libc::lchown(cpath.as_ptr(), uid, gid)
        } else {
            libc::chown(cpath.as_ptr(), uid, gid)
        }
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn remove_extra_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

pub fn remove_extra_dir_all(path: &Path) -> io::Result<()> {
    fs::remove_dir_all(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restartable_copy_resumes_from_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("big.bin");
        let dst = dir.path().join("big_out.bin");

        let data: Vec<u8> = (0..200_000).map(|i| (i % 251) as u8).collect();
        fs::write(&src, &data).unwrap();
        let src_meta = fs::metadata(&src).unwrap();
        let (s, ns) = system_time_to_epoch_nanos(src_meta.modified().unwrap());

        let (part, meta) = part_paths_for(&dst);
        fs::write(&part, &data[..75_000]).unwrap();
        fs::write(&meta, format!("{} {} {}\n", data.len(), s, ns)).unwrap();

        let cfg = Config {
            restartable: true,
            ..Default::default()
        };
        let interrupted = AtomicBool::new(false);
        copy_file_with_options(&src, &dst, &src_meta, &cfg, &interrupted).unwrap();

        assert!(!part.exists());
        assert!(!meta.exists());
        assert_eq!(fs::read(&dst).unwrap(), data);
    }
}

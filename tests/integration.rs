use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_robustcopy")
}

fn run_robo(args: &[&str]) -> (i32, Output) {
    let out = Command::new(bin_path())
        .args(args)
        .output()
        .expect("failed to execute robustcopy");
    let code = out.status.code().expect("process terminated by signal");
    (code, out)
}

fn set_times_epoch(path: &Path, secs: i64, nanos: i64) {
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
    let rc = unsafe { libc::utimensat(libc::AT_FDCWD, cpath.as_ptr(), times.as_ptr(), 0) };
    assert_eq!(rc, 0, "utimensat failed for {}", path.display());
}

fn write_with_mtime(path: &Path, content: &[u8], secs: i64) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(path, content).unwrap();
    set_times_epoch(path, secs, 0);
}

#[test]
fn help_and_version_exit_zero() {
    let (code, out) = run_robo(&["/?"]);
    assert_eq!(code, 0);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("ROBUSTCOPY"));
    assert!(stdout.contains("/MIR"));

    let (vcode, vout) = run_robo(&["--version"]);
    assert_eq!(vcode, 0);
    assert!(String::from_utf8_lossy(&vout.stdout).contains("robustcopy"));
}

#[test]
fn invalid_switch_and_missing_source_return_16() {
    let tmp = TempDir::new().unwrap();
    let dst = tmp.path().join("dst");

    let (code, out) = run_robo(&[tmp.path().to_str().unwrap(), dst.to_str().unwrap(), "/MIRR"]);
    assert_eq!(code, 16);
    assert!(String::from_utf8_lossy(&out.stderr).contains("/MIRR"));

    let missing = tmp.path().join("does_not_exist");
    let (code2, _) = run_robo(&[missing.to_str().unwrap(), dst.to_str().unwrap()]);
    assert_eq!(code2, 16);
}

#[test]
fn s_vs_e_vs_lev_depth_behavior() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst_s = tmp.path().join("dst_s");
    let dst_e = tmp.path().join("dst_e");
    let dst_lev1 = tmp.path().join("dst_lev1");
    let dst_lev2 = tmp.path().join("dst_lev2");

    fs::create_dir_all(src.join("empty_dir")).unwrap();
    fs::create_dir_all(src.join("sub/deep")).unwrap();
    fs::write(src.join("root.txt"), b"root").unwrap();
    fs::write(src.join("sub/mid.txt"), b"mid").unwrap();
    fs::write(src.join("sub/deep/leaf.txt"), b"leaf").unwrap();

    // /S skips empty_dir
    let (c_s, _) = run_robo(&[src.to_str().unwrap(), dst_s.to_str().unwrap(), "/S"]);
    assert_eq!(c_s, 1);
    assert!(dst_s.join("root.txt").exists());
    assert!(dst_s.join("sub/deep/leaf.txt").exists());
    assert!(!dst_s.join("empty_dir").exists());

    // /E includes empty_dir
    let (c_e, _) = run_robo(&[src.to_str().unwrap(), dst_e.to_str().unwrap(), "/E"]);
    assert_eq!(c_e, 1);
    assert!(dst_e.join("empty_dir").is_dir());
    assert!(dst_e.join("sub/deep/leaf.txt").exists());

    // /E /LEV:1 copies only root files
    let (c_l1, _) = run_robo(&[
        src.to_str().unwrap(),
        dst_lev1.to_str().unwrap(),
        "/E",
        "/LEV:1",
    ]);
    assert_eq!(c_l1, 1);
    assert!(dst_lev1.join("root.txt").exists());
    assert!(!dst_lev1.join("sub").exists());

    // /E /LEV:2 copies root + level 2 (sub/mid.txt), not sub/deep
    let (c_l2, _) = run_robo(&[
        src.to_str().unwrap(),
        dst_lev2.to_str().unwrap(),
        "/E",
        "/LEV:2",
    ]);
    assert_eq!(c_l2, 1);
    assert!(dst_lev2.join("sub/mid.txt").exists());
    assert!(!dst_lev2.join("sub/deep").exists());
}

#[test]
fn mir_purge_and_list_only_contraprova() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");

    write_with_mtime(&src.join("keep.txt"), b"keep", 1_700_000_000);
    write_with_mtime(&dst.join("keep.txt"), b"keep", 1_700_000_000);
    write_with_mtime(&dst.join("extra.txt"), b"stale", 1_700_000_000);
    fs::create_dir_all(dst.join("extra_dir")).unwrap();
    fs::write(dst.join("extra_dir/nested.txt"), b"nested").unwrap();

    // Contraprova: /MIR /L must report extras (code 2) but NOT delete anything!
    let (code_l, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "/MIR", "/L"]);
    assert_eq!(code_l, 2);
    assert!(dst.join("extra.txt").exists());
    assert!(dst.join("extra_dir/nested.txt").exists());

    // Real /MIR deletes extra files and dirs, returns code 2 (extras detected)
    let (code_mir, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "/MIR"]);
    assert_eq!(code_mir, 2);
    assert!(!dst.join("extra.txt").exists());
    assert!(!dst.join("extra_dir").exists());
    assert!(dst.join("keep.txt").exists());

    // Second /MIR run: nothing copied, no extras -> exit code 0!
    let (code_clean, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "/MIR"]);
    assert_eq!(code_clean, 0);
}

#[test]
fn xf_xd_with_globs_and_linux_absolute_paths() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");

    fs::create_dir_all(src.join("keep_dir")).unwrap();
    fs::create_dir_all(src.join("target")).unwrap();
    fs::create_dir_all(src.join("abs_skip")).unwrap();
    fs::write(src.join("main.rs"), b"fn main(){}").unwrap();
    fs::write(src.join("junk.tmp"), b"tmp").unwrap();
    fs::write(src.join("secret.key"), b"key").unwrap();
    fs::write(src.join("keep_dir/ok.txt"), b"ok").unwrap();
    fs::write(src.join("target/bin"), b"bin").unwrap();
    fs::write(src.join("abs_skip/x.txt"), b"x").unwrap();

    // Pre-create excluded dir in dst to ensure /MIR does not purge /XD dirs
    fs::create_dir_all(dst.join("target")).unwrap();
    fs::write(dst.join("target/preserved"), b"preserve").unwrap();

    let abs_skip_dir = src.join("abs_skip");
    let abs_secret_file = src.join("secret.key");

    let (code, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "/MIR",
        "/XF",
        "*.tmp",
        abs_secret_file.to_str().unwrap(),
        "/XD",
        "target",
        abs_skip_dir.to_str().unwrap(),
    ]);
    assert_eq!(code, 1);
    assert!(dst.join("main.rs").exists());
    assert!(dst.join("keep_dir/ok.txt").exists());
    assert!(!dst.join("junk.tmp").exists());
    assert!(!dst.join("secret.key").exists());
    assert!(!dst.join("abs_skip").exists());
    assert!(dst.join("target/preserved").exists());
    assert!(!dst.join("target/bin").exists());
}

#[test]
fn selection_switches_xo_xn_xc_xl_xx_is_it_fft_dst() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");

    // /XO excludes older source
    write_with_mtime(&src.join("a.txt"), b"old_src", 1_700_000_000);
    write_with_mtime(&dst.join("a.txt"), b"new_dst", 1_700_000_500);
    let (c1, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "/XO"]);
    assert_eq!(c1, 0);
    assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"new_dst");

    // /XN excludes newer source
    write_with_mtime(&src.join("a.txt"), b"newer_src", 1_700_001_000);
    let (c2, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "/XN"]);
    assert_eq!(c2, 0);
    assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"new_dst");

    // /XC excludes changed (same time, different size)
    write_with_mtime(&src.join("c.txt"), b"12345", 1_700_000_000);
    write_with_mtime(&dst.join("c.txt"), b"1", 1_700_000_000);
    let (c3, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "c.txt", "/XC"]);
    assert_eq!(c3, 0);
    assert_eq!(fs::read(dst.join("c.txt")).unwrap(), b"1");

    // /XL excludes lonely files (missing in dst)
    write_with_mtime(&src.join("lonely.txt"), b"alone", 1_700_000_000);
    let (c4, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "lonely.txt",
        "/XL",
    ]);
    assert_eq!(c4, 0);
    assert!(!dst.join("lonely.txt").exists());

    // /XX ignores extras so exit code omits bit 2
    write_with_mtime(&dst.join("extra_only.txt"), b"ex", 1_700_000_000);
    let (c5, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "lonely.txt",
        "/XL",
        "/XX",
    ]);
    assert_eq!(c5, 0);

    // /FFT treats <=2s difference as Same, /DST treats 3600s difference as Same
    write_with_mtime(&src.join("fat.txt"), b"same", 1_700_000_002);
    write_with_mtime(&dst.join("fat.txt"), b"same", 1_700_000_000);
    let (c6, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "fat.txt",
        "/FFT",
        "/XX",
    ]);
    assert_eq!(c6, 0);

    write_with_mtime(&src.join("dst.txt"), b"same", 1_700_003_600);
    write_with_mtime(&dst.join("dst.txt"), b"same", 1_700_000_000);
    let (c7, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "dst.txt",
        "/DST",
        "/XX",
    ]);
    assert_eq!(c7, 0);

    // /IS forces copy of Same file, /IT copies Tweaked mode
    let (c8, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "fat.txt",
        "/FFT",
        "/IS",
        "/XX",
    ]);
    assert_eq!(c8, 1);

    let mut perms = fs::metadata(src.join("fat.txt")).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(src.join("fat.txt"), perms).unwrap();
    let (c9, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "fat.txt",
        "/IT",
        "/XX",
    ]);
    assert_eq!(c9, 1);
    assert_eq!(
        fs::metadata(dst.join("fat.txt")).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[test]
fn size_age_and_attribute_filters() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");
    fs::create_dir_all(&src).unwrap();

    fs::write(src.join("tiny.txt"), b"1").unwrap();
    fs::write(src.join("medium.txt"), vec![b'a'; 2048]).unwrap();
    fs::write(src.join("huge.txt"), vec![b'b'; 20_000]).unwrap();
    fs::write(src.join(".hidden.txt"), vec![b'c'; 2048]).unwrap();

    // Very old file (2020-01-01)
    write_with_mtime(&src.join("ancient.txt"), &vec![b'd'; 2048], 1_577_836_800);

    let (code, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "/MIN:1K",
        "/MAX:10K",
        "/MAXAGE:30",
        "/XA:H",
    ]);
    assert_eq!(code, 1);
    assert!(!dst.join("tiny.txt").exists());
    assert!(dst.join("medium.txt").exists());
    assert!(!dst.join("huge.txt").exists());
    assert!(!dst.join(".hidden.txt").exists());
    assert!(!dst.join("ancient.txt").exists());
}

#[test]
fn mov_and_move_preserve_source_on_list_only_and_delete_on_real_run() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("a.txt"), b"aaa").unwrap();
    fs::write(src.join("sub/b.txt"), b"bbb").unwrap();

    // Contraprova: /MOVE /L keeps source intact
    let (c_l, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "/E",
        "/MOVE",
        "/L",
    ]);
    assert_eq!(c_l, 1);
    assert!(src.join("a.txt").exists());
    assert!(src.join("sub/b.txt").exists());

    // /MOV deletes files only, keeps subdirs
    let (c_mov, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "/E", "/MOV"]);
    assert_eq!(c_mov, 1);
    assert!(!src.join("a.txt").exists());
    assert!(!src.join("sub/b.txt").exists());
    assert!(src.join("sub").is_dir());
    assert_eq!(fs::read(dst.join("sub/b.txt")).unwrap(), b"bbb");

    // Re-populate and test /MOVE (removes emptied source dirs); previously moved files in dst are extras -> exit code 3 (1|2)
    fs::write(src.join("sub/c.txt"), b"ccc").unwrap();
    let (c_move, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "/E", "/MOVE"]);
    assert_eq!(c_move, 3);
    assert!(!src.join("sub").exists());
    assert_eq!(fs::read(dst.join("sub/c.txt")).unwrap(), b"ccc");
}

#[test]
fn multithreaded_copy_across_many_files() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");
    fs::create_dir_all(&src).unwrap();

    for i in 0..36 {
        let sub = src.join(format!("dir_{}", i % 6));
        fs::create_dir_all(&sub).unwrap();
        let payload = vec![(i as u8).wrapping_mul(17); 4096 + i * 101];
        fs::write(sub.join(format!("file_{i}.bin")), payload).unwrap();
    }

    let (code, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "/E", "/MT:4"]);
    assert_eq!(code, 1);

    for i in 0..36 {
        let p_src = src.join(format!("dir_{}/file_{i}.bin", i % 6));
        let p_dst = dst.join(format!("dir_{}/file_{i}.bin", i % 6));
        assert_eq!(fs::read(p_src).unwrap(), fs::read(p_dst).unwrap());
    }
}

#[test]
fn restartable_z_resumes_and_cleans_part_files() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dst).unwrap();

    let payload: Vec<u8> = (0..180_000).map(|i| (i % 253) as u8).collect();
    let src_file = src.join("archive.bin");
    write_with_mtime(&src_file, &payload, 1_700_000_123);

    // Pre-seed partial file and metadata
    let part = dst.join(".archive.bin.robustcopy.part");
    let meta = dst.join(".archive.bin.robustcopy.part.meta");
    fs::write(&part, &payload[..60_000]).unwrap();
    fs::write(&meta, format!("{} 1700000123 0\n", payload.len())).unwrap();

    let (code, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "/Z"]);
    assert_eq!(code, 1);
    assert!(!part.exists());
    assert!(!meta.exists());
    assert_eq!(fs::read(dst.join("archive.bin")).unwrap(), payload);
}

#[test]
fn symlinks_sl_vs_dereference_and_cycle_detection() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst_sl = tmp.path().join("dst_sl");
    let dst_deref = tmp.path().join("dst_deref");
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("real.txt"), b"target-data").unwrap();
    symlink("real.txt", src.join("link.txt")).unwrap();
    // Directory symlink cycle pointing back to src
    symlink(&src, src.join("sub/loop_back")).unwrap();

    // /SL preserves symlinks
    let (c_sl, _) = run_robo(&[src.to_str().unwrap(), dst_sl.to_str().unwrap(), "/E", "/SL"]);
    assert_eq!(c_sl, 1);
    let link_meta = fs::symlink_metadata(dst_sl.join("link.txt")).unwrap();
    assert!(link_meta.file_type().is_symlink());
    assert_eq!(
        fs::read_link(dst_sl.join("link.txt")).unwrap(),
        Path::new("real.txt")
    );

    // Default dereference copies content and safely breaks symlink cycle
    let (c_def, out_def) = run_robo(&[src.to_str().unwrap(), dst_deref.to_str().unwrap(), "/E"]);
    assert_eq!(c_def, 1);
    assert!(!fs::symlink_metadata(dst_deref.join("link.txt"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read(dst_deref.join("link.txt")).unwrap(), b"target-data");
    assert!(String::from_utf8_lossy(&out_def.stderr).contains("cycle"));
}

#[test]
fn dcopy_dat_preserves_directory_mtime() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");
    fs::create_dir_all(src.join("sub")).unwrap();
    write_with_mtime(&src.join("sub/file.txt"), b"hello", 1_700_000_000);
    set_times_epoch(&src.join("sub"), 1_650_000_000, 0);

    let (code, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "/E",
        "/DCOPY:DAT",
    ]);
    assert_eq!(code, 1);
    let dst_sub_mtime = fs::metadata(dst.join("sub"))
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert_eq!(dst_sub_mtime, 1_650_000_000);
}

#[test]
fn retry_failure_and_mismatch_exit_codes() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(dst.join("conflict")).unwrap();

    // File vs Dir mismatch (bit 4)
    fs::write(src.join("conflict"), b"file_vs_dir").unwrap();
    let (code_mm, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "conflict",
        "/XX",
    ]);
    assert_eq!(code_mm, 4);
    assert!(dst.join("conflict").is_dir());

    // Unreadable file fails after /R:2 /W:0 -> bit 8
    let locked = src.join("locked.txt");
    fs::write(&locked, b"secret").unwrap();
    let mut perms = fs::metadata(&locked).unwrap().permissions();
    perms.set_mode(0o000);
    fs::set_permissions(&locked, perms).unwrap();

    let (code_fail, out_fail) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "locked.txt",
        "/R:2",
        "/W:0",
        "/XX",
    ]);

    // Restore permissions before asserting so TempDir cleans up cleanly.
    let mut restore = fs::metadata(&locked).unwrap().permissions();
    restore.set_mode(0o644);
    fs::set_permissions(&locked, restore).unwrap();

    assert_eq!(code_fail, 8);
    let stdout = String::from_utf8_lossy(&out_fail.stdout);
    assert!(stdout.contains("Retrying (1/2)"));
    assert!(stdout.contains("Retrying (2/2)"));
}

#[test]
fn logging_switches_and_job_files() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");
    let log_file = tmp.path().join("run.log");
    let job_file = tmp.path().join("daily.rcj");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("doc.txt"), b"12345").unwrap();

    // /SAVE + /QUIT creates job file without copying
    let (c_q, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "/E",
        "/R:1",
        "/W:0",
        &format!("/SAVE:{}", job_file.display()),
        "/QUIT",
    ]);
    assert_eq!(c_q, 0);
    assert!(job_file.exists());
    assert!(!dst.exists());

    // Run via /JOB with /LOG /TEE /TS /FP /BYTES
    let (c_j, out_j) = run_robo(&[
        &format!("/JOB:{}", job_file.display()),
        &format!("/LOG:{}", log_file.display()),
        "/TEE",
        "/TS",
        "/FP",
        "/BYTES",
    ]);
    assert_eq!(c_j, 1);
    assert!(dst.join("doc.txt").exists());
    let log_txt = fs::read_to_string(&log_file).unwrap();
    assert!(log_txt.contains("ROBUSTCOPY"));
    assert!(log_txt.contains("New File"));
    assert!(log_txt.contains(&src.join("doc.txt").display().to_string()));
    assert_eq!(log_txt, String::from_utf8_lossy(&out_j.stdout));

    // /LOG+ appends with /NJH /NJS /NFL /NDL
    let (c_app, out_app) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "/E",
        &format!("/LOG+:{}", log_file.display()),
        "/NJH",
        "/NJS",
        "/NFL",
        "/NDL",
    ]);
    assert_eq!(c_app, 0);
    assert!(String::from_utf8_lossy(&out_app.stdout).is_empty());
    let appended = fs::read_to_string(&log_file).unwrap();
    assert!(appended.len() >= log_txt.len());
}

#[test]
fn hybrid_unix_flags_and_invalid_unix_flag_contraprova() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");
    write_with_mtime(&src.join("keep.txt"), b"hello", 1_700_000_100);
    write_with_mtime(&src.join("skip.tmp"), b"temp", 1_700_000_100);
    write_with_mtime(&dst.join("extra.txt"), b"old", 1_700_000_100);

    // Dry-run with hybrid Unix + Robocopy flags
    let (c_dry, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "--mirror",
        "-n",
        "--exclude",
        "*.tmp",
        "-j",
        "2",
    ]);
    assert_eq!(c_dry, 3);
    assert!(!dst.join("keep.txt").exists());
    assert!(dst.join("extra.txt").exists());

    // Real run
    let (c_real, _) = run_robo(&[
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "--mirror",
        "--exclude",
        "*.tmp",
        "-r",
        "1",
        "-w",
        "0",
    ]);
    assert_eq!(c_real, 3);
    assert_eq!(fs::read(dst.join("keep.txt")).unwrap(), b"hello");
    assert!(!dst.join("skip.tmp").exists());
    assert!(!dst.join("extra.txt").exists());

    // Contraprova: unknown Unix flag must fail with exit code 16
    let (c_bad, out_bad) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "--bogus"]);
    assert_eq!(c_bad, 16);
    assert!(String::from_utf8_lossy(&out_bad.stderr).contains("--bogus"));
}

#[test]
fn timfix_nodcopy_sparse_and_io_controls() {
    use std::os::unix::fs::MetadataExt;

    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let dst = tmp.path().join("dst");

    // 1. /TIMFIX updates timestamp on same-size file without overwriting existing bytes
    write_with_mtime(&src.join("data.bin"), b"ABCDEF", 1_700_005_000);
    write_with_mtime(&dst.join("data.bin"), b"ZZZZZZ", 1_700_000_000);

    let (c_tf, _) = run_robo(&[src.to_str().unwrap(), dst.to_str().unwrap(), "/TIMFIX"]);
    assert_eq!(c_tf, 1);
    assert_eq!(fs::read(dst.join("data.bin")).unwrap(), b"ZZZZZZ");
    let src_mt = fs::metadata(src.join("data.bin")).unwrap().modified().unwrap();
    let dst_mt = fs::metadata(dst.join("data.bin")).unwrap().modified().unwrap();
    assert_eq!(src_mt, dst_mt);

    // 2. /SPARSE:YES creates a genuine sparse file with fewer allocated blocks than logical size
    let sparse_src = tmp.path().join("sparse_src");
    let sparse_dst = tmp.path().join("sparse_dst");
    let mut sparse_payload = vec![0u8; 4 * 1024 * 1024];
    sparse_payload[0] = 0xAA;
    sparse_payload[4 * 1024 * 1024 - 1] = 0xBB;
    write_with_mtime(&sparse_src.join("disk.img"), &sparse_payload, 1_700_000_100);

    let (c_sp, _) = run_robo(&[
        sparse_src.to_str().unwrap(),
        sparse_dst.to_str().unwrap(),
        "/SPARSE:YES",
        "/NODCOPY",
        "/IOMAXSIZE:64K",
        "/IORATE:100M",
        "/THRESHOLD:1M",
        "/ETA",
    ]);
    assert_eq!(c_sp, 1);
    let out_meta = fs::metadata(sparse_dst.join("disk.img")).unwrap();
    assert_eq!(out_meta.len(), 4 * 1024 * 1024);
    assert!(out_meta.blocks() * 512 < out_meta.len());
    assert_eq!(fs::read(sparse_dst.join("disk.img")).unwrap(), sparse_payload);

    // 3. /J (O_DIRECT with clean fallback on tmpfs/unsupported FS)
    let j_dst = tmp.path().join("j_dst");
    let (c_j, _) = run_robo(&[
        sparse_src.to_str().unwrap(),
        j_dst.to_str().unwrap(),
        "/J",
    ]);
    assert_eq!(c_j, 1);
    assert_eq!(fs::read(j_dst.join("disk.img")).unwrap(), sparse_payload);
}

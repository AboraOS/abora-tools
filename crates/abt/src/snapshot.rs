//! Config snapshots: a .tar.gz of the config directory, and putting one back.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use walkdir::WalkDir;

/// Never part of a snapshot: ANIX's Git history and its own state live in the
/// config dir, and rolling those back would lose the record of what happened.
const SNAPSHOT_EXCLUDE: [&str; 3] = [".git", ".anix", "result"];

/// True for a path (relative to the config dir) that snapshots leave alone.
fn excluded(relative: &Path) -> bool {
    match relative.components().next() {
        Some(first) => SNAPSHOT_EXCLUDE
            .iter()
            .any(|name| first.as_os_str() == *name),
        None => false,
    }
}

/// Everything under `config` except the excluded top-level names, without
/// following symlinks.
fn walk(config: &Path) -> impl Iterator<Item = walkdir::DirEntry> + '_ {
    WalkDir::new(config)
        .min_depth(1)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(move |entry| {
            let relative = entry.path().strip_prefix(config).unwrap_or(entry.path());
            !excluded(relative)
        })
        .filter_map(|entry| entry.ok())
}

/// Tar the config directory into `destination` (root-only). Returns the number of files.
pub fn snapshot(config: &Path, destination: &Path) -> io::Result<usize> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(destination)?;
    let mut archive = tar::Builder::new(GzEncoder::new(file, Compression::default()));
    // Store symlinks as symlinks, never what they point to.
    archive.follow_symlinks(false);

    let mut count = 0;
    for entry in walk(config) {
        let relative = entry.path().strip_prefix(config).unwrap_or(entry.path());
        archive.append_path_with_name(entry.path(), relative)?;
        if entry.path().is_file() {
            count += 1;
        }
    }
    archive.into_inner()?.finish()?;
    Ok(count)
}

/// The paths stored in a snapshot, relative to the config dir.
fn snapshot_paths(source: &Path) -> io::Result<HashSet<PathBuf>> {
    let mut archive = tar::Archive::new(GzDecoder::new(File::open(source)?));
    let mut paths = HashSet::new();
    for entry in archive.entries()? {
        let path = entry?.path()?.into_owned();
        // "./a/b/" and "a/b" are the same path.
        let clean: PathBuf = path
            .components()
            .filter(|part| !matches!(part, std::path::Component::CurDir))
            .collect();
        paths.insert(clean);
    }
    Ok(paths)
}

/// Make the config directory match the snapshot: same files and contents, nothing extra.
pub fn restore(config: &Path, source: &Path) -> io::Result<()> {
    let kept = snapshot_paths(source)?;

    // 1. Remove what the snapshot doesn't have. Deepest paths first, so a
    //    directory is emptied before it's checked.
    let mut existing: Vec<PathBuf> = walk(config).map(|entry| entry.into_path()).collect();
    existing.sort();
    for path in existing.iter().rev() {
        let relative = path.strip_prefix(config).unwrap_or(path);
        if kept.contains(relative) {
            continue;
        }
        let meta = fs::symlink_metadata(path)?;
        if meta.is_dir() {
            if fs::read_dir(path)?.next().is_none() {
                fs::remove_dir(path)?;
            }
        } else {
            fs::remove_file(path)?;
        }
    }

    // 2. Remove symlinks the snapshot is about to replace. One symlink loop in a
    //    config (seen on a 4.2 test install) once made the whole restore fail.
    for relative in &kept {
        let target = config.join(relative);
        if fs::symlink_metadata(&target)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false)
        {
            fs::remove_file(&target)?;
        }
    }

    // 3. Put the snapshot's files back. unpack_in refuses paths that would land
    //    outside the config dir.
    let mut archive = tar::Archive::new(GzDecoder::new(File::open(source)?));
    archive.set_preserve_permissions(true);
    archive.set_overwrite(true);
    for entry in archive.entries()? {
        entry?.unpack_in(config)?;
    }
    Ok(())
}

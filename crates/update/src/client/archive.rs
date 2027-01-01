use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

pub type Route<'a> = dyn Fn(&Path) -> Option<PathBuf> + 'a;

fn safe(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part, Component::Normal(_)))
}

fn stays_inside(link: &Path, target: &Path) -> bool {
    let mut depth = link.components().count().saturating_sub(1) as isize;
    for part in target.components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

fn refuse(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn unpack_tar_zst(file: &Path, route: &Route) -> io::Result<usize> {
    let decoder = zstd::stream::Decoder::new(asterune_platform::fs::File::open(file)?)?;
    unpack_tar(decoder, route)
}

pub fn unpack_tar(reader: impl Read, route: &Route) -> io::Result<usize> {
    let mut archive = tar::Archive::new(reader);
    archive.set_preserve_permissions(true);
    archive.set_overwrite(true);
    let mut written = 0;
    let mut links: Vec<PathBuf> = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        if !safe(&path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} leaves the archive", path.display()),
            ));
        }
        let Some(destination) = route(&path) else {
            continue;
        };
        if links.iter().any(|link| destination.starts_with(link)) {
            return Err(refuse(format!("{} is inside a link", path.display())));
        }
        if let Some(parent) = destination.parent() {
            asterune_platform::fs::create_dir_all(parent)?;
        }
        match entry.header().entry_type() {
            tar::EntryType::Directory => asterune_platform::fs::create_dir_all(&destination)?,
            tar::EntryType::Symlink => {
                let target = entry.link_name()?.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "a link with no target")
                })?;
                if !stays_inside(&path, &target) {
                    return Err(refuse(format!(
                        "{} links out of the archive",
                        path.display()
                    )));
                }
                let _ = asterune_platform::fs::remove_file(&destination);
                crate::files::write_link(&destination, &target.to_string_lossy())?;
                links.push(destination);
            }
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                entry.unpack(&destination)?;
                written += 1;
            }
            _ => {}
        }
    }
    Ok(written)
}

pub fn unpack_zip(file: &Path, route: &Route) -> io::Result<usize> {
    let mut archive =
        zip::ZipArchive::new(asterune_platform::fs::File::open(file)?).map_err(io::Error::other)?;
    let mut written = 0;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(io::Error::other)?;
        let Some(path) = entry.enclosed_name() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} leaves the archive",
                    String::from_utf8_lossy(entry.name_raw())
                ),
            ));
        };
        let Some(destination) = route(&path) else {
            continue;
        };
        if entry.is_dir() {
            asterune_platform::fs::create_dir_all(&destination)?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            asterune_platform::fs::create_dir_all(parent)?;
        }
        let mut out = asterune_platform::fs::File::create(&destination)?;
        io::copy(&mut entry, &mut out)?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            asterune_platform::fs::set_permissions(
                &destination,
                asterune_platform::fs::Permissions::from_mode(mode & 0o777),
            )?;
        }
        written += 1;
    }
    Ok(written)
}

pub fn unpack(file: &Path, route: &Route) -> io::Result<usize> {
    if file.extension().is_some_and(|extension| extension == "zip") {
        unpack_zip(file, route)
    } else {
        unpack_tar_zst(file, route)
    }
}

pub fn under<'a>(
    matches: impl Fn(&str) -> bool + 'a,
    into: &'a Path,
) -> impl Fn(&Path) -> Option<PathBuf> + 'a {
    move |path: &Path| {
        let parts: Vec<_> = path.components().collect();
        let at = parts
            .iter()
            .position(|part| part.as_os_str().to_str().is_some_and(&matches))?;
        let rest: PathBuf = parts[at + 1..].iter().collect();
        (!rest.as_os_str().is_empty()).then(|| into.join(rest))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn tar_of(build: impl FnOnce(&mut tar::Builder<Vec<u8>>)) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        build(&mut builder);
        builder.into_inner().unwrap()
    }

    fn link(builder: &mut tar::Builder<Vec<u8>>, path: &str, target: &str) {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        builder.append_link(&mut header, path, target).unwrap();
    }

    fn file(builder: &mut tar::Builder<Vec<u8>>, path: &str) {
        let mut header = tar::Header::new_gnu();
        header.set_size(2);
        header.set_mode(0o644);
        builder.append_data(&mut header, path, &b"hi"[..]).unwrap();
    }

    #[test]
    fn install_rejects_external_links_and_symlink_writes() {
        let root = asterune_platform::fs::temp_dir().join(format!(
            "asterune-archive-{}",
            asterune_platform::process_id()
        ));
        let _ = asterune_platform::fs::remove_dir_all(&root);
        let into = |path: &Path| Some(root.join(path));
        let framework = tar_of(|b| {
            file(b, "App.app/Frameworks/X.framework/Versions/A/X");
            link(b, "App.app/Frameworks/X.framework/Versions/Current", "A");
            link(b, "App.app/Frameworks/X.framework/X", "Versions/Current/X");
        });
        assert_eq!(unpack_tar(&framework[..], &into).unwrap(), 1);
        let out = tar_of(|b| link(b, "App.app/up", "../../escape"));
        assert!(unpack_tar(&out[..], &into).is_err());
        let through = tar_of(|b| {
            link(b, "App.app/dir", "Frameworks");
            file(b, "App.app/dir/planted");
        });
        assert!(unpack_tar(&through[..], &into).is_err());
        assert!(!root.join("App.app/Frameworks/planted").exists());
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }
}

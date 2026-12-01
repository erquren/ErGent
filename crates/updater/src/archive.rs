use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Write},
    path::Path,
};

const LIMIT: u64 = 1 << 30;

fn safe_part(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
    !part.is_empty()
        && !part.ends_with('.')
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !matches!(
            stem.strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT")),
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
        )
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.@-".contains(&b))
}

pub(super) fn unpack(
    archive: &Path,
    directory: &Path,
    root: &str,
) -> Result<BTreeMap<String, String>> {
    let input = fs::File::open(archive)?;
    let mut files = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut total = 0;
    let mut copy = |name: &str, expected: u64, stream: &mut dyn Read| -> Result<()> {
        let (prefix, name) = name.split_once('/').context("missing release root")?;
        ensure!(
            prefix == root && name.split('/').all(safe_part),
            "invalid archive path"
        );
        ensure!(
            seen.insert(name.to_ascii_lowercase()) && seen.len() <= 16384,
            "duplicate or excessive release entries"
        );
        ensure!(expected <= LIMIT - total, "release too large");
        total += expected;
        let dest = directory.join(name);
        fs::create_dir_all(dest.parent().context("missing parent")?)?;
        let mut output = fs::File::create_new(&dest)?;
        let mut digest = Sha256::new();
        let mut buf = [0; 32768];
        let mut size = 0;
        loop {
            let n = stream.read(&mut buf)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            ensure!(size <= expected, "invalid entry size");
            output.write_all(&buf[..n])?;
            digest.update(&buf[..n]);
        }
        ensure!(expected == size, "truncated release entry");
        if name != "manifest.json" {
            files.insert(name.to_owned(), format!("{:x}", digest.finalize()));
        }
        #[cfg(unix)]
        if matches!(name, "ergent-server" | "ergent-client" | "start-server.sh") {
            use std::os::unix::fs::PermissionsExt;
            output.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    };
    if archive.extension().is_some_and(|s| s == "zip") {
        let mut zip = zip::ZipArchive::new(input)?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            ensure!(!entry.is_symlink(), "archive contains symlink");
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_owned();
            copy(&name, entry.size(), &mut entry)?;
        }
    } else {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(input));
        for entry in tar.entries()? {
            let mut entry = entry?;
            let kind = entry.header().entry_type();
            if kind.is_dir() {
                continue;
            }
            ensure!(kind.is_file(), "archive contains special file");
            let name = String::from_utf8(entry.path_bytes().into_owned())?;
            copy(&name, entry.size(), &mut entry)?;
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    #[test]
    fn zip_and_tar_hash_the_same_release_contents() {
        let root = tempfile::tempdir().unwrap();
        let contents = b"verified web UI";
        let name = "release/web/index.html";
        let zip = root.path().join("test.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&zip).unwrap());
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(contents).unwrap();
        writer.finish().unwrap();

        let tar = root.path().join("test.tar.gz");
        let gzip =
            flate2::write::GzEncoder::new(fs::File::create(&tar).unwrap(), Default::default());
        let mut builder = tar::Builder::new(gzip);
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, name, &contents[..])
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();

        for path in [zip, tar] {
            let dir = tempfile::tempdir().unwrap();
            let files = unpack(&path, dir.path(), "release").unwrap();
            assert_eq!(
                files["web/index.html"],
                format!("{:x}", Sha256::digest(contents))
            );
            assert_eq!(
                fs::read(dir.path().join("web/index.html")).unwrap(),
                contents
            );
        }
    }

    #[test]
    fn rejects_traversal_and_case_collisions_before_installing() {
        for bad in [
            "release/../outside",
            "another/file",
            "release/NUL",
            "release/WEB/INDEX.html",
        ] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("test.zip");
            let mut z = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            for name in ["release/web/index.html", bad] {
                z.start_file(name, SimpleFileOptions::default()).unwrap();
                z.write_all(b"fixture").unwrap();
            }
            z.finish().unwrap();
            let dir = tempfile::tempdir_in(root.path()).unwrap();
            assert!(unpack(&path, dir.path(), "release").is_err());
            assert!(!root.path().join("outside").exists());
        }
    }
}

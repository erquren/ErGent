use anyhow::{ensure, Context, Result};
use ergent_protocol::{decode_chat_attachments, ChatFile};
use serde_json::{json, Value};
use std::env;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

// Persist these paths across app-server restarts so a resumed native thread can
// still open an attachment from an earlier turn. Keep them out of project Git trees.
fn storage_root() -> Result<PathBuf> {
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")));
    let path = base
        .filter(|p| p.is_absolute())
        .context("无法确定设备用户的数据目录")?;
    Ok(path.join("ErGent").join("chat-attachments"))
}

fn directory(path: &Path) -> Result<()> {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    #[cfg(not(unix))]
    builder.recursive(false);
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            ensure!(
                fs::symlink_metadata(path)?.file_type().is_dir(),
                "附件目录无效"
            );
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

fn stage(
    root: &Path,
    chat_id: &str,
    files: &[ChatFile],
    contents: &[Vec<u8>],
) -> Result<Vec<PathBuf>> {
    let chat = root.join(Uuid::parse_str(chat_id).context("无效会话 ID")?.to_string());
    let parent = root.parent().context("附件目录无效")?;
    if let Some(base) = parent.parent() {
        fs::create_dir_all(base)?;
    }
    directory(parent)?;
    directory(root)?;
    directory(&chat)?;

    // One active worker per chat. Count only regular files under our turn
    // directories, without following symlinks created by other local programs.
    let mut total = contents.iter().map(|b| b.len() as u64).sum::<u64>();
    for entry in fs::read_dir(&chat)? {
        let dir = entry?;
        if dir.file_type()?.is_dir() {
            for entry in fs::read_dir(dir.path())? {
                let file = entry?;
                if file.file_type()?.is_file() {
                    total = total.saturating_add(file.metadata()?.len());
                }
            }
        }
    }
    ensure!(
        total <= 512 * 1024 * 1024,
        "此会话的设备附件已达 512 MiB 上限"
    );
    let upload = chat.join(Uuid::new_v4().to_string());
    directory(&upload)?;
    let result: Result<Vec<_>> = files
        .iter()
        .zip(contents)
        .enumerate()
        .map(|(i, (file, bytes))| {
            // Use a generated basename and retain only a conventional extension. The
            // display name travels separately in JSON. Duplicate names, ADS, shell
            // metacharacters and platform device names never become path components.
            let mut name = format!("file-{:02}", i + 1);
            if let Some(ext) = Path::new(&file.name)
                .extension()
                .and_then(|s| s.to_str())
                .filter(|ext| {
                    !ext.is_empty()
                        && ext.len() <= 16
                        && ext.bytes().all(|c| c.is_ascii_alphanumeric())
                })
            {
                name.push('.');
                name.push_str(ext);
            }
            let path = upload.join(name);
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut output = opts.open(&path)?;
            output.write_all(bytes)?;
            Ok(path)
        })
        .collect();
    if result.is_err() {
        // Remove only this worker's newly created upload.
        let _ = fs::remove_dir_all(upload);
    }
    result
}

pub(super) async fn input(
    chat_id: &str,
    text: String,
    images: Vec<String>,
    files: Vec<ChatFile>,
) -> Result<Vec<Value>> {
    let chat_id = chat_id.to_owned();
    tokio::task::spawn_blocking(move || {
        let (_, contents) = decode_chat_attachments(&text, &images, &files).map_err(anyhow::Error::msg)?;
        let mut parts = super::turn_input(text, images);
        if !files.is_empty() {
            let paths = stage(&storage_root()?, &chat_id, &files, &contents)?;
            let attachments: Vec<_> = files.iter().zip(paths).map(|(f,path)| json!({"name":f.name,"path":path})).collect();
            parts.push(json!({"type":"text","text":format!("Uploaded files on this device (use their local paths to read them):\n{}",serde_json::to_string(&attachments)?)}));
        }
        Ok(parts)
    }).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_files_have_stable_paths_independent_of_the_display_name() {
        let root = env::temp_dir()
            .join(Uuid::new_v4().to_string())
            .join("attachments");
        let chat_id = Uuid::new_v4().to_string();
        let file = ChatFile {
            name: "CON:design.pdf".into(),
            mime: "application/pdf".into(),
            data: String::new(),
        };
        let bytes = vec![b"%PDF-1.4\n\xff\x00".to_vec()];
        let first = stage(&root, &chat_id, std::slice::from_ref(&file), &bytes).unwrap();
        let second = stage(&root, &chat_id, &[file], &bytes).unwrap();
        assert_ne!(first, second);
        assert!(first[0].starts_with(root.join(&chat_id)));
        assert_eq!(first[0].file_name().unwrap(), "file-01.pdf");
        assert_eq!(fs::read(&first[0]).unwrap(), bytes[0]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&first[0]).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }
}

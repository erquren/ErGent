use base64::{engine::general_purpose::STANDARD, Engine};

const MAX_IMAGES: usize = 4;
const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 16 * 1024;
type DecodedImage = (&'static str, Vec<u8>);
type DecodedAttachments = (Vec<DecodedImage>, Vec<Vec<u8>>);
const MAX_ATTACHMENTS: usize = 8;
const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;

/// Both sides of the device link accept the same inline image formats.
/// Links and filesystem paths supplied by a browser are never resolved here.
pub fn decode_chat_input(text: &str, images: &[String]) -> Result<Vec<DecodedImage>, &'static str> {
    decode_images(text, images, false)
}

fn decode_images(
    text: &str,
    images: &[String],
    has_files: bool,
) -> Result<Vec<DecodedImage>, &'static str> {
    if text.len() > MAX_TEXT_BYTES {
        return Err("消息文字超过 16 KiB");
    }
    if images.len() > MAX_IMAGES {
        return Err("每条消息最多可发送 4 张图片");
    }
    if text.trim().is_empty() && images.is_empty() && !has_files {
        return Err("请输入消息或选择图片");
    }
    let mut remaining = MAX_IMAGE_BYTES;
    let mut result = Vec::with_capacity(images.len());
    for image in images {
        let (prefix, data) = image.split_once(',').ok_or("图片数据无效")?;
        let mime = match prefix {
            "data:image/png;base64" => "image/png",
            "data:image/jpeg;base64" => "image/jpeg",
            "data:image/webp;base64" => "image/webp",
            _ => return Err("请选择 PNG、JPEG 或 WebP 图片"),
        };
        if data.len() > remaining.div_ceil(3) * 4 {
            return Err("图片总大小超过 4 MiB");
        }
        let bytes = STANDARD.decode(data).map_err(|_| "图片数据无效")?;
        remaining = remaining
            .checked_sub(bytes.len())
            .ok_or("图片总大小超过 4 MiB")?;
        let matches = match mime {
            "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "image/jpeg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
            _ => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        };
        if !matches {
            return Err("图片内容与格式不匹配");
        }
        result.push((mime, bytes));
    }
    Ok(result)
}

/// Non-image attachments keep their original bytes. Never treat a supplied
/// filename as a path, or dereference a URL supplied as attachment data.
pub fn decode_chat_attachments(
    text: &str,
    images: &[String],
    files: &[crate::ChatFile],
) -> Result<DecodedAttachments, &'static str> {
    if images.len() + files.len() > MAX_ATTACHMENTS {
        return Err("每条消息最多可添加 8 个附件");
    }
    let images = decode_images(text, images, !files.is_empty())?;
    let mut remaining =
        MAX_ATTACHMENT_BYTES - images.iter().map(|(_, bytes)| bytes.len()).sum::<usize>();
    let mut decoded = Vec::with_capacity(files.len());
    for file in files {
        if file.name.trim().is_empty()
            || file.name.len() > 255
            || matches!(file.name.as_str(), "." | "..")
            || file.name.contains(['/', '\\'])
            || file.name.chars().any(char::is_control)
        {
            return Err("文件名无效");
        }
        if file.mime.len() > 127
            || !file.mime.contains('/')
            || !file.mime.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err("文件类型无效");
        }
        if file.data.len() > remaining.div_ceil(3) * 4 {
            return Err("附件总大小超过 20 MiB");
        }
        let bytes = STANDARD.decode(&file.data).map_err(|_| "附件编码无效")?;
        remaining = remaining
            .checked_sub(bytes.len())
            .ok_or("附件总大小超过 20 MiB")?;
        decoded.push(bytes);
    }
    Ok((images, decoded))
}

pub fn validate_chat_input(text: &str, images: &[String]) -> Result<(), &'static str> {
    decode_chat_input(text, images).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_turn_wire_shape_remains_compatible() {
        let original = serde_json::json!({"type":"Turn","payload":{
            "cwd":"/work","thread_id":"original","text":"hello","images":[]
        }});
        let turn: crate::ChatCommand = serde_json::from_value(original.clone()).unwrap();
        assert!(
            matches!(&turn, crate::ChatCommand::Turn{settings:None, files, ..} if files.is_empty())
        );
        assert_eq!(serde_json::to_value(turn).unwrap(), original);
    }

    #[test]
    fn older_chat_settings_and_model_catalogs_remain_usable() {
        let old = serde_json::json!({"model":"sample","permissionMode":"onRequest"});
        let settings: crate::ChatSettings = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(settings).unwrap(), old);

        let model: crate::ChatModel =
            serde_json::from_value(serde_json::json!({"id":"sample","label":"Sample"})).unwrap();
        assert!(model.supported_reasoning_efforts.is_empty());
        assert!(!model.supports_fast);
    }

    #[test]
    fn binary_file_only_and_mixed_inputs_preserve_bytes() {
        let mut file = crate::ChatFile {
            name: "设计说明.pdf".into(),
            mime: "application/pdf".into(),
            data: STANDARD.encode(b"%PDF-1.7\n\0\xff"),
        };
        let (_, files) = decode_chat_attachments("", &[], std::slice::from_ref(&file)).unwrap();
        assert_eq!(files[0], b"%PDF-1.7\n\0\xff");
        assert!(decode_chat_attachments(
            "compare",
            &["data:image/png;base64,iVBORw0KGgo=".into()],
            std::slice::from_ref(&file)
        )
        .is_ok());
        file.name = "../outside.pdf".into();
        assert!(decode_chat_attachments("", &[], &[file]).is_err());
    }

    #[test]
    fn image_only_and_plain_text_are_valid() {
        let images = vec!["data:image/png;base64,iVBORw0KGgo=".to_owned()];
        assert_eq!(decode_chat_input("", &images).unwrap()[0].0, "image/png");
        assert!(validate_chat_input("描述这张图", &[]).is_ok());
        assert!(validate_chat_input(" ", &[]).is_err());
        assert!(validate_chat_input("x", &vec![images[0].clone(); 5]).is_err());
    }

    #[test]
    fn rejects_mismatched_types_external_urls_and_oversize_data() {
        for image in [
            "https://example.com/a",
            "data:image/webp;base64,iVBORw0KGgo=",
            "data:image/png;base64,%%",
        ] {
            assert!(validate_chat_input("", &[image.to_owned()]).is_err());
        }
        let png = |n| {
            let mut bytes = vec![0; n];
            bytes[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
            format!("data:image/png;base64,{}", STANDARD.encode(bytes))
        };
        assert!(validate_chat_input("", &[png(MAX_IMAGE_BYTES)]).is_ok());
        assert!(validate_chat_input("", &[png(MAX_IMAGE_BYTES - 8), png(9)]).is_err());
    }
}

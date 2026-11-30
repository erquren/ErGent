import { FileText, X } from "lucide-react";
import { t } from "./i18n";
import type { DraftFile, DraftImage } from "./chat-images";

export function ChatDraftAttachments({
  files,
  images,
  disabled,
  onRemoveFile,
  onRemoveImage,
}: {
  files: DraftFile[];
  images: DraftImage[];
  disabled?: boolean;
  onRemoveFile: (index: number) => void;
  onRemoveImage: (index: number) => void;
}) {
  return (
    <>
      {!!files.length && (
        <div className="chat-draft-files">
          {files.map((file, i) => (
            <div key={i}>
              <FileText size={15} aria-hidden="true" />
              <span>{file.name}</span>
              <button
                type="button"
                disabled={disabled}
                aria-label={t("移除文件 {name}", { name: file.name })}
                onClick={() => onRemoveFile(i)}
              >
                <X size={15} aria-hidden="true" />
              </button>
            </div>
          ))}
        </div>
      )}
      {!!images.length && (
        <div className="chat-attachments">
          {images.map((image, i) => (
            <div key={i}>
              <img src={image.url} alt={image.name} />
              <button
                type="button"
                disabled={disabled}
                aria-label={t("移除图片 {name}", { name: image.name })}
                onClick={() => onRemoveImage(i)}
              >
                <X size={14} aria-hidden="true" />
              </button>
            </div>
          ))}
        </div>
      )}
    </>
  );
}

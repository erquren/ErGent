import { t } from "./i18n";

export interface DraftImage {
  url: string;
  name: string;
  bytes: number;
}

export const imageLimit = 4;
export const totalImageBytes = 4 * 1024 * 1024;
const wireTypes = ["image/png", "image/jpeg", "image/webp"];
export const attachmentLimit = 8;
export const totalAttachmentBytes = 20 * 1024 * 1024;
export interface DraftFile {
  name: string;
  mime: string;
  bytes: number;
  data: string;
}
export function isChatImage(file: File) {
  return (
    wireTypes.includes(file.type) ||
    /^image\/hei[cf]$/i.test(file.type) ||
    /\.hei[cf]$/i.test(file.name)
  );
}
export async function prepareFile(file: File): Promise<DraftFile> {
  const url = await readDataUrl(file);
  return {
    name: file.name,
    mime: file.type || "application/octet-stream",
    bytes: file.size,
    data: url.slice(url.indexOf(",") + 1),
  };
}

export async function prepareAttachments(
  incoming: File[],
  images: DraftImage[],
  files: DraftFile[],
  advanced: boolean,
): Promise<{ images: DraftImage[]; files: DraftFile[] }> {
  const photos = incoming.filter(isChatImage);
  const documents = incoming.filter((file) => !isChatImage(file));
  if (documents.length && !advanced)
    throw new Error(t("请更新设备上的 Agent 以发送文件"));
  if (incoming.length + files.length + images.length > attachmentLimit)
    throw new Error(t("每条消息最多添加 8 个附件"));
  if (photos.length + images.length > imageLimit)
    throw new Error(t("每条消息最多添加 4 张图片"));
  const documentBytes =
    files.reduce((sum, f) => sum + f.bytes, 0) +
    documents.reduce((sum, f) => sum + f.size, 0);
  const imageBytes = images.reduce((sum, i) => sum + i.bytes, 0);
  if (
    documentBytes + imageBytes > totalAttachmentBytes ||
    (photos.length && documentBytes + imageBytes === totalAttachmentBytes)
  )
    throw new Error(t("附件总大小超过 20 MiB"));
  let remaining = Math.min(
    totalImageBytes - imageBytes,
    totalAttachmentBytes - documentBytes - imageBytes,
  );
  const nextImages: DraftImage[] = [];
  for (const [index, photo] of photos.entries()) {
    const image = await prepareImage(
      photo,
      Math.floor(remaining / (photos.length - index)),
    );
    remaining -= image.bytes;
    nextImages.push(image);
  }
  return {
    images: nextImages,
    files: await Promise.all(documents.map(prepareFile)),
  };
}

function readDataUrl(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(new Error(t("无法读取图片")));
    reader.readAsDataURL(file);
  });
}

export async function prepareImage(
  file: File,
  budget: number,
): Promise<DraftImage> {
  const heif =
    /^image\/hei[cf]$/i.test(file.type) || /\.hei[cf]$/i.test(file.name);
  if (!heif && !wireTypes.includes(file.type))
    throw new Error(t("请选择 PNG、JPEG 或 WebP 图片"));
  if (!file.size || file.size > 32 * 1024 * 1024)
    throw new Error(t("请选择小于 32 MB 的图片"));
  if (!heif && file.size <= budget)
    return { name: file.name, bytes: file.size, url: await readDataUrl(file) };

  // Fit large phone photos within the device transport's attachment budget.
  const url = URL.createObjectURL(file);
  try {
    const image = new Image();
    image.src = url;
    try {
      await image.decode();
    } catch {
      throw new Error(
        t(
          heif
            ? "当前浏览器无法读取 HEIC 图片，请转换为 JPEG 后添加"
            : "无法读取图片",
        ),
      );
    }
    const canvas = document.createElement("canvas");
    let scale = Math.min(1, 2048 / Math.max(image.width, image.height));
    for (let attempt = 0; attempt < 4; attempt++, scale *= 0.7) {
      canvas.width = Math.max(1, Math.round(image.width * scale));
      canvas.height = Math.max(1, Math.round(image.height * scale));
      const context = canvas.getContext("2d");
      if (!context) break;
      context.fillStyle = "white";
      context.fillRect(0, 0, canvas.width, canvas.height);
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
      const blob = await new Promise<Blob | null>((resolve) =>
        canvas.toBlob(resolve, "image/jpeg", 0.85),
      );
      if (blob && blob.size <= budget)
        return {
          name: file.name,
          bytes: blob.size,
          url: await readDataUrl(blob),
        };
    }
    throw new Error(t("图片过大，请缩小图片后再试"));
  } finally {
    URL.revokeObjectURL(url);
  }
}

import { useCliData } from "./chat-cli";
import { t } from "./i18n";

export default function SharedChat({ token }: { token: string }) {
  const result = useCliData<{ title: string; messages: [string, string][] }>(
    "/shared-chats/" + token,
  );
  return (
    <main className="shared-chat">
      <header>
        <small>{t("只读聊天快照")}</small>
        <h1>{result?.data?.title}</h1>
      </header>
      {result?.error ? (
        <p role="alert">{t("分享链接无效或已撤销")}</p>
      ) : !result?.data ? (
        <p role="status">{t("正在读取快照")}</p>
      ) : (
        result.data.messages.map(([role, text], index) => (
          <article key={index}>
            <strong>{role === "user" ? t("用户") : "Codex"}</strong>
            <p>{text}</p>
          </article>
        ))
      )}
    </main>
  );
}

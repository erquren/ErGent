import {
  isValidElement,
  memo,
  useEffect,
  useId,
  useState,
  type ComponentProps,
} from "react";
import { Check, Copy } from "lucide-react";
import Markdown, { type Components } from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { copyText } from "./browser";
import { t, useLanguage } from "./i18n";

function CodeBlock({ children }: ComponentProps<"pre">) {
  const code = isValidElement<ComponentProps<"code">>(children)
    ? children.props
    : undefined;
  const language = code?.className?.match(/\blanguage-(\S+)/)?.[1];
  // The Markdown renderer appends a line ending to block code.
  const value =
    typeof code?.children === "string" ? code.children.replace(/\n$/, "") : "";
  const [feedback, setFeedback] = useState("");
  useLanguage();
  useEffect(() => {
    if (!feedback) return;
    const timer = window.setTimeout(() => setFeedback(""), 2500);
    return () => window.clearTimeout(timer);
  }, [feedback]);

  async function copy() {
    try {
      await copyText(value);
      setFeedback("已复制");
    } catch {
      setFeedback("复制失败，请手动复制");
    }
  }

  return (
    <figure className="chat-code">
      <figcaption>
        {language && <span>{language}</span>}
        <button type="button" onClick={copy} aria-live="polite">
          {feedback === "已复制" ? <Check size={14} /> : <Copy size={14} />}
          {t(feedback || "复制代码")}
        </button>
      </figcaption>
      <pre tabIndex={0}>
        <code>{value}</code>
      </pre>
    </figure>
  );
}

function ReplyLink({ href, children, id, title }: ComponentProps<"a">) {
  if (!href) return <>{children}</>;
  if (href.startsWith("#"))
    return (
      <a href={href} id={id} title={title}>
        {children}
      </a>
    );
  if (/^(https?:\/\/|mailto:)/i.test(href))
    return (
      <a href={href} title={title} target="_blank" rel="noreferrer">
        {children}
      </a>
    );
  // Workspace paths refer to the agent's filesystem.
  return (
    <>
      {children}
      {children !== href && (
        <>
          {" "}
          (<code>{href}</code>)
        </>
      )}
    </>
  );
}

const components: Components = {
  pre: CodeBlock,
  a: ReplyLink,
  // Keep an image reference readable without requesting an external resource.
  img: ({ src, alt }) => <span title={src}>{alt || src}</span>,
  table: ({ children }) => (
    <div className="chat-table" tabIndex={0}>
      <table>{children}</table>
    </div>
  ),
};
const plugins = [remarkGfm, remarkBreaks];

export const AssistantText = memo(function AssistantText({
  text,
}: {
  text: string;
}) {
  const id = useId();
  return (
    <div className="chat-markdown">
      <Markdown
        components={components}
        remarkPlugins={plugins}
        remarkRehypeOptions={{ clobberPrefix: `reply-${id}-` }}
      >
        {text}
      </Markdown>
    </div>
  );
});

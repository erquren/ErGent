import { useState } from "react";
import { ListChecks } from "lucide-react";
import { t } from "./i18n";
import type { ChatQuestion } from "./chats";

export function ChatQuestions({
  tool,
  questions,
  disabled,
  onAnswer,
}: {
  questions: ChatQuestion[];
  tool: string;
  disabled: boolean;
  onAnswer: (answers: Record<string, string[]>) => void;
}) {
  const [selected, setSelected] = useState<Record<string, number>>({});
  const [written, setWritten] = useState<Record<string, string>>({});
  function answer(q: ChatQuestion) {
    return q.options?.[selected[q.id]]?.label ?? written[q.id]?.trim() ?? "";
  }
  return (
    <form
      className="chat-questions"
      onSubmit={(e) => {
        e.preventDefault();
        if (!disabled && questions.every((q) => answer(q)))
          onAnswer(
            Object.fromEntries(questions.map((q) => [q.id, [answer(q)]])),
          );
      }}
    >
      <h2>
        <ListChecks size={17} />
        {t("{tool} 需要你选择", { tool })}
      </h2>
      <div className="chat-question-fields">
        {questions.map((q) => {
          const choices = q.options ?? [];
          return (
            <fieldset key={q.id} disabled={disabled}>
              <legend>
                {q.header && <strong>{q.header} · </strong>}
                {q.question}
              </legend>
              {!!choices.length && (
                <div className="chat-choice-grid">
                  {choices.map((option, index) => (
                    <label className="chat-choice" key={index}>
                      <input
                        type="radio"
                        name={q.id}
                        checked={selected[q.id] === index}
                        onChange={() =>
                          setSelected((p) => ({ ...p, [q.id]: index }))
                        }
                      />
                      <span>
                        {option.label}
                        {option.description && (
                          <small>{option.description}</small>
                        )}
                      </span>
                    </label>
                  ))}
                  {!!choices.length && q.isOther && (
                    <label className="chat-choice">
                      <input
                        type="radio"
                        name={q.id}
                        checked={selected[q.id] === -1}
                        onChange={() =>
                          setSelected((p) => ({ ...p, [q.id]: -1 }))
                        }
                      />
                      {t("其他答案")}
                    </label>
                  )}
                </div>
              )}
              {(!choices.length || (q.isOther && selected[q.id] === -1)) && (
                <input
                  aria-label={q.question}
                  autoComplete="off"
                  type={q.isSecret ? "password" : "text"}
                  maxLength={2048}
                  value={written[q.id] ?? ""}
                  onChange={(e) =>
                    setWritten((p) => ({ ...p, [q.id]: e.target.value }))
                  }
                />
              )}
            </fieldset>
          );
        })}
      </div>
      <button
        type="submit"
        className="primary"
        disabled={
          disabled || !questions.length || !questions.every((q) => answer(q))
        }
      >
        {t("提交回答")}
      </button>
    </form>
  );
}

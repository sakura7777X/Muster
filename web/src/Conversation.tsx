import { useLayoutEffect, useRef, type ReactNode } from "react";

// Follow new messages only when already at the end. Reading older messages
// must not lose its scroll position when a probe or a live message arrives.
export function ConversationLog({
  latest,
  children,
}: {
  latest: number;
  children: ReactNode;
}) {
  const surface = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  useLayoutEffect(() => {
    if (follow.current && surface.current)
      surface.current.scrollTop = surface.current.scrollHeight;
  }, [latest]);
  return (
    <div
      className="conversation-log"
      aria-label="会话消息"
      ref={surface}
      onScroll={(e) => {
        const el = e.currentTarget;
        follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 72;
      }}
    >
      {children}
    </div>
  );
}

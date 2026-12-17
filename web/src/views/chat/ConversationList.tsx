export function UnreadBadge({ n }: { n: number }) {
  return (
    <span
      className="shrink-0 rounded-full bg-primary px-1.5 text-[11px] font-semibold leading-[18px] text-white"
      aria-label={`안 읽은 답 ${n}개`}
    >
      {n}
    </span>
  );
}

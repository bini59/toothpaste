import { WEEKDAY_LABELS } from "./format";

export type CronTuple = [string, string, string, string, string];

export const CRON_FIELDS = [
  { key: "min", label: "분", range: "0-59", placeholder: "0" },
  { key: "hour", label: "시", range: "0-23", placeholder: "9" },
  { key: "dom", label: "일", range: "1-31", placeholder: "*" },
  { key: "mon", label: "월", range: "1-12", placeholder: "*" },
  { key: "dow", label: "요일", range: "0=일..6=토", placeholder: "1-5" },
] as const;

export const CRON_PRESETS = [
  { label: "매 15분", expr: "*/15 * * * *" },
  { label: "매시간", expr: "0 * * * *" },
  { label: "매일 09:00", expr: "0 9 * * *" },
  { label: "평일 09:00", expr: "0 9 * * 1-5" },
  { label: "매주 월 09:00", expr: "0 9 * * 1" },
  { label: "매월 1일 09:00", expr: "0 9 1 * *" },
] as const;

const pad2 = (n: number) => String(n).padStart(2, "0");

export function splitCronFields(expr: string): CronTuple {
  const rawParts = expr.split(" ");
  if (rawParts.length === 5) {
    return [rawParts[0] ?? "", rawParts[1] ?? "", rawParts[2] ?? "", rawParts[3] ?? "", rawParts[4] ?? ""];
  }
  const tokens = expr.trim().split(/\s+/).filter(Boolean);
  return [
    tokens[0] ?? "",
    tokens[1] ?? "",
    tokens[2] ?? "",
    tokens[3] ?? "",
    tokens[4] ?? "",
  ];
}

export function normalizeCronExpr(expr: string): string {
  return expr.trim().replace(/\s+/g, " ");
}

interface ParsedCron {
  minutes: number[];
  hours: number[];
  doms: number[];
  months: number[];
  dows: Set<number>;
  domWild: boolean;
  dowWild: boolean;
  normalized: string;
}

function parseCronField(
  token: string,
  lo: number,
  hi: number,
  isDow = false,
): { ok: true; values: number[]; wildcard: boolean } | { ok: false; error: string } {
  const clean = token.trim();
  if (!clean) return { ok: false, error: "비어 있는 Cron 필드가 있어요." };
  const wildcard = clean === "*";
  const set = new Set<number>();

  for (const part of clean.split(",")) {
    if (!part) return { ok: false, error: `잘못된 Cron 목록이에요: ${clean}` };
    let base = part;
    let step = 1;
    let hasSlash = false;
    if (part.includes("/")) {
      const pieces = part.split("/");
      if (pieces.length !== 2 || !/^\d+$/.test(pieces[1] ?? "")) {
        return { ok: false, error: `잘못된 Cron 간격 표현이에요: ${part}` };
      }
      step = Number(pieces[1]);
      if (step < 1) return { ok: false, error: `Cron 간격은 1 이상이어야 해요: ${part}` };
      base = pieces[0] ?? "";
      hasSlash = true;
    }

    let rLo = lo;
    let rHi = isDow ? 6 : hi;
    if (base === "*") {
      // full range
    } else if (base.includes("-")) {
      const bounds = base.split("-");
      if (bounds.length !== 2 || !/^\d+$/.test(bounds[0] ?? "") || !/^\d+$/.test(bounds[1] ?? "")) {
        return { ok: false, error: `잘못된 Cron 범위예요: ${part}` };
      }
      rLo = Number(bounds[0]);
      rHi = Number(bounds[1]);
      if (rLo < lo || rHi > hi || rLo > rHi) {
        return { ok: false, error: `Cron 범위(${lo}~${hi})를 벗어났어요: ${part}` };
      }
    } else if (/^\d+$/.test(base)) {
      const val = Number(base);
      if (val < lo || val > hi) {
        return { ok: false, error: `Cron 값(${lo}~${hi})을 벗어났어요: ${part}` };
      }
      if (hasSlash && step !== 1) {
        rLo = isDow && val === 7 ? 0 : val;
        rHi = isDow ? 6 : hi;
      } else {
        set.add(isDow && val === 7 ? 0 : val);
        continue;
      }
    } else {
      return { ok: false, error: `지원하지 않는 Cron 표현이에요: ${part}` };
    }

    for (let v = rLo; v <= rHi; v += step) {
      set.add(isDow && v === 7 ? 0 : v);
    }
  }

  if (set.size === 0) return { ok: false, error: `빈 Cron 값이에요: ${clean}` };
  return { ok: true, values: [...set].sort((a, b) => a - b), wildcard };
}

function daysInMonth(year: number, month: number): number {
  return new Date(Date.UTC(year, month, 0)).getUTCDate();
}

export function parseCronExpr(expr: string): { ok: true; parsed: ParsedCron } | { ok: false; error: string } {
  const normalized = normalizeCronExpr(expr);
  const fields = normalized ? normalized.split(" ") : [];
  if (fields.length !== 5) {
    return { ok: false, error: "5개 필드(분·시·일·월·요일)를 모두 입력해 주세요." };
  }
  const minR = parseCronField(fields[0] ?? "", 0, 59);
  if (!minR.ok) return minR;
  const hourR = parseCronField(fields[1] ?? "", 0, 23);
  if (!hourR.ok) return hourR;
  const domR = parseCronField(fields[2] ?? "", 1, 31);
  if (!domR.ok) return domR;
  const monR = parseCronField(fields[3] ?? "", 1, 12);
  if (!monR.ok) return monR;
  const dowR = parseCronField(fields[4] ?? "", 0, 7, true);
  if (!dowR.ok) return dowR;

  if (!domR.wildcard && dowR.wildcard) {
    const valid = monR.values.some((m) => domR.values.some((d) => d <= daysInMonth(2024, m)));
    if (!valid) return { ok: false, error: `존재하지 않는 월/일 조합이에요: ${normalized}` };
  }

  return {
    ok: true,
    parsed: {
      minutes: minR.values,
      hours: hourR.values,
      doms: domR.values,
      months: monR.values,
      dows: new Set(dowR.values),
      domWild: domR.wildcard,
      dowWild: dowR.wildcard,
      normalized,
    },
  };
}

/** @testonly */
export function describeCronHuman(expr: string): string | null {
  const normalized = normalizeCronExpr(expr);
  const fields = normalized ? normalized.split(" ") : [];
  if (fields.length !== 5) return null;
  const [minF = "", hourF = "", domF = "", monF = "", dowF = ""] = fields;

  if (domF === "*" && monF === "*" && dowF === "*") {
    if (minF === "0" && hourF === "*") return "매시간 정각";
    const minStep = /^\*\/(\d+)$/.exec(minF);
    if (minStep && hourF === "*") {
      const step = Number(minStep[1]);
      if (step >= 1 && step <= 59) return `${step}분마다`;
    }
    if (/^\d+$/.test(minF) && hourF === "*") {
      const m = Number(minF);
      if (m >= 0 && m <= 59) return `매시간 ${pad2(m)}분`;
    }
    const hourStep = /^\*\/(\d+)$/.exec(hourF);
    if (minF === "0" && hourStep) {
      const step = Number(hourStep[1]);
      if (step >= 1 && step <= 23) return `${step}시간마다`;
    }
  }

  if (!/^\d+$/.test(minF) || !/^\d+$/.test(hourF)) return null;
  const minute = Number(minF);
  const hour = Number(hourF);
  if (minute < 0 || minute > 59 || hour < 0 || hour > 23) return null;
  const hhmm = `${pad2(hour)}:${pad2(minute)}`;

  if (/^\d+$/.test(domF) && monF === "*" && dowF === "*") {
    const dom = Number(domF);
    if (dom >= 1 && dom <= 31) return `매월 ${dom}일 ${hhmm}`;
  }
  if (/^\d+$/.test(domF) && /^\d+$/.test(monF) && dowF === "*") {
    const dom = Number(domF);
    const mon = Number(monF);
    if (mon >= 1 && mon <= 12 && dom >= 1 && dom <= 31) return `매년 ${mon}월 ${dom}일 ${hhmm}`;
  }
  if (domF !== "*" || monF !== "*") return null;
  if (dowF === "*") return `매일 ${hhmm}`;

  const dowParsed = parseCronField(dowF, 0, 7, true);
  if (!dowParsed.ok) return null;
  const key = dowParsed.values.join(",");
  if (key === "0,1,2,3,4,5,6") return `매일 ${hhmm}`;
  if (key === "1,2,3,4,5") return `평일 ${hhmm}`;
  if (key === "0,6") return `주말 ${hhmm}`;
  return `매주 ${dowParsed.values.map((d) => WEEKDAY_LABELS[d]).join("·")} ${hhmm}`;
}

interface LocalDateParts {
  year: number;
  month: number;
  day: number;
  hour: number;
  minute: number;
}

function getLocalParts(date: Date, formatter: Intl.DateTimeFormat): LocalDateParts {
  const parts = formatter.formatToParts(date);
  let year = 0;
  let month = 1;
  let day = 1;
  let hour = 0;
  let minute = 0;
  for (const p of parts) {
    if (p.type === "year") year = Number(p.value);
    else if (p.type === "month") month = Number(p.value);
    else if (p.type === "day") day = Number(p.value);
    else if (p.type === "hour") hour = Number(p.value) === 24 ? 0 : Number(p.value);
    else if (p.type === "minute") minute = Number(p.value);
  }
  return { year, month, day, hour, minute };
}

export function validateTimezone(
  timezone: string,
): { ok: true; tz: string; formatter: Intl.DateTimeFormat } | { ok: false; error: string } {
  const tz = timezone.trim();
  if (!tz) return { ok: false, error: "타임존을 입력해 주세요." };
  try {
    const formatter = new Intl.DateTimeFormat("en-US", {
      timeZone: tz,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    });
    return { ok: true, tz, formatter };
  } catch {
    return { ok: false, error: `알 수 없는 타임존이에요: ${tz}` };
  }
}

function resolveLocalToUtcInstants(
  year: number,
  month: number,
  day: number,
  hour: number,
  minute: number,
  formatter: Intl.DateTimeFormat,
): Date[] {
  const targetMs = Date.UTC(year, month - 1, day, hour, minute);
  const matchesTarget = (ms: number): boolean => {
    const verify = getLocalParts(new Date(ms), formatter);
    return (
      verify.year === year
      && verify.month === month
      && verify.day === day
      && verify.hour === hour
      && verify.minute === minute
    );
  };

  let guess = targetMs;
  for (let i = 0; i < 3; i += 1) {
    const p = getLocalParts(new Date(guess), formatter);
    const actualMs = Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute);
    const delta = targetMs - actualMs;
    if (delta === 0) break;
    guess += delta;
  }

  const found = new Set<number>();
  // Check around the converged wall-clock instant to capture both fold=0 and fold=1 on DST fall-back.
  for (const shift of [-3_600_000, -1_800_000, 0, 1_800_000, 3_600_000]) {
    const cand = guess + shift;
    if (matchesTarget(cand)) found.add(cand);
  }
  return [...found].sort((a, b) => a - b).map((ms) => new Date(ms));
}

function formatRelativeDuration(diffMs: number): string {
  const mins = Math.max(0, Math.round(diffMs / 60_000));
  if (mins <= 1) return "곧 실행";
  if (mins < 60) return `${mins}분 뒤`;
  const hours = Math.floor(mins / 60);
  const remMins = mins % 60;
  if (hours < 24) return remMins ? `${hours}시간 ${remMins}분 뒤` : `${hours}시간 뒤`;
  const days = Math.floor(hours / 24);
  const remHours = hours % 24;
  return remHours ? `${days}일 ${remHours}시간 뒤` : `${days}일 뒤`;
}

export type CronPreviewResult =
  | {
      ok: true;
      normalized: string;
      description: string | null;
      nextDate: Date;
      formatted: string;
      relative: string;
    }
  | { ok: false; error: string };

export function computeNextCronRun(
  expr: string,
  timezone = "Asia/Seoul",
  after: Date = new Date(),
): CronPreviewResult {
  const tzRes = validateTimezone(timezone);
  if (!tzRes.ok) return tzRes;
  const { formatter } = tzRes;

  const parsedRes = parseCronExpr(expr);
  if (!parsedRes.ok) return parsedRes;
  const { minutes, hours, doms, months, dows, domWild, dowWild, normalized } = parsedRes.parsed;
  const domSet = new Set(doms);

  const localNow = getLocalParts(after, formatter);
  const afterMs = after.getTime();

  const dayMatches = (y: number, m: number, d: number): boolean => {
    if (domWild && dowWild) return true;
    const dow = new Date(Date.UTC(y, m - 1, d)).getUTCDay();
    if (domWild) return dows.has(dow);
    if (dowWild) return domSet.has(d);
    return domSet.has(d) || dows.has(dow);
  };

  for (let year = localNow.year; year <= localNow.year + 8; year += 1) {
    for (const month of months) {
      if (year === localNow.year && month < localNow.month) continue;
      const lastDay = daysInMonth(year, month);
      const startDay = year === localNow.year && month === localNow.month ? localNow.day : 1;
      for (let day = startDay; day <= lastDay; day += 1) {
        if (!dayMatches(year, month, day)) continue;
        const isToday = year === localNow.year && month === localNow.month && day === localNow.day;
        for (const hour of hours) {
          // Allow localNow.hour - 1 on today so DST fall-back repeated hours are never skipped.
          if (isToday && hour + 1 < localNow.hour) continue;
          for (const minute of minutes) {
            const cands = resolveLocalToUtcInstants(year, month, day, hour, minute, formatter);
            for (const cand of cands) {
              if (cand.getTime() > afterMs) {
                const dow = new Date(Date.UTC(year, month - 1, day)).getUTCDay();
                const datePrefix = year !== localNow.year ? `${year}-${pad2(month)}-${pad2(day)}` : `${pad2(month)}-${pad2(day)}`;
                const formatted = `${datePrefix} (${WEEKDAY_LABELS[dow]}) ${pad2(hour)}:${pad2(minute)}`;
                return {
                  ok: true,
                  normalized,
                  description: describeCronHuman(normalized),
                  nextDate: cand,
                  formatted,
                  relative: formatRelativeDuration(cand.getTime() - afterMs),
                };
              }
            }
          }
        }
      }
    }
  }

  return { ok: false, error: "8년 이내 다음 실행 시각을 찾지 못했어요." };
}
